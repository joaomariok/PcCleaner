//! Steps that run folder rules (see [`crate::rules`]): browser caches, app caches, the thumbnail
//! cache and the user's custom folders. All four are opt-in; one row per rule.

use crate::ctx::Ctx;
use crate::fsops::{list_files, remove_empty_dirs, remove_file_list};
use crate::report::{Mode, Report, RowSpec};
use crate::rules::{CUSTOM_STEP, Rule, resolve};

pub fn browser_cache(ctx: &Ctx, report: &mut Report) {
    run_rules(ctx, report, "BrowserCache", ctx.opts.browser_cache);
}

pub fn app_cache(ctx: &Ctx, report: &mut Report) {
    run_rules(ctx, report, "AppCache", ctx.opts.app_cache);
}

pub fn thumbnails(ctx: &Ctx, report: &mut Report) {
    run_rules(ctx, report, "Thumbnails", ctx.opts.thumbnails);
}

pub fn custom_folders(ctx: &Ctx, report: &mut Report) {
    run_rules(ctx, report, CUSTOM_STEP, ctx.opts.custom_folders);
}

fn run_rules(ctx: &Ctx, report: &mut Report, step: &'static str, on: bool) {
    for rule in ctx.opts.rules.iter().filter(|r| r.step == step) {
        if ctx.ui.cancelled() {
            break;
        }
        run_rule(ctx, report, step, rule, on);
    }
}

fn run_rule(ctx: &Ctx, report: &mut Report, step: &'static str, rule: &Rule, on: bool) {
    ctx.ui.step(&rule.name);
    let env = |k: &str| ctx.env(k);
    let mut folders = Vec::new();
    let mut problems = Vec::new();
    for pattern in &rule.paths {
        match resolve(pattern, &env) {
            Ok(r) => {
                folders.extend(r.folders);
                for (path, why) in r.refused {
                    ctx.log(&format!("REFUSED [{}] {} : {why}", rule.name, path.display()));
                    problems.push(format!("refused {}: {why}", path.display()));
                }
            }
            Err(e) => {
                ctx.log(&format!("INVALID [{}] {e}", rule.name));
                problems.push(e);
            }
        }
    }
    folders.sort();
    folders.dedup();
    let mode = Mode::opt_in(on);
    if folders.is_empty() {
        // A built-in rule whose app is not installed adds no row; a custom folder says what is wrong.
        if step != CUSTOM_STEP && problems.is_empty() {
            return;
        }
        let note = if problems.is_empty() {
            "folder not found".to_string()
        } else {
            problems.join("; ")
        };
        report.add(ctx, step, RowSpec::new(&rule.name, mode).note(&note));
        return;
    }

    let files = list_files(ctx, &folders, rule.older_than_days, &rule.filter);
    let found = files.bytes();
    let patterns: Vec<&str> = rule.skip_if_running.iter().map(String::as_str).collect();
    let running = rule
        .skip_if_running
        .first()
        .filter(|_| ctx.process_running(&patterns));
    let mut notes = Vec::new();
    if rule.older_than_days > 0 {
        notes.push(format!("files older than {} days", rule.older_than_days));
    }
    notes.extend(problems);
    let spec = RowSpec::new(&rule.name, mode)
        .found(Some(found))
        .folders(folders.clone());

    if !(ctx.apply() && on) {
        if let Some(app) = running {
            notes.insert(0, format!("{app} is running: close it before cleaning"));
        }
        let note = notes.join("; ");
        report.add(ctx, step, spec.note(&note));
        return;
    }
    if let Some(app) = running {
        ctx.log(&format!("SKIP [{}] {app} is running", rule.name));
        notes.insert(0, format!("skipped: {app} is running"));
        let note = notes.join("; ");
        report.add(ctx, step, spec.freed(Some(0)).note(&note));
        return;
    }
    let r = remove_file_list(ctx, &files.files, &rule.name);
    // A rule for some files (thumbcache_*.db) owns only those files, not the folders around them.
    if rule.filter == "*" {
        for f in &folders {
            remove_empty_dirs(ctx, f, rule.older_than_days);
        }
    }
    let note = notes.join("; ");
    report.add(
        ctx,
        step,
        spec.freed(Some(r.freed as i64))
            .skipped(Some(r.skipped))
            .note(&note),
    );
}
