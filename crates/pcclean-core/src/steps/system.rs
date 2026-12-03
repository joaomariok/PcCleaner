//! Windows housekeeping steps: temp, dumps, Windows Update, Delivery Optimization, shader caches,
//! previous Windows installations, Recycle Bin.

use std::path::{Path, PathBuf};

use super::FileCategory;
use crate::clock::format_local;
use crate::ctx::Ctx;
use crate::fsops::{list_files, path_bytes, remove_empty_dirs, remove_file_list, remove_tree_safe};
use crate::recycle_bin::list_items;
use crate::report::{Mode, Report, RowSpec};
use crate::sys::{DriveKind, Hive};
use crate::util::format_gb;

pub(crate) const NEEDS_ADMIN: &str = "needs admin";

fn join(base: Option<PathBuf>, rel: &str) -> Option<PathBuf> {
    base.map(|b| b.join(rel))
}

fn some_paths(items: impl IntoIterator<Item = Option<PathBuf>>) -> Vec<PathBuf> {
    items.into_iter().flatten().collect()
}

/// `C:\` for the system drive.
pub(crate) fn system_root(ctx: &Ctx) -> Option<PathBuf> {
    ctx.system_drive().map(|d| PathBuf::from(format!("{d}\\")))
}

pub fn temp(ctx: &Ctx, report: &mut Report) {
    let user_temp = some_paths([ctx.env_path("TEMP")]);
    let mut c = FileCategory::new("User temp (>2 days)", "Temp", user_temp.clone());
    c.days = 2;
    c.empty_dir_roots = user_temp;
    c.run(ctx, report);

    if ctx.is_admin() {
        let win_temp = some_paths([join(ctx.env_path("windir"), "Temp")]);
        let mut c = FileCategory::new("Windows temp (>2 days)", "Temp", win_temp.clone());
        c.days = 2;
        c.empty_dir_roots = win_temp;
        c.run(ctx, report);
    } else {
        report.add(
            ctx,
            "Temp",
            RowSpec::new("Windows temp (>2 days)", Mode::Default).note(NEEDS_ADMIN),
        );
    }
}

pub fn dumps(ctx: &Ctx, report: &mut Report) {
    let local = ctx.env_path("LOCALAPPDATA");
    let program_data = ctx.env_path("ProgramData");
    let windir = ctx.env_path("windir");
    let mut paths = some_paths([
        join(local.clone(), "CrashDumps"),
        join(local, r"Microsoft\Windows\WER"),
    ]);
    if ctx.is_admin() {
        paths.extend(some_paths([
            join(program_data.clone(), r"Microsoft\Windows\WER\ReportArchive"),
            join(program_data.clone(), r"Microsoft\Windows\WER\ReportQueue"),
            join(program_data, r"Microsoft\Windows\WER\Temp"),
            join(windir.clone(), "Minidump"),
            join(windir, "MEMORY.DMP"),
        ]));
    }
    let mut c = FileCategory::new("Crash dumps / error reports", "Dumps", paths);
    c.note = if ctx.is_admin() {
        ""
    } else {
        "user part only (no admin)"
    };
    c.run(ctx, report);
}

const REBOOT_KEYS: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
];

pub(crate) fn pending_reboot(ctx: &Ctx) -> bool {
    REBOOT_KEYS
        .iter()
        .any(|k| ctx.reg_key_exists(Hive::LocalMachine, k))
}

/// True while Windows Update / the servicing stack is installing something.
pub(crate) fn servicing_busy(ctx: &Ctx) -> bool {
    ctx.process_running(&["TiWorker", "TrustedInstaller"])
}

