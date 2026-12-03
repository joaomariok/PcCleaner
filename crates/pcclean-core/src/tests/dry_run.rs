//! A dry run must never change anything: every step, every opt-in switched on, admin and not.

use std::fs;
use std::path::Path;

use crate::ctx::Options;
use crate::report::{Mode, Row};
use crate::rules::{self, Rule, rules_path};
use crate::steps::{self, STEP_NAMES, StepDef};
use crate::sys::{CmdOutput, Hive, RegValues};
use crate::testing::{FakeSys, TestUi, junction, run_with, write_file};

/// A machine where every step finds something to measure.
pub(crate) fn rich_machine(t: &Path, admin: bool) -> FakeSys {
    let mut sys = FakeSys::new(t);
    sys.admin = admin;
    let profile = sys.env_dir("USERPROFILE");
    let local = sys.env_dir("LOCALAPPDATA");
    let windir = sys.env_dir("windir");
    write_file(&sys.env_dir("TEMP").join("old.tmp"), 10, 9);
    write_file(&windir.join(r"Temp\old.tmp"), 10, 9);
    write_file(&local.join(r"CrashDumps\app.dmp"), 10, 0);
    write_file(&windir.join("MEMORY.DMP"), 10, 0);
    write_file(&windir.join(r"SoftwareDistribution\Download\x.cab"), 10, 0);
    write_file(
        &windir.join(
            r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache\c",
        ),
        10,
        0,
    );
    let cache = t.join("toolcache");
    write_file(&cache.join(r"_cacache\x"), 10, 0);
    for tool in [
        "npm.cmd",
        "pnpm.cmd",
        "pip.exe",
        "poetry.exe",
        "yarn.cmd",
        "bun.exe",
        "go.exe",
        "uv.exe",
        "scoop.cmd",
        "dotnet.exe",
        "docker.exe",
    ] {
        sys.add_tool(tool);
    }
    write_file(&profile.join(r"miniforge3\Scripts\conda.exe"), 0, 0);
    write_file(&profile.join(r"miniforge3\pkgs\p.tar.bz2"), 10, 0);
    write_file(&profile.join(r".cargo\registry\src\i\c\lib.rs"), 10, 0);
    write_file(&profile.join(r".cargo\registry\cache\i\c.crate"), 10, 0);
    write_file(
        &sys.env_dir("APPDATA").join(r"Code\CachedExtensionVSIXs\x.vsix"),
        10,
        0,
    );
    write_file(&local.join(r"Microsoft\vscode-cpptools\ipch\a\x.ipch"), 10, 30);
    let scoop = profile.join("scoop");
    write_file(&scoop.join(r"cache\a.7z"), 10, 0);
    write_file(&scoop.join(r"apps\git\1\x"), 10, 0);
    write_file(&scoop.join(r"apps\git\2\x"), 10, 0);
    junction(&scoop.join(r"apps\git\current"), &scoop.join(r"apps\git\2"));
    let capcut = local.join(r"CapCut\Apps");
    write_file(&capcut.join(r"5.0.1\a"), 10, 0);
    write_file(&capcut.join(r"5.1.0\a"), 10, 0);
    fs::write(capcut.join("ProductInfo.xml"), "<p v=\"5.1.0\"/>").unwrap();
    write_file(&sys.downloads.clone().unwrap().join("old.zip"), 10, 365);
    write_file(&local.join(r"NVIDIA\DXCache\s.bin"), 10, 0);
    write_file(&sys.env_dir("SystemDrive").join(r"Windows.old\x"), 10, 0);
    let wsl = t.join(r"wsl\Ubuntu");
    write_file(&wsl.join("ext4.vhdx"), 10, 0);
    let mut v = RegValues::new();
    v.insert("BasePath".into(), wsl.display().to_string());
    sys.reg_tree.insert(
        (
            Hive::CurrentUser,
            r"software\microsoft\windows\currentversion\lxss".into(),
        ),
        vec![("{g}".into(), v)],
    );
    let bin = sys.drives[0]
        .root
        .join("$Recycle.Bin")
        .join(sys.sid.clone().unwrap());
    write_file(&bin.join("$RX.txt"), 10, 0);
    fs::write(
        bin.join("$IX.txt"),
        crate::recycle_bin::make_info_bytes(
            2,
            std::time::SystemTime::now() - std::time::Duration::from_secs(86_400 * 3),
            "C:\\x",
        ),
    )
    .unwrap();
    write_file(&local.join(r"Claude-Data\vm.img"), 10, 0);
    write_file(&profile.join(r".ollama\models\m"), 10, 0);
    // Folder rules: a browser cache (two profiles, cookies next to it), an app cache, the thumbnail
    // cache, and a custom folder in rules.json.
    let chrome = local.join(r"Google\Chrome\User Data");
    write_file(&chrome.join(r"Default\Cache\Cache_Data\f_000001"), 10, 0);
    write_file(&chrome.join(r"Profile 1\Code Cache\js\index"), 10, 0);
    write_file(&chrome.join(r"Default\Cookies"), 10, 0);
    write_file(
        &sys.env_dir("APPDATA").join(r"discord\Cache\Cache_Data\data_0"),
        10,
        0,
    );
    let explorer = local.join(r"Microsoft\Windows\Explorer");
    write_file(&explorer.join("thumbcache_96.db"), 10, 0);
    write_file(&explorer.join("iconcache_16.db"), 10, 0);
    write_file(&t.join(r"custom\build\old.obj"), 10, 0);
    let rules_file = rules_path(&local);
    fs::create_dir_all(rules_file.parent().unwrap()).unwrap();
    let custom = serde_json::json!({"rules": [
        {"id": "builds", "name": "Old builds", "paths": [t.join("custom")]}
    ]});
    fs::write(&rules_file, custom.to_string()).unwrap();
    sys.running_services = ["wuauserv".to_string(), "bits".to_string()].into();

    let cache_text = cache.display().to_string();
    let conda_json = r#"{"tarballs": {"total_size": 10}}"#.to_string();
    sys.respond(move |exe, args| {
        let a = args.join(" ");
        match exe {
            "conda.exe" => CmdOutput::ok(&[&conda_json]),
            "dism.exe" => CmdOutput::ok(&["Component Store Cleanup Recommended : Yes"]),
            "docker.exe" => CmdOutput::ok(&["Build Cache|1GB (100%)"]),
            "dotnet.exe" => CmdOutput::ok(&[&format!("{}: {cache_text}", args[2])]),
            _ if a.contains("cache")
                || a.contains("store")
                || a.contains("GOCACHE")
                || a.contains("config") =>
            {
                CmdOutput::ok(&[&cache_text])
            }
            _ => CmdOutput::failed(1, "unexpected"),
        }
    });
    sys
}

