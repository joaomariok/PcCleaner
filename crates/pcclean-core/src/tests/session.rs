//! The app's scan / analyze / clean API: requests, presets, events, confirmations, cancel and the lock.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};

use super::dry_run::rich_machine;
use crate::instance;
use crate::rules::rules_path;
use crate::selection::Preset;
use crate::session::{
    Control, Event, EventUi, Kind, Outcome, Picks, Request, RunEnv, drives, preset_request, run, step_infos,
};
use crate::steps::STEP_NAMES;
use crate::testing::{FakeSys, TestUi, write_file};

static LOCK_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn lock_name() -> String {
    format!(
        r"Local\PcCleanSessionTest-{}-{}",
        std::process::id(),
        LOCK_COUNTER.fetch_add(1, Ordering::SeqCst)
    )
}

fn req(steps: &[&str]) -> Request {
    Request {
        steps: steps.iter().map(|s| s.to_string()).collect(),
        ..Request::default()
    }
}

/// Runs on the fake machine with a fresh log folder and lock; returns the events too.
fn run_collect(sys: &FakeSys, kind: Kind, request: &Request) -> (Outcome, Vec<Event>) {
    let (out, events, _) = try_run(sys, kind, request, &Picks::default());
    (out.unwrap(), events)
}

/// Like [`run_collect`], with picks, and the run's log text (the log folder is gone afterwards).
fn try_run(
    sys: &FakeSys,
    kind: Kind,
    request: &Request,
    picks: &Picks,
) -> (Result<Outcome, String>, Vec<Event>, String) {
    let logs = tempfile::tempdir().unwrap();
    let name = lock_name();
    let env = RunEnv {
        sys,
        log_dir: logs.path().to_path_buf(),
        rules_path: rules_path(&sys.env_dir("LOCALAPPDATA")),
        lock_name: &name,
    };
    let events = Arc::new(Mutex::new(Vec::new()));
    let ev = events.clone();
    let ui = EventUi::new(Arc::new(Control::default()), move |e| ev.lock().unwrap().push(e));
    let out = run(&env, kind, request, picks, &ui);
    let log = match &out {
        Ok(o) => std::fs::read_to_string(&o.log_path).expect("the run wrote its log"),
        Err(_) => String::new(),
    };
    let events = events.lock().unwrap().clone();
    (out, events, log)
}

fn steps_of(out: &Outcome) -> Vec<&'static str> {
    let mut s: Vec<&'static str> = out.report.rows.iter().map(|r| r.step).collect();
    s.dedup();
    s
}

// ---- presets and requests ------------------------------------------------------------------------

#[test]
fn presets_tick_what_the_cli_presets_run() {
    let opt_ins = [
        "BrowserCache",
        "AppCache",
        "Thumbnails",
        "CustomFolders",
        "Downloads",
        "ShaderCache",
        "PreviousWindows",
        "Wsl",
    ];
    let standard = preset_request(Preset::Standard);
    let expected: Vec<&str> = STEP_NAMES
        .iter()
        .copied()
        .filter(|s| *s != "Report" && !opt_ins.contains(s))
        .collect();
    assert_eq!(standard.ticked(), expected);
    assert!(!standard.deep_clean);
    assert_eq!(Request::default(), standard, "the default is Standard");

    let quick = preset_request(Preset::Quick);
    let admin = [
        "WindowsUpdate",
        "DeliveryOptimization",
        "PreviousWindows",
        "Wsl",
        "Dism",
    ];
    let expected_quick: Vec<&str> = expected.iter().copied().filter(|s| !admin.contains(s)).collect();
    assert_eq!(quick.ticked(), expected_quick);

    let deep = preset_request(Preset::Deep);
    assert!(deep.deep_clean);
    let extra = ["BrowserCache", "AppCache", "Thumbnails", "ShaderCache"];
    for s in extra {
        assert!(deep.ticked().contains(&s), "deep ticks {s}");
    }
    assert_eq!(deep.ticked().len(), expected.len() + extra.len());

    for p in [quick, standard, deep] {
        for never in ["Downloads", "PreviousWindows", "Wsl", "CustomFolders"] {
            assert!(!p.ticked().contains(&never), "a preset ticked {never}");
        }
        assert_eq!((p.older_than_days, p.recycle_older_than_days), (90, 0));
    }
}