pub fn windows_update(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "Windows Update cache";
    ctx.ui.step("Windows Update download cache");
    let row = || RowSpec::new(NAME, Mode::Default);
    let apply_zero = if ctx.apply() { Some(0) } else { None };
    if !ctx.is_admin() {
        report.add(ctx, "WindowsUpdate", row().note(NEEDS_ADMIN));
        return;
    }
    let Some(wu_path) = join(ctx.env_path("windir"), r"SoftwareDistribution\Download") else {
        report.add(ctx, "WindowsUpdate", row().note("windir not set"));
        return;
    };
    let paths = [wu_path.clone()];
    if pending_reboot(ctx) {
        let found = path_bytes(ctx, &paths);
        report.add(
            ctx,
            "WindowsUpdate",
            row().found(Some(found)).note("skipped: reboot pending"),
        );
        return;
    }
    if servicing_busy(ctx) {
        let found = path_bytes(ctx, &paths);
        let spec = row()
            .found(Some(found))
            .freed(apply_zero)
            .note("skipped: Windows Update is installing");
        report.add(ctx, "WindowsUpdate", spec);
        return;
    }
    let files = list_files(ctx, &paths, 0, "*");
    let found = files.bytes();
    if !(ctx.apply() && found > 0) {
        report.add(ctx, "WindowsUpdate", row().found(Some(found)).freed(apply_zero));
        return;
    }
    let mut stopped: Vec<&str> = Vec::new();
    let mut failure: Option<String> = None;
    for svc in ["wuauserv", "bits"] {
        if ctx.service_running(svc) {
            match ctx.stop_service(svc) {
                Ok(()) => stopped.push(svc),
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
    }
    match failure {
        None => {
            let r = remove_file_list(ctx, &files.files, NAME);
            remove_empty_dirs(ctx, &wu_path, 0);
            let spec = row()
                .found(Some(found))
                .freed(Some(r.freed as i64))
                .skipped(Some(r.skipped));
            report.add(ctx, "WindowsUpdate", spec);
        }
        Some(e) => {
            let note = format!("skipped: could not stop service ({e})");
            report.add(
                ctx,
                "WindowsUpdate",
                row().found(Some(found)).freed(Some(0)).note(&note),
            );
        }
    }
    for svc in stopped {
        ctx.start_service(svc);
    }
}

/// Exit code of the Delivery Optimization helper when the cmdlet does not exist.
const DO_CMDLET_MISSING: i32 = 3;
const DO_SCRIPT: &str = "if (Get-Command Delete-DeliveryOptimizationCache -ErrorAction SilentlyContinue) { \
     try { Delete-DeliveryOptimizationCache -Force -ErrorAction Stop | Out-Null; exit 0 } \
     catch { Write-Output $_.Exception.Message; exit 1 } } else { exit 3 }";

pub fn delivery_optimization(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "Delivery Optimization cache";
    ctx.ui.step(NAME);
    let row = || RowSpec::new(NAME, Mode::Default);
    if !ctx.is_admin() {
        report.add(ctx, "DeliveryOptimization", row().note(NEEDS_ADMIN));
        return;
    }
    let paths = some_paths([join(
        ctx.env_path("windir"),
        r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache",
    )]);
    let found = path_bytes(ctx, &paths);
    if !ctx.apply() {
        report.add(ctx, "DeliveryOptimization", row().found(Some(found)));
        return;
    }
    // The cmdlet has no public API equivalent, so it is the one place PowerShell is still used.
    let ps = ctx
        .find_tool(&["powershell.exe"])
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));
    let out = ctx.run_change(
        &ps,
        &["-NoProfile", "-NonInteractive", "-Command", DO_SCRIPT],
        NAME,
    );
    if out.code == DO_CMDLET_MISSING {
        report.add(
            ctx,
            "DeliveryOptimization",
            row()
                .found(Some(found))
                .freed(Some(0))
                .note("cmdlet not available"),
        );
        return;
    }
    if out.code != 0 {
        ctx.log(&format!(
            "FAIL Delete-DeliveryOptimizationCache : {}",
            out.stdout.join(" ")
        ));
    }
    let freed = found as i64 - path_bytes(ctx, &paths) as i64;
    report.add(
        ctx,
        "DeliveryOptimization",
        row().found(Some(found)).freed(Some(freed)),
    );
}

pub fn shader_cache(ctx: &Ctx, report: &mut Report) {
    let local = ctx.env_path("LOCALAPPDATA");
    let profile = ctx.env_path("USERPROFILE");
    let paths = some_paths([
        join(local.clone(), r"NVIDIA\DXCache"),
        join(local.clone(), r"NVIDIA\GLCache"),
        join(local.clone(), "D3DSCache"),
        join(local.clone(), r"AMD\DxCache"),
        join(local.clone(), r"AMD\DxcCache"),
        join(local.clone(), r"AMD\VkCache"),
        join(local.clone(), r"AMD\GLCache"),
        join(local, r"Intel\ShaderCache"),
        join(profile, r"AppData\LocalLow\Intel\ShaderCache"),
    ]);
    let on = ctx.opts.shader_cache;
    let mut c = FileCategory::new("GPU shader caches", "ShaderCache", paths);
    c.mode = Mode::opt_in(on);
    c.enabled = on;
    c.note = "--shader-cache";
    c.run(ctx, report);
}

const VOLUME_CACHES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VolumeCaches";
const CLEANMGR_HANDLERS: [&str; 2] = ["Previous Installations", "Temporary Setup Files"];

