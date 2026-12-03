//! Runs the selected steps in order and collects the report.

use std::collections::BTreeMap;

use crate::ctx::Ctx;
use crate::report::Report;
use crate::selection::Selection;
use crate::steps::{STEP_NAMES, run_step};
use crate::sys::DriveKind;

/// Free space of every connected local drive (fixed and removable), keyed by `C:`.
pub fn drive_free(ctx: &Ctx) -> BTreeMap<String, u64> {
    ctx.drives()
        .into_iter()
        .filter(|d| matches!(d.kind, DriveKind::Fixed | DriveKind::Removable))
        .filter_map(|d| d.free.map(|f| (d.name(), f)))
        .collect()
}

pub fn run(ctx: &Ctx, selection: &Selection) -> Report {
    let mut report = Report::new(ctx.apply());
    report.not_run = selection.not_run().iter().map(|s| s.to_string()).collect();
    if !report.not_run.is_empty() {
        ctx.log(&format!("STEPS not run: {}", report.not_run.join(", ")));
    }
    report.free_before = drive_free(ctx);
    let steps: Vec<&'static str> = STEP_NAMES.iter().copied().filter(|s| selection.runs(s)).collect();
    for (i, name) in steps.iter().copied().enumerate() {
        if ctx.ui.cancelled() {
            report.cancelled = true;
            ctx.log("CANCELLED by user");
            break;
        }
        ctx.ui.begin(name, i, steps.len());
        let first_row = report.rows.len();
        run_step(ctx, &mut report, name);
        ctx.ui.finished(name, &report.rows[first_row..]);
    }
    report.free_after = drive_free(ctx);
    report
}
