//! A dry run must never change anything: all 25 steps, every opt-in switched on, admin and not.

use std::fs;
use std::path::Path;

use crate::ctx::Options;
use crate::steps::STEP_NAMES;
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

fn every_opt_in() -> Options {
    Options {
        apply: false,
        downloads: true,
        shader_cache: true,
        remove_previous_windows: true,
        compact_wsl: true,
        deep_clean: true,
        ..Options::default()
    }
}

#[test]
fn dry_run_changes_nothing_with_every_step_and_opt_in() {
    for admin in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let sys = rich_machine(t.path(), admin);
        let ui = TestUi::answering(true);
        let run = run_with(&sys, &every_opt_in(), &ui, &STEP_NAMES);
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
    }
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