#[test]
fn ticked_opt_ins_switch_their_flags_on() {
    let r = Request {
        steps: vec![
            "downloads".into(),
            "Wsl".into(),
            "Temp".into(),
            "browsercache".into(),
            "CustomFolders".into(),
        ],
        deep_clean: true,
        older_than_days: 30,
        recycle_older_than_days: 7,
    };
    let o = r.options(true, SystemTime::now());
    assert!(o.apply && o.deep_clean);
    assert_eq!(
        o.opt_ins.iter().copied().collect::<Vec<_>>(),
        ["BrowserCache", "CustomFolders", "Downloads", "Wsl"],
        "the ticked opt-ins, by their own names; Temp is not an opt-in"
    );
    assert!(
        o.rules.is_empty() && o.downloads_picked.is_none(),
        "filled in by the run"
    );
    assert_eq!((o.older_than_days, o.recycle_older_than_days), (30, 7));
    assert!(!r.options(false, SystemTime::now()).apply);
}

#[test]
fn scan_skips_dism_analyze_runs_only_dism_clean_runs_only_ticks() {
    let r = req(&["Temp", "Report", "Dism"]);
    let scan = r.selection(Kind::Scan).unwrap();
    assert_eq!(scan.not_run(), vec!["Dism"]);
    let analyze = r.selection(Kind::Analyze).unwrap();
    assert!(analyze.runs("Dism") && !analyze.runs("Temp"));
    let clean = r.selection(Kind::Clean).unwrap();
    let runs: Vec<&str> = STEP_NAMES.iter().copied().filter(|s| clean.runs(s)).collect();
    assert_eq!(runs, vec!["Temp", "Dism"], "Report is never cleaned");
    assert!(req(&[]).selection(Kind::Clean).is_err());
    assert!(req(&["Report"]).selection(Kind::Clean).is_err());
}

#[test]
fn invalid_requests_are_refused_before_anything_runs() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    let logs = tempfile::tempdir().unwrap();
    let name = lock_name();
    let env = RunEnv {
        sys: &sys,
        log_dir: logs.path().to_path_buf(),
        rules_path: rules_path(&sys.env_dir("LOCALAPPDATA")),
        lock_name: &name,
    };
    let bad = [
        req(&["Temp", "Nope"]),
        Request {
            older_than_days: 0,
            ..req(&["Downloads"])
        },
        Request {
            recycle_older_than_days: 3651,
            ..req(&["RecycleBin"])
        },
        req(&[]),
    ];
    for r in bad {
        assert!(
            run(&env, Kind::Clean, &r, &Picks::default(), &TestUi::default()).is_err(),
            "{r:?}"
        );
    }
    assert!(sys.change_log().is_empty());
    assert_eq!(
        std::fs::read_dir(logs.path()).unwrap().count(),
        0,
        "no log written"
    );
}

#[test]
fn step_infos_flag_admin_opt_in_on_demand_and_report_steps() {
    let infos = step_infos();
    assert_eq!(infos.len(), STEP_NAMES.len());
    let get = |n: &str| infos.iter().find(|i| i.name == n).unwrap();
    assert!(get("WindowsUpdate").admin && !get("Temp").admin);
    assert!(get("Wsl").opt_in && get("Wsl").admin);
    assert!(get("Dism").on_demand && !get("Temp").on_demand);
    assert!(get("Report").report_only);
    for s in ["BrowserCache", "AppCache", "Thumbnails", "CustomFolders"] {
        assert!(get(s).opt_in && !get(s).admin, "{s}");
    }
    let free: Vec<&str> = infos.iter().filter(|i| i.preset_free).map(|i| i.name).collect();
    assert_eq!(free, vec!["CustomFolders"]);
    let asks: Vec<&str> = infos.iter().filter(|i| i.asks_first).map(|i| i.name).collect();
    assert_eq!(asks, vec!["PreviousWindows", "Wsl"]);
    assert_eq!(get("Temp").label, "Temporary files");
    assert_eq!(get("ShaderCache").cli_flag, Some("--shader-cache"));
    assert_eq!(get("Temp").cli_flag, None);
    assert!(get("Dism").hint.contains("several minutes"));
    let json = serde_json::to_value(get("Wsl")).unwrap();
    assert_eq!(json["asksFirst"], true);
    assert_eq!(json["cliFlag"], "--compact-wsl");
    assert_eq!(json["label"], "WSL disk compaction");
}