pub fn previous_windows(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "Previous Windows install";
    ctx.ui.step("Previous Windows installations");
    let on = ctx.opts.remove_previous_windows;
    let mode = Mode::opt_in(on);
    let row = || RowSpec::new(NAME, mode);
    let prev: Vec<PathBuf> = system_root(ctx)
        .map(|root| {
            ["Windows.old", "$Windows.~BT", "$Windows.~WS"]
                .iter()
                .map(|n| root.join(n))
                .collect()
        })
        .unwrap_or_default();
    let existing: Vec<PathBuf> = prev.iter().filter(|p| p.exists()).cloned().collect();
    if existing.is_empty() {
        let freed = if ctx.apply() { Some(0) } else { None };
        report.add(
            ctx,
            "PreviousWindows",
            row().found(Some(0)).freed(freed).note("none present"),
        );
        return;
    }
    if !ctx.is_admin() {
        report.add(ctx, "PreviousWindows", row().note(NEEDS_ADMIN));
        return;
    }
    let found = path_bytes(ctx, &existing);
    if !(ctx.apply() && on) {
        report.add(
            ctx,
            "PreviousWindows",
            row().found(Some(found)).note("--remove-previous-windows"),
        );
        return;
    }
    let details: Vec<String> = existing
        .iter()
        .map(|p| {
            format!(
                "    {}  ({} GB)",
                p.display(),
                format_gb(Some(path_bytes(ctx, std::slice::from_ref(p)) as i64))
            )
        })
        .collect();
    if !ctx.ui.confirm(
        "Removing previous Windows installations removes the option to roll back Windows.",
        &details,
    ) {
        report.add(
            ctx,
            "PreviousWindows",
            row().found(Some(found)).freed(Some(0)).note("cancelled by user"),
        );
        return;
    }
    for h in CLEANMGR_HANDLERS {
        let key = format!(r"{VOLUME_CACHES}\{h}");
        if ctx.reg_key_exists(Hive::LocalMachine, &key) {
            let _ = ctx.reg_set_dword(Hive::LocalMachine, &key, "StateFlags0042", 2);
        }
    }
    ctx.run_change(Path::new("cleanmgr.exe"), &["/sagerun:42"], "cleanmgr");
    for h in CLEANMGR_HANDLERS {
        ctx.reg_delete_value(
            Hive::LocalMachine,
            &format!(r"{VOLUME_CACHES}\{h}"),
            "StateFlags0042",
        );
    }
    let left: Vec<PathBuf> = prev.iter().filter(|p| p.exists()).cloned().collect();
    let after = if left.is_empty() {
        0
    } else {
        path_bytes(ctx, &left)
    };
    let note = if left.is_empty() {
        String::new()
    } else {
        format!(
            "still present: {}",
            left.iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    report.add(
        ctx,
        "PreviousWindows",
        row()
            .found(Some(found))
            .freed(Some(found as i64 - after as i64))
            .note(&note),
    );
}

pub fn recycle_bin(ctx: &Ctx, report: &mut Report) {
    ctx.ui.step("Recycle Bin");
    let days = ctx.opts.recycle_older_than_days;
    let fixed: Vec<_> = ctx
        .drives()
        .into_iter()
        .filter(|d| d.kind == DriveKind::Fixed && d.free.is_some())
        .collect();
    let cutoff = ctx.cutoff(days).unwrap_or(ctx.opts.run_start);
    let name = if days > 0 {
        format!("Recycle Bin (>{days} days)")
    } else {
        "Recycle Bin (all drives)".to_string()
    };
    let Some(sid) = ctx.user_sid() else {
        report.add(
            ctx,
            "RecycleBin",
            RowSpec::new(&name, Mode::Default).note("user SID unavailable"),
        );
        return;
    };
    let items = list_items(ctx, &fixed, &sid, cutoff);
    let found: u64 = items.iter().map(|i| i.bytes).sum();
    let note = format!("{} items; items moved there by this run are kept", items.len());
    let spec = RowSpec::new(&name, Mode::Default).found(Some(found)).note(&note);
    if !ctx.apply() {
        report.add(ctx, "RecycleBin", spec);
        return;
    }
    let (mut freed, mut skipped) = (0i64, 0u32);
    for it in &items {
        if ctx.ui.cancelled() {
            break;
        }
        let result = (|| {
            if it.data.exists() {
                remove_tree_safe(ctx, &it.data)?;
            }
            ctx.delete_file(&it.info)
        })();
        match result {
            Ok(()) => {
                freed += it.bytes as i64;
                ctx.log(&format!(
                    "DEL  [Recycle Bin] {} (deleted {})",
                    it.data.display(),
                    format_local(it.deleted)
                ));
            }
            Err(e) => {
                skipped += 1;
                ctx.log(&format!("SKIP [Recycle Bin] {} : {e}", it.data.display()));
            }
        }
    }
    report.add(ctx, "RecycleBin", spec.freed(Some(freed)).skipped(Some(skipped)));
}