/// The rules the rich machine's rules.json gives (built-in plus its custom folder).
pub(crate) fn machine_rules(sys: &FakeSys) -> Vec<Rule> {
    let loaded = rules::load(&rules_path(&sys.env_dir("LOCALAPPDATA")));
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    loaded.rules
}

/// Every opt-in step of the engine ticked, so a new one is covered without touching this test.
fn every_opt_in(sys: &FakeSys) -> Options {
    Options {
        apply: false,
        opt_ins: steps::names_where(StepDef::is_opt_in).into_iter().collect(),
        deep_clean: true,
        rules: machine_rules(sys),
        ..Options::default()
    }
}

#[test]
fn dry_run_changes_nothing_with_every_step_and_opt_in() {
    for admin in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let sys = rich_machine(t.path(), admin);
        let ui = TestUi::answering(true);
        let run = run_with(&sys, &every_opt_in(&sys), &ui, &STEP_NAMES);
        assert_eq!(
            sys.change_log(),
            Vec::<String>::new(),
            "admin={admin}: a dry run changed something"
        );
        assert_eq!(
            run.blocked,
            0,
            "admin={admin}: a step tried a change in dry run: {:?}",
            run.log
                .iter()
                .filter(|l| l.starts_with("BLOCKED"))
                .collect::<Vec<_>>()
        );
        assert!(
            ui.confirms.lock().unwrap().is_empty(),
            "a dry run never asks for confirmation"
        );
        for step in STEP_NAMES {
            assert!(
                run.report.rows.iter().any(|r| r.step == step),
                "admin={admin}: step {step} produced no row"
            );
        }
        assert!(
            run.report.rows.iter().all(|r| r.freed_bytes.is_none()),
            "nothing is freed in a dry run"
        );
        // Only read-only commands were run.
        for q in sys.query_log() {
            let ok = [
                "config get",
                "config cache-dir",
                "store path",
                "cache dir",
                "pm cache",
                "env GOCACHE",
                "--dry-run",
                "--list",
                "/AnalyzeComponentStore",
                "system df",
            ]
            .iter()
            .any(|k| q.contains(k));
            assert!(ok, "unexpected query in dry run: {q}");
        }
        // Every file is still there.
        assert!(sys.env_dir("TEMP").join("old.tmp").exists());
        assert!(sys.downloads.clone().unwrap().join("old.zip").exists());
        assert!(t.path().join(r"custom\build\old.obj").exists());
    }
}