// ---- runs ---------------------------------------------------------------------------------------

#[test]
fn scan_measures_every_step_but_dism_reports_progress_and_changes_nothing() {
    for admin in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let sys = rich_machine(t.path(), admin);
        let (out, events) = run_collect(&sys, Kind::Scan, &Request::default());
        assert!(
            sys.change_log().is_empty(),
            "admin={admin}: a scan changed something"
        );
        assert_eq!(out.kind, Kind::Scan);
        assert!(!out.report.apply);
        assert!(out.log_path.to_string_lossy().ends_with("-dryrun.log"));

        let expected: Vec<&str> = STEP_NAMES.iter().copied().filter(|s| *s != "Dism").collect();
        assert_eq!(steps_of(&out), expected, "admin={admin}");
        let begins: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                Event::Begin { step, total, .. } => {
                    assert_eq!(*total, expected.len());
                    Some(*step)
                }
                _ => None,
            })
            .collect();
        assert_eq!(begins, expected);
        let finished_rows: usize = events
            .iter()
            .map(|e| match e {
                Event::Finished { rows, .. } => rows.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(finished_rows, out.report.rows.len(), "every row was sent live");
        assert!(!events.iter().any(|e| matches!(e, Event::Confirm { .. })));

        // Report-only rows carry their folders; non-admin rows say they need admin.
        let claude = out
            .report
            .rows
            .iter()
            .find(|r| r.category.starts_with("Claude-Data"))
            .unwrap();
        assert_eq!(claude.folders.len(), 1);
        assert!(claude.folders[0].ends_with("Claude-Data"));
        for r in &out.report.rows {
            assert_eq!(r.needs_admin, r.note == "needs admin", "{}", r.category);
        }
        let wu = out
            .report
            .rows
            .iter()
            .find(|r| r.step == "WindowsUpdate")
            .unwrap();
        assert_eq!(wu.needs_admin, !admin);
    }
}

#[test]
fn analyze_runs_dism_only() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    let (out, _) = run_collect(&sys, Kind::Analyze, &Request::default());
    assert_eq!(steps_of(&out), vec!["Dism"]);
    assert!(out.report.rows[0].note.starts_with("recommended: Yes"));
    assert!(sys.change_log().is_empty());
}

#[test]
fn clean_runs_only_the_ticked_steps() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    let r = req(&["Temp", "Downloads", "Report"]);
    let (out, _) = run_collect(&sys, Kind::Clean, &r);
    assert!(out.report.apply);
    assert!(out.log_path.to_string_lossy().ends_with("-apply.log"));
    assert_eq!(steps_of(&out), vec!["Temp", "Downloads"]);
    assert!(
        !sys.env_dir("TEMP").join("old.tmp").exists(),
        "ticked Temp cleaned"
    );
    assert!(
        !sys.downloads.clone().unwrap().join("old.zip").exists(),
        "ticked Downloads recycled"
    );
    let local = sys.env_dir("LOCALAPPDATA");
    assert!(
        local.join(r"NVIDIA\DXCache\s.bin").exists(),
        "unticked opt-in kept"
    );
    assert!(
        local
            .join(r"Google\Chrome\User Data\Default\Cache\Cache_Data\f_000001")
            .exists()
            && t.path().join(r"custom\build\old.obj").exists(),
        "unticked rule steps kept"
    );
    assert!(
        sys.env_dir("APPDATA")
            .join(r"Code\CachedExtensionVSIXs\x.vsix")
            .exists(),
        "unticked default step kept"
    );
    assert!(local.join(r"Claude-Data\vm.img").exists(), "report-only kept");
}

