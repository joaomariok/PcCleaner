//! What the app's window asks the engine for. A scan, a DISM analysis and a clean are all derived
//! from one [`Request`] (the ticked steps and options), so the sizes a scan shows are measured with
//! the options the clean will use.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ctx::{Ctx, LogSink, Options, Ui};
use crate::engine;
use crate::report::{Report, Row, Totals};
use crate::rules::{self, CUSTOM_STEP};
pub use crate::run::RunEnv;
use crate::run::execute;
use crate::selection::{Preset, Selection};
use crate::steps::{ADMIN_STEPS, STEP_NAMES};
use crate::sys::Sys;
use crate::util::MAX_DAYS;

/// Steps that only clean when ticked; a preset never ticks Downloads, PreviousWindows or Wsl.
pub const OPT_IN_STEPS: [&str; 8] = [
    "BrowserCache",
    "AppCache",
    "Thumbnails",
    CUSTOM_STEP,
    "Downloads",
    "ShaderCache",
    "PreviousWindows",
    "Wsl",
];
/// The user's own folders: a preset neither ticks nor unticks this step.
pub const PRESET_FREE_STEP: &str = CUSTOM_STEP;
/// Slow (minutes); measured only when the user asks, never by a scan.
pub const ON_DEMAND_STEP: &str = "Dism";
/// Measured by every scan, never cleaned.
pub const REPORT_STEP: &str = "Report";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Dry run of every step except DISM.
    Scan,
    /// Dry run of DISM only.
    Analyze,
    /// Apply mode, ticked steps only.
    Clean,
}

/// The user's choices: ticked steps and the options that change what is measured or cleaned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Request {
    pub steps: Vec<String>,
    pub deep_clean: bool,
    pub older_than_days: u32,
    pub recycle_older_than_days: u32,
}

impl Default for Request {
    fn default() -> Self {
        preset_request(Preset::Standard)
    }
}

impl Request {
    /// Ticked steps that exist, in run order. The report step is never cleaned, so never ticked.
    pub fn ticked(&self) -> Vec<&'static str> {
        STEP_NAMES
            .iter()
            .copied()
            .filter(|s| *s != REPORT_STEP && self.steps.iter().any(|t| t.eq_ignore_ascii_case(s)))
            .collect()
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(bad) = self
            .steps
            .iter()
            .find(|t| !STEP_NAMES.iter().any(|s| s.eq_ignore_ascii_case(t)))
        {
            return Err(format!("Unknown step '{bad}'."));
        }
        if !(1..=MAX_DAYS).contains(&self.older_than_days) {
            return Err(format!(
                "The Downloads age must be between 1 and {MAX_DAYS} days."
            ));
        }
        if self.recycle_older_than_days > MAX_DAYS {
            return Err(format!(
                "The Recycle Bin age must be between 0 and {MAX_DAYS} days."
            ));
        }
        Ok(())
    }

    /// Engine options. Ticked opt-in steps switch their flag on.
    pub fn options(&self, apply: bool, run_start: std::time::SystemTime) -> Options {
        let ticked = self.ticked();
        let on = |s: &str| ticked.contains(&s);
        Options {
            apply,
            downloads: on("Downloads"),
            older_than_days: self.older_than_days,
            shader_cache: on("ShaderCache"),
            remove_previous_windows: on("PreviousWindows"),
            compact_wsl: on("Wsl"),
            deep_clean: self.deep_clean,
            recycle_older_than_days: self.recycle_older_than_days,
            run_start,
            browser_cache: on("BrowserCache"),
            app_cache: on("AppCache"),
            thumbnails: on("Thumbnails"),
            custom_folders: on(CUSTOM_STEP),
            ..Options::default()
        }
    }

    pub fn selection(&self, kind: Kind) -> Result<Selection, String> {
        match kind {
            Kind::Scan => Selection::new(vec![ON_DEMAND_STEP], Vec::new()),
            Kind::Analyze => Selection::new(Vec::new(), vec![ON_DEMAND_STEP]),
            Kind::Clean => {
                let ticked = self.ticked();
                if ticked.is_empty() {
                    return Err("Nothing is ticked.".into());
                }
                Selection::new(Vec::new(), ticked)
            }
        }
    }
}

/// The ticks and options a preset stands for, derived from [`Preset::apply`].
pub fn preset_request(preset: Preset) -> Request {
    let mut opts = Options::default();
    let mut skip = Vec::new();
    preset.apply(&mut opts, &mut skip);
    let opt_in_on = |s: &str| match s {
        "Downloads" => opts.downloads,
        "ShaderCache" => opts.shader_cache,
        "PreviousWindows" => opts.remove_previous_windows,
        "Wsl" => opts.compact_wsl,
        "BrowserCache" => opts.browser_cache,
        "AppCache" => opts.app_cache,
        "Thumbnails" => opts.thumbnails,
        CUSTOM_STEP => opts.custom_folders,
        _ => true,
    };
    Request {
        steps: STEP_NAMES
            .iter()
            .filter(|s| **s != REPORT_STEP && !skip.contains(s) && opt_in_on(s))
            .map(|s| s.to_string())
            .collect(),
        deep_clean: opts.deep_clean,
        older_than_days: opts.older_than_days,
        recycle_older_than_days: opts.recycle_older_than_days,
    }
}

/// What the window needs to know about each step.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepInfo {
    pub name: &'static str,
    pub admin: bool,
    pub opt_in: bool,
    pub on_demand: bool,
    pub report_only: bool,
    /// Presets leave this step's tick as it is (the user's custom folders).
    pub preset_free: bool,
}