/// The opt-in steps, written out here rather than taken from the engine, so the tests below check the
/// engine's wiring against an independent list.
const OPT_INS: [&str; 8] = [
    "BrowserCache",
    "AppCache",
    "Thumbnails",
    "CustomFolders",
    "Downloads",
    "ShaderCache",
    "PreviousWindows",
    "Wsl",
];

/// The rich machine's rules, with only the `on` opt-ins ticked.
fn opts_with(sys: &FakeSys, on: &[&'static str]) -> Options {
    Options {
        opt_ins: on.iter().copied().collect(),
        rules: machine_rules(sys),
        ..Options::default()
    }
}

#[test]
fn each_opt_in_tick_switches_on_its_own_step_only() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    for on in OPT_INS {
        let run = run_with(&sys, &opts_with(&sys, &[on]), &TestUi::default(), &OPT_INS);
        for step in OPT_INS {
            let rows: Vec<&Row> = run.report.rows.iter().filter(|r| r.step == step).collect();
            assert!(!rows.is_empty(), "{step} reported no row");
            let want = if step == on { Mode::OptIn } else { Mode::OptInOff };
            for r in rows {
                assert_eq!(r.mode, want, "with {on} ticked: row '{}' of {step}", r.category);
            }
        }
    }
}

#[test]
fn an_apply_run_of_unticked_opt_ins_changes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    let opts = Options {
        apply: true,
        ..opts_with(&sys, &[])
    };
    let ui = TestUi::answering(true);
    let run = run_with(&sys, &opts, &ui, &OPT_INS);
    assert_eq!(sys.change_log(), Vec::<String>::new());
    assert!(
        ui.confirms.lock().unwrap().is_empty(),
        "nothing ticked, nothing asked"
    );
    assert_eq!(run.blocked, 0);
    assert!(run.report.rows.iter().all(|r| r.mode == Mode::OptInOff));
}

#[test]
fn apply_run_does_change_things() {
    // Sanity check of the dry-run test above: the same machine in apply mode produces changes.
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    let opts = Options {
        apply: true,
        ..Options::default()
    };
    let run = run_with(&sys, &opts, &TestUi::answering(false), &["Temp", "VSCode"]);
    assert!(!sys.change_log().is_empty());
    assert!(!sys.env_dir("TEMP").join("old.tmp").exists());
    assert_eq!(run.blocked, 0);
}

#[test]
fn apply_with_opt_ins_off_leaves_their_targets_alone() {
    let t = tempfile::tempdir().unwrap();
    let sys = rich_machine(t.path(), true);
    let opts = Options {
        apply: true,
        rules: machine_rules(&sys),
        ..Options::default()
    };
    let ui = TestUi::answering(true);
    let run = run_with(&sys, &opts, &ui, &STEP_NAMES);
    assert!(
        ui.confirms.lock().unwrap().is_empty(),
        "no opt-in, no confirmation"
    );
    for c in sys.change_log() {
        for forbidden in [
            "recycle ",
            "wsl.exe",
            "diskpart",
            "cleanmgr",
            "uv.exe cache clean",
            "regset ",
        ] {
            assert!(
                !c.starts_with(forbidden) && !c.contains(forbidden),
                "unexpected change: {c}"
            );
        }
    }
    let local = sys.env_dir("LOCALAPPDATA");
    let profile = sys.env_dir("USERPROFILE");
    for kept in [
        local.join(r"NVIDIA\DXCache\s.bin"),
        sys.env_dir("SystemDrive").join(r"Windows.old\x"),
        t.path().join(r"wsl\Ubuntu\ext4.vhdx"),
        profile.join(r".cargo\registry\cache\i\c.crate"),
        sys.downloads.clone().unwrap().join("old.zip"),
        local.join(r"Claude-Data\vm.img"),
        local.join(r"Google\Chrome\User Data\Default\Cache\Cache_Data\f_000001"),
        sys.env_dir("APPDATA").join(r"discord\Cache\Cache_Data\data_0"),
        local.join(r"Microsoft\Windows\Explorer\thumbcache_96.db"),
        t.path().join(r"custom\build\old.obj"),
    ] {
        assert!(
            kept.exists(),
            "opt-in or report-only target was touched: {}",
            kept.display()
        );
    }
    // Default categories did run.
    assert!(!sys.env_dir("TEMP").join("old.tmp").exists());
    assert!(!profile.join(r".cargo\registry\src\i").exists());
    assert_eq!(run.blocked, 0);
}