#[test]
fn clean_of_the_rule_steps_empties_caches_but_keeps_what_is_beside_them() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    let r = req(&["BrowserCache", "AppCache", "Thumbnails", "CustomFolders"]);
    let (out, _) = run_collect(&sys, Kind::Clean, &r);
    assert_eq!(
        steps_of(&out),
        vec!["BrowserCache", "AppCache", "Thumbnails", "CustomFolders"]
    );
    assert!(out.rule_errors.is_empty(), "{:?}", out.rule_errors);
    let local = sys.env_dir("LOCALAPPDATA");
    let chrome = local.join(r"Google\Chrome\User Data");
    let explorer = local.join(r"Microsoft\Windows\Explorer");
    for gone in [
        chrome.join(r"Default\Cache\Cache_Data\f_000001"),
        chrome.join(r"Profile 1\Code Cache\js\index"),
        sys.env_dir("APPDATA").join(r"discord\Cache\Cache_Data\data_0"),
        explorer.join("thumbcache_96.db"),
        t.path().join(r"custom\build\old.obj"),
    ] {
        assert!(!gone.exists(), "not cleaned: {}", gone.display());
    }
    for kept in [chrome.join(r"Default\Cookies"), explorer.join("iconcache_16.db")] {
        assert!(kept.exists(), "touched: {}", kept.display());
    }
    assert!(
        chrome.join(r"Default\Cache").is_dir(),
        "the cache folder itself stays"
    );
    let row = out
        .report
        .rows
        .iter()
        .find(|r| r.category == "Old builds")
        .unwrap();
    assert_eq!((row.freed_bytes, row.skipped), (Some(10), Some(0)));
}

#[test]
fn a_clean_refuses_rules_that_changed_since_the_scan() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    let r = req(&["CustomFolders"]);
    let (scan, _) = run_collect(&sys, Kind::Scan, &r);
    let digest = scan.rules_digest.clone();
    assert_eq!(digest, run_collect(&sys, Kind::Scan, &r).0.rules_digest, "stable");

    // rules.json is edited between the scan and the clean.
    write_file(&t.path().join(r"other\x.bin"), 10, 0);
    let file = rules_path(&sys.env_dir("LOCALAPPDATA"));
    let edited = serde_json::json!({"rules": [
        {"id": "builds", "name": "Old builds", "paths": [t.path().join("custom")]},
        {"id": "other", "name": "Other", "paths": [t.path().join("other")]}
    ]});
    std::fs::write(&file, edited.to_string()).unwrap();
    let picks = Picks {
        rules_digest: Some(digest),
        ..Picks::default()
    };
    let (refused, events, _) = try_run(&sys, Kind::Clean, &r, &picks);
    assert!(refused.unwrap_err().contains("rules changed"));
    assert!(events.is_empty() && sys.change_log().is_empty(), "nothing ran");
    assert!(t.path().join(r"other\x.bin").exists());

    // A new scan gives the digest the clean accepts.
    let fresh = Picks {
        rules_digest: Some(run_collect(&sys, Kind::Scan, &r).0.rules_digest),
        ..Picks::default()
    };
    let (out, _, _) = try_run(&sys, Kind::Clean, &r, &fresh);
    assert!(out.is_ok());
    assert!(!t.path().join(r"other\x.bin").exists());
}

#[test]
fn a_clean_recycles_only_the_picked_downloads() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    let dl = sys.downloads.clone().unwrap();
    write_file(&dl.join("keep.iso"), 10, 400);
    let (scan, _) = run_collect(&sys, Kind::Scan, &req(&["Downloads"]));
    assert_eq!(scan.report.downloads.len(), 2);
    let row = scan.report.rows.iter().find(|r| r.step == "Downloads").unwrap();
    assert_eq!(
        row.folders,
        vec![dl.clone()],
        "the window can open and shorten paths"
    );
    // The window sends the ticked files; case and a file that is gone do not matter.
    let picks = Picks {
        downloads: Some(vec![
            std::path::PathBuf::from(dl.join("old.zip").to_string_lossy().to_uppercase()),
            dl.join("gone.txt"),
        ]),
        rules_digest: Some(scan.rules_digest.clone()),
    };
    let (out, _, _) = try_run(&sys, Kind::Clean, &req(&["Downloads"]), &picks);
    let out = out.unwrap();
    assert!(!dl.join("old.zip").exists() && dl.join("keep.iso").exists());
    let recycled: Vec<String> = sys
        .change_log()
        .into_iter()
        .filter(|c| c.starts_with("recycle "))
        .collect();
    assert_eq!(recycled.len(), 1, "{recycled:?}");
    assert!(out.report.rows[0].note.contains("kept 1 unticked files"));
}

