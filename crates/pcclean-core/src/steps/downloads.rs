//! Opt-in: old Downloads files to the Recycle Bin (recoverable until the next run).

use std::collections::HashSet;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::ctx::Ctx;
use crate::fsops::list_files;
use crate::report::{ListedFile, Mode, Report, RowSpec};
use crate::util::format_gb;

pub fn downloads(ctx: &Ctx, report: &mut Report) {
    ctx.ui.step("Downloads");
    let days = ctx.opts.older_than_days;
    let name = format!("Downloads (>{days} days)");
    let Some(dir) = ctx
        .downloads_dir()
        .or_else(|| ctx.home().map(|h| h.join("Downloads")))
    else {
        report.add(
            ctx,
            "Downloads",
            RowSpec::new(&name, Mode::opt_in(ctx.opts.downloads))
                .note("Downloads folder not found")
                .no_total(),
        );
        return;
    };
    let list = list_files(ctx, std::slice::from_ref(&dir), days, "*");
    let cloud_note = if list.reparse_skipped > 0 {
        format!("; {} cloud/link items skipped", list.reparse_skipped)
    } else {
        String::new()
    };
    let found = list.bytes();
    let mut sorted = list.files.clone();
    sorted.sort_by_key(|f| std::cmp::Reverse(f.len));
    report.downloads = sorted
        .iter()
        .map(|f| ListedFile {
            path: f.path.clone(),
            bytes: f.len,
            age_unix: f.age.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        })
        .collect();

    if !(ctx.apply() && ctx.opts.downloads) {
        let note = format!("--downloads{cloud_note}");
        let spec = RowSpec::new(&name, Mode::opt_in(ctx.opts.downloads))
            .found(Some(found))
            .note(&note)
            .no_total()
            .folders(vec![dir]);
        report.add(ctx, "Downloads", spec);
        return;
    }
    // Only files the user saw in the scan and left ticked, and that are still old Downloads files.
    let picked: Option<HashSet<String>> = ctx
        .opts
        .downloads_picked
        .as_ref()
        .map(|p| p.iter().map(|f| path_key(f)).collect());
    let (todo, kept): (Vec<_>, Vec<_>) = list
        .files
        .iter()
        .partition(|f| picked.as_ref().is_none_or(|p| p.contains(&path_key(&f.path))));
    for f in &kept {
        ctx.log(&format!("KEEP [Downloads] {} : unticked", f.path.display()));
    }
    let kept_note = if kept.is_empty() {
        String::new()
    } else {
        format!("; kept {} unticked files", kept.len())
    };
    let (mut moved, mut skipped) = (0u64, 0u32);
    for f in todo {
        if ctx.ui.cancelled() {
            break;
        }
        let rc = ctx.recycle(&f.path);
        if rc == 0 && !f.path.exists() {
            moved += f.len;
            ctx.log(&format!("RECYCLE [Downloads] {}", f.path.display()));
        } else {
            skipped += 1;
            ctx.log(&format!(
                "SKIP [Downloads] {} : shell error 0x{rc:X}",
                f.path.display()
            ));
        }
    }
    // Moving to the Recycle Bin frees nothing yet, so Freed stays empty and the row is left out of the total.
    let note = format!(
        "moved {} GB to Recycle Bin (recoverable){kept_note}{cloud_note}",
        format_gb(Some(moved as i64))
    );
    let spec = RowSpec::new(&name, Mode::OptIn)
        .found(Some(found))
        .skipped(Some(skipped))
        .note(&note)
        .no_total()
        .folders(vec![dir]);
    report.add(ctx, "Downloads", spec);
}

/// Windows paths compare without regard to case or the separator used.
fn path_key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}
