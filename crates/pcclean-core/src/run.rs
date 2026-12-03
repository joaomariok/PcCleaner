//! One run, whoever asked for it: the window's scan, analysis or clean (through
//! [`crate::session::run`]) and the console. Both front doors decide what to run; this takes the
//! single-instance lock, opens the log, writes its header, runs the steps and writes the totals.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::ctx::{Ctx, LogSink, Options, Ui};
use crate::engine;
use crate::instance;
use crate::log::FileLog;
use crate::report::{Report, Totals};
use crate::rules::LoadedRules;
use crate::selection::Selection;
use crate::sys::Sys;
use crate::util::format_gb;

/// Where a run happens: the machine, the log folder, the rules file and the single-instance lock's name.
pub struct RunEnv<'a> {
    pub sys: &'a dyn Sys,
    pub log_dir: PathBuf,
    pub rules_path: PathBuf,
    pub lock_name: &'a str,
}

/// Why a run did not start. Nothing was done either way.
#[derive(Debug)]
pub enum RunError {
    /// Another PcClean run holds the lock. No log was written.
    Busy,
    /// The log could not be created.
    Log(io::Error),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Busy => f.write_str("PcClean is already running in another window. Nothing was done."),
            RunError::Log(e) => write!(f, "Could not create the log: {e}"),
        }
    }
}

/// What a run produced.
#[derive(Debug)]
pub struct Finished {
    pub report: Report,
    pub totals: Totals,
    pub admin: bool,
    pub log_path: PathBuf,
    /// Fingerprint of the folder rules the run used.
    pub rules_digest: String,
    /// Problems in rules.json (the run used the rest).
    pub rule_errors: Vec<String>,
}

/// How the log and the console name a run's mode.
pub fn mode_text(apply: bool) -> &'static str {
    if apply {
        "APPLY (files will be deleted)"
    } else {
        "DRY RUN (nothing will be deleted)"
    }
}

/// Runs `selection` with `opts` and the folder `rules`, on the calling thread.
///
/// The lock is taken before the log is created, because creating a log prunes the old ones: a run
/// that is refused must leave the log folder alone. The lock is a mutex owned by the thread that
/// takes it, so the whole run stays on this thread. `start` ends the START line: what asked for the
/// run and with which choices.
pub fn execute(
    env: &RunEnv,
    mut opts: Options,
    selection: &Selection,
    rules: LoadedRules,
    start: &str,
    ui: &dyn Ui,
) -> Result<Finished, RunError> {
    let Some(lock) = instance::acquire(env.lock_name) else {
        return Err(RunError::Busy);
    };
    let log = FileLog::create(&env.log_dir, opts.apply, opts.run_start).map_err(RunError::Log)?;
    let admin = env.sys.is_admin();
    log.line(&format!(
        "START mode={} admin={admin} {start}",
        mode_text(opts.apply)
    ));
    let rules_digest = rules.digest();
    log.line(&format!(
        "RULES {} in effect ({rules_digest}); {}",
        rules.rules.len(),
        rules_file_note(&env.rules_path, opts.downloads_picked.as_ref().map(Vec::len))
    ));
    for e in &rules.errors {
        log.line(&format!("RULES error: {e}"));
    }
    opts.rules = rules.rules;
    ui.opened(log.path());

    let ctx = Ctx::new(env.sys, &opts, &log, ui);
    let report = engine::run(&ctx, selection);
    let totals = report.totals();
    log.line(&format!(
        "ROW  TOTAL | found {} | freed {}",
        format_gb(Some(totals.found_bytes as i64)),
        if opts.apply {
            format_gb(Some(totals.freed_bytes))
        } else {
            "-".into()
        }
    ));
    let end = if report.cancelled { "END cancelled" } else { "END" };
    log.line(&format!("{end} | {}", report.free_space_line()));
    drop(lock);
    Ok(Finished {
        report,
        totals,
        admin,
        log_path: log.path().to_path_buf(),
        rules_digest,
        rule_errors: rules.errors,
    })
}

fn rules_file_note(path: &Path, picked: Option<usize>) -> String {
    let file = format!("file {}", path.display());
    match picked {
        Some(n) => format!("{file}; {n} Downloads files picked"),
        None => file,
    }
}