#[test]
fn rules_file_problems_reach_the_window_and_the_log() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    std::fs::write(rules_path(&sys.env_dir("LOCALAPPDATA")), "{ not json").unwrap();
    let (out, _, log) = try_run(&sys, Kind::Scan, &Request::default(), &Picks::default());
    let out = out.unwrap();
    assert_eq!(out.rule_errors.len(), 1);
    assert!(out.rule_errors[0].contains("only the built-in rules"));
    assert!(!out.report.rows.iter().any(|r| r.step == "CustomFolders"));
    assert!(out.report.rows.iter().any(|r| r.category == "Chrome cache"));
    assert!(log.contains("RULES error: rules.json is not valid"), "{log}");
}

#[test]
fn clean_waits_for_the_windows_answer_before_compacting_wsl() {
    for answer in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let mut sys = rich_machine(t.path(), true);
        sys.respond(|_, _| crate::sys::CmdOutput::ok(&[]));
        let logs = tempfile::tempdir().unwrap();
        let name = lock_name();
        let env = RunEnv {
            sys: &sys,
            log_dir: logs.path().to_path_buf(),
            rules_path: rules_path(&sys.env_dir("LOCALAPPDATA")),
            lock_name: &name,
        };
        let control = Arc::new(Control::default());
        let (tx, rx) = mpsc::channel::<Event>();
        let tx = Mutex::new(tx);
        let ui = EventUi::new(control.clone(), move |e| {
            let _ = tx.lock().unwrap().send(e);
        });
        let out = std::thread::scope(|s| {
            let worker = s.spawn(|| run(&env, Kind::Clean, &req(&["Wsl"]), &Picks::default(), &ui));
            loop {
                match rx.recv_timeout(Duration::from_secs(20)).expect("no confirmation") {
                    Event::Confirm { title, details } => {
                        assert!(title.contains("wsl --shutdown"));
                        assert!(details[0].contains("ext4.vhdx"));
                        break;
                    }
                    _ => continue,
                }
            }
            assert!(sys.change_log().is_empty(), "nothing before the answer");
            assert!(control.answer(answer));
            worker.join().unwrap().unwrap()
        });
        let row = &out.report.rows[0];
        let changes = sys.change_log();
        if answer {
            assert!(changes.iter().any(|c| c.contains("wsl.exe --shutdown")));
            assert!(changes.iter().any(|c| c.starts_with("diskpart")));
        } else {
            assert_eq!(row.note, "cancelled by user");
            assert!(changes.is_empty(), "{changes:?}");
        }
    }
}

#[test]
fn cancel_answers_a_pending_confirmation_with_no() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    let logs = tempfile::tempdir().unwrap();
    let name = lock_name();
    let env = RunEnv {
        sys: &sys,
        log_dir: logs.path().to_path_buf(),
        rules_path: rules_path(&sys.env_dir("LOCALAPPDATA")),
        lock_name: &name,
    };
    let control = Arc::new(Control::default());
    let (tx, rx) = mpsc::channel::<Event>();
    let tx = Mutex::new(tx);
    let ui = EventUi::new(control.clone(), move |e| {
        let _ = tx.lock().unwrap().send(e);
    });
    let out = std::thread::scope(|s| {
        let worker = s.spawn(|| {
            run(
                &env,
                Kind::Clean,
                &req(&["PreviousWindows", "RecycleBin"]),
                &Picks::default(),
                &ui,
            )
        });
        while !matches!(
            rx.recv_timeout(Duration::from_secs(20)).expect("no confirmation"),
            Event::Confirm { .. }
        ) {}
        control.cancel();
        worker.join().unwrap().unwrap()
    });
    let row = out
        .report
        .rows
        .iter()
        .find(|r| r.step == "PreviousWindows")
        .unwrap();
    assert_eq!(row.note, "cancelled by user");
    assert!(out.report.cancelled, "the steps after it did not run");
    assert!(sys.change_log().is_empty());
}

