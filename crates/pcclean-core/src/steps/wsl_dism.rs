//! WSL virtual disk compaction (opt-in) and the DISM component store cleanup.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::system::system_root;
use crate::ctx::Ctx;
use crate::report::{Mode, Report, RowSpec};
use crate::sys::Hive;
use crate::util::format_gb;

const LXSS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WslDisk {
    pub name: String,
    pub path: PathBuf,
}

/// WSL distributions registered for the current user whose virtual disk exists.
pub(crate) fn wsl_disks(ctx: &Ctx) -> Vec<WslDisk> {
    let mut list = Vec::new();
    for (key_name, values) in ctx.reg_subkeys(Hive::CurrentUser, LXSS_KEY) {
        let Some(base) = values.get("BasePath").filter(|b| !b.is_empty()) else {
            continue;
        };
        let vhd_name = values
            .get("VhdFileName")
            .filter(|v| !v.is_empty())
            .map(String::as_str)
            .unwrap_or("ext4.vhdx");
        let base = base.strip_prefix(r"\\?\").unwrap_or(base);
        let vhd = Path::new(base).join(vhd_name);
        let name = values.get("DistributionName").cloned().unwrap_or(key_name);
        if vhd.exists() {
            list.push(WslDisk { name, path: vhd });
        }
    }
    list
}

/// diskpart script; `detach_only` releases a disk a failed compact left attached.
pub(crate) fn diskpart_script(vhd: &Path, detach_only: bool) -> Vec<String> {
    let mut lines = vec![format!("select vdisk file=\"{}\"", vhd.display())];
    if !detach_only {
        lines.push("attach vdisk readonly".into());
        lines.push("compact vdisk".into());
    }
    lines.push("detach vdisk".into());
    lines.push("exit".into());
    lines
}

fn file_len(p: &Path) -> u64 {
    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// diskpart /s stops at the first failing command, so a failed compact would leave the disk attached
/// (and the distro unable to start). On failure, a separate detach-only pass runs.
fn compact(ctx: &Ctx, disk: &WslDisk) -> (bool, i64) {
    let before = file_len(&disk.path) as i64;
    let r = ctx.diskpart(&diskpart_script(&disk.path, false), &format!("WSL {}", disk.name));
    let ok = r.code == 0;
    if !ok {
        ctx.diskpart(
            &diskpart_script(&disk.path, true),
            &format!("WSL {} detach", disk.name),
        );
    }
    (ok, before - file_len(&disk.path) as i64)
}

pub fn wsl(ctx: &Ctx, report: &mut Report, on: bool) {
    const NAME: &str = "WSL disk compaction";
    ctx.ui.step("WSL virtual disks");
    let mode = Mode::opt_in(on);
    let disks = wsl_disks(ctx);
    let size: u64 = disks.iter().map(|d| file_len(&d.path)).sum();
    let row = || RowSpec::new(NAME, mode).found(Some(size)).no_total();
    if disks.is_empty() {
        report.add(ctx, "Wsl", RowSpec::new(NAME, mode).note("no WSL disks found"));
        return;
    }
    if !(ctx.apply() && on) {
        let note = format!(
            "{} disks; found = file size, not reclaimable; --compact-wsl",
            disks.len()
        );
        report.add(ctx, "Wsl", row().note(&note));
        return;
    }
    if !ctx.is_admin() {
        report.add(ctx, "Wsl", row().needs_admin());
        return;
    }
    if ctx.process_running(&["Rancher Desktop", "Docker Desktop"]) {
        report.add(
            ctx,
            "Wsl",
            row()
                .freed(Some(0))
                .note("skipped: quit Rancher Desktop / Docker Desktop first")
                .running("Rancher Desktop / Docker Desktop"),
        );
        return;
    }
    let details: Vec<String> = disks
        .iter()
        .map(|d| {
            format!(
                "    {}  ({} GB)  {}",
                d.name,
                format_gb(Some(file_len(&d.path) as i64)),
                d.path.display()
            )
        })
        .collect();
    let title =
        "WSL compaction will run \"wsl --shutdown\": every WSL distro and Rancher Desktop container stops.";
    if !ctx.ui.confirm(title, &details) {
        report.add(ctx, "Wsl", row().freed(Some(0)).note("cancelled by user"));
        return;
    }
    ctx.run_change(Path::new("wsl.exe"), &["--shutdown"], "WSL");
    ctx.sleep(Duration::from_secs(8));
    let (mut freed, mut failed) = (0i64, 0u32);
    for d in &disks {
        let (ok, f) = compact(ctx, d);
        if !ok {
            failed += 1;
        }
        freed += f;
    }
    let note = if failed > 0 {
        format!("{failed} disk(s) failed (detached), see log")
    } else {
        format!("{} disks compacted", disks.len())
    };
    report.add(
        ctx,
        "Wsl",
        row().freed(Some(freed)).skipped(Some(failed)).note(&note),
    );
}

/// `key : value` lines of DISM's output (the script's `^\s*(.+?)\s*:\s*(.+?)\s*$`); later keys win.
pub(crate) fn parse_dism(lines: &[String]) -> HashMap<String, String> {
    let mut info = HashMap::new();
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            if !k.is_empty() && !v.is_empty() {
                info.insert(k.to_string(), v.to_string());
            }
        }
    }
    info
}

pub fn dism(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "Component store (DISM)";
    ctx.ui
        .step("Component store (DISM analysis, can take several minutes)");
    let row = || RowSpec::new(NAME, Mode::Default);
    if !ctx.is_admin() {
        report.add(ctx, "Dism", row().needs_admin());
        return;
    }
    let dism = Path::new("dism.exe");
    let a = ctx.query(
        dism,
        &["/Online", "/English", "/Cleanup-Image", "/AnalyzeComponentStore"],
        "DISM",
    );
    let info = parse_dism(&a.stdout);
    let get = |k: &str| info.get(k).cloned().unwrap_or_default();
    let rec = get("Component Store Cleanup Recommended");
    let summary = format!(
        "recommended: {rec}; reclaimable packages: {}; backups: {}",
        get("Number of Reclaimable Packages"),
        get("Backups and Disabled Features")
    );
    if a.code != 0 || rec.is_empty() {
        report.add(ctx, "Dism", row().note("analysis failed, see log"));
        return;
    }
    if !(ctx.apply() && rec == "Yes") {
        let freed = if ctx.apply() { Some(0) } else { None };
        report.add(ctx, "Dism", row().freed(freed).note(&summary));
        return;
    }
    ctx.ui
        .notice("DISM cleanup is running; this can take 10-30 minutes...");
    let root = system_root(ctx);
    let free = |ctx: &Ctx| root.as_ref().and_then(|r| ctx.free_space(r)).unwrap_or(0) as i64;
    let before = free(ctx);
    let c = ctx.run_change(
        dism,
        &["/Online", "/English", "/Cleanup-Image", "/StartComponentCleanup"],
        "DISM",
    );
    let delta = (free(ctx) - before).max(0);
    let note = if c.code != 0 {
        format!("DISM exit code {}, see log", c.code)
    } else {
        format!(
            "freed is approximate ({} free-space change); {summary}",
            ctx.system_drive().unwrap_or_default()
        )
    };
    report.add(ctx, "Dism", row().freed(Some(delta)).note(&note));
}
