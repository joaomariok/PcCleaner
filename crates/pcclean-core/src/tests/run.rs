//! The run both front doors share: the lock, the log and its header and totals.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::dry_run::rich_machine;
use crate::ctx::{Options, Ui};
use crate::instance;
use crate::rules::{self, rules_path};
use crate::run::{RunEnv, RunError, execute};
use crate::selection::Selection;
use crate::testing::FakeSys;

static LOCKS: AtomicUsize = AtomicUsize::new(0);

fn lock_name() -> String {
    format!(
        r"Local\PcCleanRunTest-{}-{}",
        std::process::id(),
        LOCKS.fetch_add(1, Ordering::SeqCst)
    )
}

fn env<'a>(sys: &'a FakeSys, logs: &Path, lock: &'a str) -> RunEnv<'a> {
    RunEnv {
        sys,
        log_dir: logs.to_path_buf(),
        rules_path: rules_path(&sys.env_dir("LOCALAPPDATA")),
        lock_name: lock,
    }
}

fn only(steps: &[&'static str]) -> Selection {
    Selection::new(Vec::new(), steps.to_vec()).unwrap()
}

/// Remembers the log path the run announced.
#[derive(Default)]
struct OpenedUi(Mutex<Option<PathBuf>>);

impl Ui for OpenedUi {
    fn opened(&self, log: &Path) {
        *self.0.lock().unwrap() = Some(log.to_path_buf());
    }
}

#[test]
fn a_run_logs_its_header_totals_and_free_space() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    let logs = tempfile::tempdir().unwrap();
    let name = lock_name();
    let env = env(&sys, logs.path(), &name);
    let rules = rules::load(&env.rules_path);
    let digest = rules.digest();
    let ui = OpenedUi::default();
    let done = execute(
        &env,
        Options::default(),
        &only(&["Temp"]),
        rules,
        "args=--only Temp",
        &ui,
    )
    .unwrap();

    assert_eq!(
        ui.0.lock().unwrap().as_deref(),
        Some(done.log_path.as_path()),
        "the front door learns the log before the steps run"
    );
    assert_eq!(done.rules_digest, digest);
    assert!(!done.admin);
    let text = fs::read_to_string(&done.log_path).unwrap();
    // Each line starts with the time of day.
    let lines: Vec<&str> = text.lines().map(|l| l.split_once(' ').unwrap().1).collect();
    assert_eq!(
        lines[0],
        "START mode=DRY RUN (nothing will be deleted) admin=false args=--only Temp"
    );
    assert!(
        lines[1].starts_with("RULES ") && lines[1].contains(&digest),
        "{}",
        lines[1]
    );
    assert!(lines.iter().any(|l| l.starts_with("ROW  User temp")), "{text}");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("ROW  TOTAL | found ") && l.ends_with("| freed -")),
        "{text}"
    );
    let last = lines.last().unwrap();
    assert!(last.starts_with("END | Free space (GB):"), "{last}");
}

#[test]
fn a_refused_run_writes_no_log_and_prunes_none() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    let logs = tempfile::tempdir().unwrap();
    // More than the 20 a new log would keep.
    for i in 0..25 {
        fs::write(logs.path().join(format!("old-{i:02}.log")), "x").unwrap();
    }
    let name = lock_name();
    let _held = instance::acquire(&name).unwrap();
    let env = env(&sys, logs.path(), &name);
    // The mutex is re-entrant per thread, so the competing run must come from another thread.
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            let rules = rules::load(&env.rules_path);
            execute(
                &env,
                Options::default(),
                &only(&["Temp"]),
                rules,
                "args=",
                &OpenedUi::default(),
            )
        })
        .join()
        .unwrap()
    });
    assert!(matches!(r, Err(RunError::Busy)), "{r:?}");
    assert_eq!(
        fs::read_dir(logs.path()).unwrap().count(),
        25,
        "no new log, and no old log pruned"
    );
}