pub fn step_infos() -> Vec<StepInfo> {
    STEP_NAMES
        .iter()
        .map(|&name| StepInfo {
            name,
            admin: ADMIN_STEPS.contains(&name),
            opt_in: OPT_IN_STEPS.contains(&name),
            on_demand: name == ON_DEMAND_STEP,
            report_only: name == REPORT_STEP,
            preset_free: name == PRESET_FREE_STEP,
        })
        .collect()
}

/// Progress sent to the window while a run works.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    Begin {
        step: &'static str,
        index: usize,
        total: usize,
    },
    Step {
        text: String,
    },
    Notice {
        text: String,
    },
    Finished {
        step: &'static str,
        rows: Vec<Row>,
    },
    /// The run waits until [`Control::answer`] (or cancel) replies.
    Confirm {
        title: String,
        details: Vec<String>,
    },
}

/// Shared between a run's worker thread and the window's commands: one run at a time, cancel, and
/// the answer to a pending confirmation.
#[derive(Default)]
pub struct Control {
    busy: AtomicBool,
    cancel: AtomicBool,
    pending: Mutex<Option<mpsc::Sender<bool>>>,
}

/// Held while a run works; dropping it frees the [`Control`] for the next run.
pub struct RunGuard(Arc<Control>);

impl Drop for RunGuard {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

impl Control {
    /// Starts a run; `None` while another run is busy.
    pub fn try_begin(self: &Arc<Self>) -> Option<RunGuard> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return None;
        }
        self.cancel.store(false, Ordering::SeqCst);
        Some(RunGuard(self.clone()))
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// Asks the run to stop after the current step (or file); a pending confirmation is answered no.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.answer(false);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Answers the pending confirmation. False if none was waiting.
    pub fn answer(&self, yes: bool) -> bool {
        let tx = self.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
        tx.is_some_and(|tx| tx.send(yes).is_ok())
    }
}

/// A [`Ui`] that turns the engine's hooks into [`Event`]s.
pub struct EventUi {
    control: Arc<Control>,
    emit: Box<dyn Fn(Event) + Send + Sync>,
}

impl EventUi {
    pub fn new(control: Arc<Control>, emit: impl Fn(Event) + Send + Sync + 'static) -> Self {
        EventUi {
            control,
            emit: Box::new(emit),
        }
    }
}

impl Ui for EventUi {
    fn begin(&self, step: &'static str, index: usize, total: usize) {
        (self.emit)(Event::Begin { step, index, total });
    }

    fn finished(&self, step: &'static str, rows: &[Row]) {
        (self.emit)(Event::Finished {
            step,
            rows: rows.to_vec(),
        });
    }

    fn step(&self, text: &str) {
        (self.emit)(Event::Step { text: text.into() });
    }

    fn notice(&self, text: &str) {
        (self.emit)(Event::Notice { text: text.into() });
    }

    fn confirm(&self, title: &str, details: &[String]) -> bool {
        if self.control.is_cancelled() {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        *self.control.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        (self.emit)(Event::Confirm {
            title: title.into(),
            details: details.to_vec(),
        });
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(yes) => return yes && !self.control.is_cancelled(),
                Err(RecvTimeoutError::Timeout) if self.control.is_cancelled() => {
                    self.control.answer(false);
                    return false;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn cancelled(&self) -> bool {
        self.control.is_cancelled()
    }
}

/// What a clean takes from the scan it follows. Not part of [`Request`], so never saved. Unknown keys
/// are an error: a misspelt key must not turn into "recycle every file".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Picks {
    /// Downloads files left ticked; `None` = every file still listed.
    pub downloads: Option<Vec<PathBuf>>,
    /// [`Outcome::rules_digest`] of that scan: the clean refuses to run if the rules changed since.
    pub rules_digest: Option<String>,
}

/// Result of a run, for the window.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub kind: Kind,
    pub report: Report,
    pub totals: Totals,
    pub admin: bool,
    pub log_path: PathBuf,
    /// Fingerprint of the folder rules this run used.
    pub rules_digest: String,
    /// Problems in rules.json (the run used the rest).
    pub rule_errors: Vec<String>,
}

/// Runs a scan, analysis or clean on the calling thread (see [`crate::run::execute`]). Everything
/// that can refuse the request is checked before the run takes the lock or opens a log.
pub fn run(env: &RunEnv, kind: Kind, req: &Request, picks: &Picks, ui: &dyn Ui) -> Result<Outcome, String> {
    req.validate()?;
    let selection = req.selection(kind)?;
    let apply = kind == Kind::Clean;
    let mut opts = req.options(apply, env.sys.now());
    let loaded = rules::load(&env.rules_path);
    if apply && picks.rules_digest.as_ref().is_some_and(|d| *d != loaded.digest()) {
        return Err(
            "The folder rules changed since the last scan (rules.json was edited). Scan again before \
             cleaning. Nothing was done."
                .into(),
        );
    }
    if apply {
        opts.downloads_picked = picks.downloads.clone();
    }
    let start = format!(
        "app={kind:?} steps={} deepClean={} olderThanDays={} recycleOlderThanDays={}",
        req.ticked().join(","),
        req.deep_clean,
        req.older_than_days,
        req.recycle_older_than_days
    );
    let done = execute(env, opts, &selection, loaded, &start, ui).map_err(|e| e.to_string())?;
    Ok(Outcome {
        kind,
        report: done.report,
        totals: done.totals,
        admin: done.admin,
        log_path: done.log_path,
        rules_digest: done.rules_digest,
        rule_errors: done.rule_errors,
    })
}

struct Quiet;

impl LogSink for Quiet {
    fn line(&self, _text: &str) {}
}

impl Ui for Quiet {}

/// Free space of every local drive, keyed by `C:`.
pub fn drives(sys: &dyn Sys) -> BTreeMap<String, u64> {
    let opts = Options::default();
    engine::drive_free(&Ctx::new(sys, &opts, &Quiet, &Quiet))
}