#[test]
fn cancel_stops_a_scan_between_steps() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    let logs = tempfile::tempdir().unwrap();
    let name = lock_name();
    let env = RunEnv {
        sys: &sys,
        log_dir: logs.path().to_path_buf(),
        rules_path: rules_path(&sys.env_dir("LOCALAPPDATA")),
        lock_name: &name,
    };
    let control = Arc::new(Control::default());
    let c2 = control.clone();
    let ui = EventUi::new(control.clone(), move |e| {
        if let Event::Begin { index: 1, .. } = e {
            c2.cancel();
        }
    });
    let out = run(&env, Kind::Scan, &Request::default(), &Picks::default(), &ui).unwrap();
    assert!(out.report.cancelled);
    assert_eq!(steps_of(&out), vec!["Temp", "Dumps"]);
    let log = std::fs::read_to_string(&out.log_path).unwrap();
    assert!(log.contains("CANCELLED by user") && log.contains("END cancelled"));
}

#[test]
fn a_run_is_refused_while_another_holds_the_lock() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), false);
    let logs = tempfile::tempdir().unwrap();
    let name = lock_name();
    let _held = instance::acquire(&name).unwrap();
    let env = RunEnv {
        sys: &sys,
        log_dir: logs.path().to_path_buf(),
        rules_path: rules_path(&sys.env_dir("LOCALAPPDATA")),
        lock_name: &name,
    };
    // The mutex is re-entrant per thread, so the competing run must come from another thread.
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            run(
                &env,
                Kind::Scan,
                &Request::default(),
                &Picks::default(),
                &TestUi::default(),
            )
        })
        .join()
        .unwrap()
    });
    assert!(r.unwrap_err().contains("already running"));
}

// ---- control ------------------------------------------------------------------------------------

#[test]
fn control_allows_one_run_at_a_time_and_resets_cancel() {
    let c = Arc::new(Control::default());
    let g = c.try_begin().unwrap();
    assert!(c.is_busy() && c.try_begin().is_none());
    c.cancel();
    assert!(c.is_cancelled());
    drop(g);
    assert!(!c.is_busy());
    let _g = c.try_begin().unwrap();
    assert!(!c.is_cancelled(), "a new run starts uncancelled");
    assert!(!c.answer(true), "nothing was waiting for an answer");
}

#[test]
fn a_cancelled_run_never_asks() {
    let c = Arc::new(Control::default());
    let _g = c.try_begin().unwrap();
    c.cancel();
    let asked = Arc::new(AtomicUsize::new(0));
    let a2 = asked.clone();
    let ui = EventUi::new(c, move |_| {
        a2.fetch_add(1, Ordering::SeqCst);
    });
    assert!(!crate::ctx::Ui::confirm(&ui, "x", &[]));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[test]
fn drives_lists_free_space() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let d = drives(&sys);
    assert_eq!(d.values().copied().collect::<Vec<_>>(), vec![100u64 << 30]);
}

#[test]
fn events_serialize_with_a_type_tag_in_camel_case() {
    let v = serde_json::to_value(Event::Begin {
        step: "Temp",
        index: 0,
        total: 24,
    })
    .unwrap();
    assert_eq!(
        v,
        serde_json::json!({"type": "begin", "step": "Temp", "index": 0, "total": 24})
    );
    // Picks fail closed: a misspelt key is an error, not "recycle every file".
    let p: Picks =
        serde_json::from_value(serde_json::json!({"downloads": ["C:\\d\\a.zip"], "rulesDigest": "abc"}))
            .unwrap();
    assert_eq!(p.downloads.unwrap().len(), 1);
    assert_eq!(p.rules_digest.as_deref(), Some("abc"));
    for bad in [
        serde_json::json!({"download": []}),
        serde_json::json!({"rules_digest": "abc"}),
    ] {
        assert!(serde_json::from_value::<Picks>(bad.clone()).is_err(), "{bad}");
    }
    let r = serde_json::to_value(Request::default()).unwrap();
    for k in ["steps", "deepClean", "olderThanDays", "recycleOlderThanDays"] {
        assert!(r.get(k).is_some(), "{k}");
    }
}
