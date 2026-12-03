//! One or more tests per safety guard of the script, run against the fake machine.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::ctx::Options;
use crate::recycle_bin::make_info_bytes;
use crate::report::{Mode, Status};
use crate::steps::capcut::{CapCutPlan, plan};
use crate::sys::{CmdOutput, Hive, RegValues};
use crate::testing::{FakeSys, TestUi, apply, dry, junction, run_with, write_file};

const GB: u64 = 1 << 30;

fn running(app: &str) -> Option<Status> {
    Some(Status::Running { app: app.into() })
}

fn opts_apply() -> Options {
    Options {
        apply: true,
        ..Options::default()
    }
}

// ---- Temp ------------------------------------------------------------------------------------------

#[test]
fn temp_cleans_only_files_older_than_two_days() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let temp = sys.env_dir("TEMP");
    write_file(&temp.join("old.tmp"), 100, 5);
    write_file(&temp.join("new.tmp"), 50, 0);
    let run = apply(&sys, &["Temp"]);
    let row = run.row("User temp (>2 days)");
    assert_eq!((row.found_bytes, row.freed_bytes), (Some(100), Some(100)));
    assert!(!temp.join("old.tmp").exists() && temp.join("new.tmp").exists());
    let win = run.row("Windows temp (>2 days)");
    assert_eq!((win.found_bytes, win.note.as_str()), (None, "needs admin"));
}

// ---- Windows Update ---------------------------------------------------------------------------------

fn wu_fixture(t: &Path) -> FakeSys {
    let mut sys = FakeSys::new(t);
    sys.admin = true;
    write_file(
        &sys.env_dir("windir")
            .join(r"SoftwareDistribution\Download\pkg.cab"),
        1000,
        0,
    );
    sys
}

#[test]
fn windows_update_skipped_when_reboot_pending() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = wu_fixture(t.path());
    sys.reg_keys.insert((
        Hive::LocalMachine,
        r"software\microsoft\windows\currentversion\component based servicing\rebootpending".into(),
    ));
    let run = apply(&sys, &["WindowsUpdate"]);
    assert_eq!(run.row("Windows Update cache").note, "skipped: reboot pending");
    assert!(sys.change_log().is_empty());
}

#[test]
fn windows_update_skipped_while_servicing_is_busy() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = wu_fixture(t.path());
    sys.processes = vec!["TiWorker".into()];
    let run = apply(&sys, &["WindowsUpdate"]);
    let row = run.row("Windows Update cache");
    assert_eq!(
        (row.note.as_str(), row.freed_bytes),
        ("skipped: Windows Update is installing", Some(0))
    );
    assert!(sys.change_log().is_empty());
}

#[test]
fn windows_update_stops_and_restarts_running_services() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = wu_fixture(t.path());
    sys.running_services = ["wuauserv".to_string(), "bits".to_string()].into();
    let run = apply(&sys, &["WindowsUpdate"]);
    assert_eq!(run.row("Windows Update cache").freed_bytes, Some(1000));
    let changes = sys.change_log();
    let pos = |s: &str| {
        changes
            .iter()
            .position(|c| c == s)
            .unwrap_or_else(|| panic!("{s} missing: {changes:?}"))
    };
    assert!(pos("stop wuauserv") < pos("stop bits"));
    assert!(pos("stop bits") < pos("start wuauserv"));
    assert!(changes.iter().any(|c| c.starts_with("delete ")));
}

#[test]
fn windows_update_untouched_when_a_service_will_not_stop() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = wu_fixture(t.path());
    sys.running_services = ["wuauserv".to_string()].into();
    sys.fail_stop_service = true;
    let run = apply(&sys, &["WindowsUpdate"]);
    assert!(
        run.row("Windows Update cache")
            .note
            .starts_with("skipped: could not stop service")
    );
    assert!(!sys.change_log().iter().any(|c| c.starts_with("delete ")));
    assert!(
        sys.env_dir("windir")
            .join(r"SoftwareDistribution\Download\pkg.cab")
            .exists()
    );
}

#[test]
fn admin_steps_need_admin() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let run = apply(&sys, &["WindowsUpdate", "DeliveryOptimization", "Dism"]);
    for c in [
        "Windows Update cache",
        "Delivery Optimization cache",
        "Component store (DISM)",
    ] {
        assert_eq!(run.row(c).note, "needs admin", "{c}");
    }
    assert!(sys.change_log().is_empty() && sys.query_log().is_empty());
}

#[test]
fn delivery_optimization_reports_a_missing_cmdlet() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.admin = true;
    sys.respond(|exe, _| {
        if exe == "powershell.exe" {
            CmdOutput::failed(3, "")
        } else {
            CmdOutput::failed(1, "?")
        }
    });
    let run = apply(&sys, &["DeliveryOptimization"]);
    assert_eq!(
        run.row("Delivery Optimization cache").note,
        "cmdlet not available"
    );
}

// ---- tool caches -----------------------------------------------------------------------------------

#[test]
fn tool_cache_is_not_cleaned_when_the_tool_cannot_name_its_folder() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.add_tool("npm.cmd");
    sys.respond(|_, _| CmdOutput::ok(&["npm warn something", "C:\\does\\not\\exist"]));
    let run = apply(&sys, &["Npm"]);
    let row = run.row("npm cache");
    assert_eq!(
        (row.note.as_str(), row.freed_bytes),
        ("cache folder not found, skipped", Some(0))
    );
    assert!(sys.change_log().is_empty(), "clean command must not run blind");
}

#[test]
fn tool_cache_measures_the_subfolder_and_runs_the_clean_command() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.add_tool("npm.cmd");
    let cache = t.path().join("npm-cache");
    write_file(&cache.join(r"_cacache\blob"), 300, 0);
    write_file(&cache.join(r"_logs\log.txt"), 70, 0);
    let cache_text = cache.to_string_lossy().into_owned();
    let blob = cache.join(r"_cacache\blob");
    sys.respond(move |_, args| {
        if args.first().map(String::as_str) == Some("cache") {
            let _ = fs::remove_file(&blob);
        }
        CmdOutput::ok(&[&cache_text])
    });
    let run = apply(&sys, &["Npm"]);
    let row = run.row("npm cache");
    assert_eq!((row.found_bytes, row.freed_bytes), (Some(300), Some(300)));
    assert_eq!(sys.change_log(), vec!["run npm.cmd cache clean --force"]);
}

#[test]
fn tool_cache_reports_tool_errors_and_missing_tools() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.add_tool("pip.exe");
    let dir = t.path().join("pipcache");
    fs::create_dir_all(&dir).unwrap();
    let text = dir.display().to_string();
    sys.respond(move |_, args| {
        if args[1] == "dir" {
            CmdOutput::ok(&[&text])
        } else {
            CmdOutput::failed(1, "boom")
        }
    });
    let run = apply(&sys, &["Pip", "Yarn"]);
    assert_eq!(run.row("pip cache").note, "tool reported an error, see log");
    assert_eq!(run.row("yarn cache").note, "tool not installed");
}

#[test]
fn cmd_shims_are_run_by_the_real_command_runner() {
    use crate::sys::Sys;
    let t = tempfile::tempdir().unwrap();
    let shim = t.path().join("fake-npm.cmd");
    fs::write(&shim, "@echo off\r\necho C:\\cache\\%1-%2\r\n").unwrap();
    let out = crate::sys_windows::WindowsSys.query(&shim, &["config".into(), "get".into()]);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(
        out.stdout.last().map(String::as_str),
        Some(r"C:\cache\config-get")
    );
}

// ---- conda -----------------------------------------------------------------------------------------

#[test]
fn conda_uses_its_dry_run_json_or_falls_back_to_the_pkgs_folder() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    let home = sys.env_dir("USERPROFILE");
    write_file(&home.join(r"miniforge3\Scripts\conda.exe"), 0, 0);
    write_file(&home.join(r"miniforge3\pkgs\a.tar.bz2"), 4000, 0);
    let extra = home.join(r"miniforge3\pkgs\loose.txt");
    write_file(&extra, 25, 0);
    let json = format!(
        "noise before\n{{\"tarballs\": {{\"total_size\": 1000}}, \"index_cache\": {{\"files\": [\"{}\"]}}, \"success\": true}}",
        extra.display().to_string().replace('\\', "\\\\")
    );
    sys.respond(move |_, _| CmdOutput::ok(&[&json]));
    let run = dry(&sys, &["Conda"]);
    let row = run.row("conda packages");
    assert_eq!(
        (row.found_bytes, row.note.as_str()),
        (
            Some(1025),
            "unused packages, archives, index cache; environments kept"
        )
    );

    sys.respond(|_, _| CmdOutput::ok(&["not json"]));
    let run = dry(&sys, &["Conda"]);
    let row = run.row("conda packages");
    assert_eq!(
        (row.found_bytes, row.note.as_str()),
        (Some(4025), "found = whole pkgs folder (conda dry run unreadable)")
    );
}

// ---- Cargo -----------------------------------------------------------------------------------------

fn cargo_fixture(t: &Path) -> FakeSys {
    let sys = FakeSys::new(t);
    let reg = sys.env_dir("USERPROFILE").join(r".cargo\registry");
    write_file(&reg.join(r"src\index-1\serde-1.0\lib.rs"), 500, 0);
    write_file(&reg.join(r"cache\index-1\serde-1.0.crate"), 200, 0);
    sys
}

#[test]
fn cargo_skips_while_cargo_or_rustc_runs() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = cargo_fixture(t.path());
    sys.processes = vec!["rustc".into()];
    let run = apply(&sys, &["Cargo"]);
    let row = run.row("Cargo registry src");
    assert_eq!(
        (row.note.as_str(), row.freed_bytes),
        ("skipped: cargo/rustc is running", Some(0))
    );
    assert_eq!(row.status, running("cargo/rustc"));
    assert!(sys.change_log().is_empty());
}

#[test]
fn cargo_cleans_src_and_deep_clean_adds_the_download_cache() {
    let t = tempfile::tempdir().unwrap();
    let sys = cargo_fixture(t.path());
    let reg = sys.env_dir("USERPROFILE").join(r".cargo\registry");
    let run = apply(&sys, &["Cargo"]);
    assert_eq!(run.row("Cargo registry src").freed_bytes, Some(500));
    assert!(reg.join("src").exists() && !reg.join(r"src\index-1").exists());
    assert!(reg.join(r"cache\index-1\serde-1.0.crate").exists());

    let deep = Options {
        deep_clean: true,
        ..Options::default()
    };
    let run = run_with(&sys, &deep, &TestUi::default(), &["Cargo"]);
    assert_eq!(run.row("Cargo registry src + cache").found_bytes, Some(200));
}

// ---- scoop -----------------------------------------------------------------------------------------

#[test]
fn scoop_counts_cache_and_versions_current_does_not_point_to() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.add_tool("scoop.cmd");
    let root = sys.env_dir("USERPROFILE").join("scoop");
    write_file(&root.join(r"cache\git.7z"), 100, 0);
    write_file(&root.join(r"apps\git\2.40\git.exe"), 1000, 0);
    write_file(&root.join(r"apps\git\2.41\git.exe"), 2000, 0);
    junction(&root.join(r"apps\git\current"), &root.join(r"apps\git\2.41"));
    // An app whose `current` is a plain folder is left alone entirely.
    write_file(&root.join(r"apps\odd\current\x"), 5, 0);
    write_file(&root.join(r"apps\odd\1.0\x"), 7, 0);
    let run = dry(&sys, &["Scoop"]);
    assert_eq!(run.row("scoop old versions + cache").found_bytes, Some(1100));
}

// ---- CapCut ----------------------------------------------------------------------------------------

fn capcut_root(t: &Path, versions: &[&str], xml: Option<&str>) -> std::path::PathBuf {
    let root = t.join("Apps");
    for v in versions {
        write_file(&root.join(v).join("CapCut.exe"), 100, 0);
    }
    fs::create_dir_all(&root).unwrap();
    if let Some(x) = xml {
        fs::write(root.join("ProductInfo.xml"), x).unwrap();
    }
    root
}

#[test]
fn capcut_plan_guards() {
    let t = tempfile::tempdir().unwrap();
    let skip = |s: &str| CapCutPlan::Skip(s.to_string());
    assert_eq!(plan(&t.path().join("none")), skip("not installed"));
    assert_eq!(
        plan(&capcut_root(&t.path().join("a"), &["5.0.1", "5.1.0"], None)),
        skip("skipped: ProductInfo.xml missing")
    );
    assert_eq!(
        plan(&capcut_root(
            &t.path().join("b"),
            &["5.0.1", "5.1.0"],
            Some("<a><b>")
        )),
        skip("skipped: ProductInfo.xml unreadable")
    );
    assert_eq!(
        plan(&capcut_root(
            &t.path().join("c"),
            &["5.1.0"],
            Some("<p v=\"5.1.0\"/>")
        )),
        skip("nothing to remove")
    );
    assert_eq!(
        plan(&capcut_root(
            &t.path().join("d"),
            &["5.0.1", "5.1.0"],
            Some("<p a=\"5.0.1\" b=\"5.1.0\"/>")
        )),
        skip("skipped: ProductInfo.xml names 2 installed versions (expected 1)")
    );
    assert_eq!(
        plan(&capcut_root(
            &t.path().join("e"),
            &["5.0.1", "5.1.0"],
            Some("<p v=\"5.0.1\"/>")
        )),
        skip("skipped: current version is not the newest folder")
    );
    let ok = plan(&capcut_root(
        &t.path().join("f"),
        &["5.0.1", "5.1.0", "4.9.9"],
        Some("<p v=\"5.1.0\" x=\"15.1.0.2\"/>"),
    ));
    let CapCutPlan::Remove { current, old } = ok else {
        panic!("expected a plan, got {ok:?}")
    };
    assert_eq!(current, "5.1.0");
    assert_eq!(old.len(), 2);
}

#[test]
fn capcut_reads_utf16_and_utf8_bom_product_info() {
    let t = tempfile::tempdir().unwrap();
    let xml = "<p v=\"5.1.0\"/>";
    let utf16: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let utf8_bom: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(xml.bytes()).collect();
    for (name, bytes) in [("u16", utf16), ("u8", utf8_bom)] {
        let root = capcut_root(&t.path().join(name), &["5.0.1", "5.1.0"], None);
        fs::write(root.join("ProductInfo.xml"), bytes).unwrap();
        let p = plan(&root);
        assert!(
            matches!(&p, CapCutPlan::Remove { current, .. } if current == "5.1.0"),
            "{name}: {p:?}"
        );
    }
}

#[test]
fn capcut_skips_while_running_and_removes_old_versions_otherwise() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    let apps = sys.env_dir("LOCALAPPDATA").join(r"CapCut\Apps");
    capcut_root(
        &sys.env_dir("LOCALAPPDATA").join("CapCut"),
        &["5.0.1", "5.1.0"],
        Some("<p v=\"5.1.0\"/>"),
    );
    sys.processes = vec!["CapCut".into()];
    let run = apply(&sys, &["CapCut"]);
    assert_eq!(run.row("CapCut old versions").note, "skipped: CapCut is running");
    assert_eq!(run.row("CapCut old versions").status, running("CapCut"));
    assert!(apps.join("5.0.1").exists());
    sys.processes.clear();
    let run = apply(&sys, &["CapCut"]);
    let row = run.row("CapCut old versions");
    assert_eq!(
        (row.freed_bytes, row.note.as_str()),
        (Some(100), "keeps 5.1.0; removes 1 old")
    );
    assert!(!apps.join("5.0.1").exists() && apps.join("5.1.0").exists());
}

// ---- Downloads -------------------------------------------------------------------------------------

#[test]
fn downloads_only_measures_unless_opted_in() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let dl = sys.downloads.clone().unwrap();
    write_file(&dl.join("old.zip"), 300, 200);
    write_file(&dl.join("older.iso"), 900, 400);
    write_file(&dl.join("new.zip"), 10, 1);
    let run = apply(&sys, &["Downloads"]);
    let row = run.row("Downloads (>90 days)");
    assert_eq!(
        (row.mode, row.found_bytes, row.no_total),
        (Mode::OptInOff, Some(1200), true)
    );
    assert!(sys.change_log().is_empty());
    let listed: Vec<u64> = run.report.downloads.iter().map(|f| f.bytes).collect();
    assert_eq!(listed, vec![900, 300], "largest first");
}

#[test]
fn downloads_go_to_the_recycle_bin_and_stay_out_of_the_total() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let dl = sys.downloads.clone().unwrap();
    write_file(&dl.join("old.zip"), 300, 200);
    let target = t.path().join("cloud");
    fs::create_dir_all(&target).unwrap();
    junction(&dl.join("OneDriveLink"), &target);
    let opts = Options {
        apply: true,
        opt_ins: ["Downloads"].into(),
        ..Options::default()
    };
    let run = run_with(&sys, &opts, &TestUi::default(), &["Downloads"]);
    let row = run.row("Downloads (>90 days)");
    assert_eq!(row.mode, Mode::OptIn);
    assert_eq!(row.freed_bytes, None, "recycling frees nothing yet");
    assert!(
        row.note
            .starts_with("moved 0.00 GB to Recycle Bin (recoverable); 1 cloud/link items skipped"),
        "{}",
        row.note
    );
    assert_eq!(run.report.totals().found_bytes, 0);
    assert!(sys.change_log().iter().all(|c| c.starts_with("recycle ")));
    assert!(t.path().join(r"recycled\old.zip").exists());
}

// ---- Recycle Bin -----------------------------------------------------------------------------------

fn bin_item(bin: &Path, id: &str, size: usize, deleted: SystemTime) {
    write_file(&bin.join(format!("$R{id}.txt")), size, 0);
    fs::write(
        bin.join(format!("$I{id}.txt")),
        make_info_bytes(2, deleted, r"C:\x.txt"),
    )
    .unwrap();
}

#[test]
fn recycle_bin_keeps_items_deleted_during_this_run() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let bin = sys.drives[0]
        .root
        .join("$Recycle.Bin")
        .join(sys.sid.clone().unwrap());
    let start = SystemTime::now() - Duration::from_secs(60);
    bin_item(&bin, "OLD", 100, start - Duration::from_secs(10 * 86_400));
    bin_item(&bin, "NEW", 50, start + Duration::from_secs(30));
    let opts = Options {
        apply: true,
        run_start: start,
        ..Options::default()
    };
    let run = run_with(&sys, &opts, &TestUi::default(), &["RecycleBin"]);
    let row = run.row("Recycle Bin (all drives)");
    assert_eq!((row.found_bytes, row.freed_bytes), (Some(100), Some(100)));
    assert!(!bin.join("$ROLD.txt").exists() && !bin.join("$IOLD.txt").exists());
    assert!(bin.join("$RNEW.txt").exists() && bin.join("$INEW.txt").exists());
}

#[test]
fn recycle_bin_handles_non_ascii_names() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let bin = sys.drives[0]
        .root
        .join("$Recycle.Bin")
        .join(sys.sid.clone().unwrap());
    let old = SystemTime::now() - Duration::from_secs(5 * 86_400);
    bin_item(&bin, "\u{f76d}Ação", 10, old);
    fs::write(bin.join("$\u{f76d}weird"), b"x").unwrap();
    let run = dry(&sys, &["RecycleBin"]);
    assert_eq!(run.row("Recycle Bin (all drives)").found_bytes, Some(10));
}

#[test]
fn recycle_bin_age_limit_and_fat_layout() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    // No per-user folder: FAT/exFAT keeps $I/$R files directly in $Recycle.Bin.
    let bin = sys.drives[0].root.join("$Recycle.Bin");
    let now = SystemTime::now();
    bin_item(&bin, "A", 100, now - Duration::from_secs(40 * 86_400));
    bin_item(&bin, "B", 50, now - Duration::from_secs(5 * 86_400));
    let opts = Options {
        recycle_older_than_days: 30,
        ..Options::default()
    };
    let run = run_with(&sys, &opts, &TestUi::default(), &["RecycleBin"]);
    let row = run.row("Recycle Bin (>30 days)");
    assert_eq!(
        (row.found_bytes, row.note.as_str()),
        (Some(100), "1 items; items moved there by this run are kept")
    );
}

// ---- WSL -------------------------------------------------------------------------------------------

fn wsl_fixture(t: &Path) -> FakeSys {
    let mut sys = FakeSys::new(t);
    sys.admin = true;
    let base = t.join(r"wsl\Ubuntu");
    write_file(&base.join("ext4.vhdx"), 4096, 0);
    let mut v = RegValues::new();
    v.insert("BasePath".into(), format!(r"\\?\{}", base.display()));
    v.insert("DistributionName".into(), "Ubuntu".into());
    let mut missing = RegValues::new();
    missing.insert("BasePath".into(), t.join("gone").display().to_string());
    sys.reg_tree.insert(
        (
            Hive::CurrentUser,
            r"software\microsoft\windows\currentversion\lxss".into(),
        ),
        vec![
            ("{guid-1}".into(), v),
            ("{guid-2}".into(), missing),
            ("{guid-3}".into(), RegValues::new()),
        ],
    );
    sys
}

#[test]
fn wsl_measures_disk_files_without_counting_them() {
    let t = tempfile::tempdir().unwrap();
    let sys = wsl_fixture(t.path());
    let run = dry(&sys, &["Wsl"]);
    let row = run.row("WSL disk compaction");
    assert_eq!(
        (row.mode, row.found_bytes, row.no_total),
        (Mode::OptInOff, Some(4096), true)
    );
    assert_eq!(
        row.note,
        "1 disks; found = file size, not reclaimable; --compact-wsl"
    );
}

#[test]
fn wsl_compaction_needs_confirmation_and_quiet_container_apps() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = wsl_fixture(t.path());
    let opts = Options {
        apply: true,
        opt_ins: ["Wsl"].into(),
        ..Options::default()
    };
    let run = run_with(&sys, &opts, &TestUi::answering(false), &["Wsl"]);
    assert_eq!(run.row("WSL disk compaction").note, "cancelled by user");
    assert_eq!(run.row("WSL disk compaction").status, None);
    assert!(sys.change_log().is_empty());

    sys.processes = vec!["Docker Desktop".into()];
    let run = run_with(&sys, &opts, &TestUi::answering(true), &["Wsl"]);
    assert_eq!(
        run.row("WSL disk compaction").note,
        "skipped: quit Rancher Desktop / Docker Desktop first"
    );
    assert_eq!(
        run.row("WSL disk compaction").status,
        running("Rancher Desktop / Docker Desktop")
    );
    assert!(sys.change_log().is_empty());
}

#[test]
fn wsl_failed_compaction_runs_a_detach_only_pass() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = wsl_fixture(t.path());
    sys.respond(|exe, lines| {
        if exe == "diskpart.exe" && lines.iter().any(|l| l == "compact vdisk") {
            CmdOutput::failed(1, "busy")
        } else {
            CmdOutput::ok(&[])
        }
    });
    let opts = Options {
        apply: true,
        opt_ins: ["Wsl"].into(),
        ..Options::default()
    };
    let run = run_with(&sys, &opts, &TestUi::answering(true), &["Wsl"]);
    let changes = sys.change_log();
    assert_eq!(changes[0], "run wsl.exe --shutdown");
    assert!(changes[1].contains("compact vdisk"));
    assert!(changes[2].contains("detach vdisk") && !changes[2].contains("compact"));
    let row = run.row("WSL disk compaction");
    assert_eq!(
        (row.skipped, row.note.as_str()),
        (Some(1), "1 disk(s) failed (detached), see log")
    );
}

// ---- DISM ------------------------------------------------------------------------------------------

fn dism_output(recommended: &str) -> CmdOutput {
    CmdOutput::ok(&[
        "Deployment Image Servicing and Management tool",
        "Date of Last Cleanup : 2026-11-01 10:22:33",
        "Number of Reclaimable Packages : 2",
        "Backups and Disabled Features : 1.20 GB",
        &format!("Component Store Cleanup Recommended : {recommended}"),
    ])
}

#[test]
fn dism_cleans_only_when_recommended() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.admin = true;
    sys.respond(|_, _| dism_output("No"));
    let run = apply(&sys, &["Dism"]);
    let row = run.row("Component store (DISM)");
    assert_eq!(
        row.note,
        "recommended: No; reclaimable packages: 2; backups: 1.20 GB"
    );
    assert!(sys.change_log().is_empty());

    sys.respond(|_, args| {
        if args.iter().any(|a| a == "/AnalyzeComponentStore") {
            dism_output("Yes")
        } else {
            CmdOutput::ok(&[])
        }
    });
    apply(&sys, &["Dism"]);
    assert_eq!(
        sys.change_log(),
        vec!["run dism.exe /Online /English /Cleanup-Image /StartComponentCleanup"]
    );
}

#[test]
fn dism_analysis_failure_is_reported() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.admin = true;
    sys.respond(|_, _| CmdOutput::failed(5, "Error: 740"));
    let run = apply(&sys, &["Dism"]);
    assert_eq!(run.row("Component store (DISM)").note, "analysis failed, see log");
}

// ---- previous Windows ------------------------------------------------------------------------------

#[test]
fn previous_windows_asks_first_and_cleans_through_cleanmgr() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.admin = true;
    write_file(&sys.env_dir("SystemDrive").join(r"Windows.old\big.bin"), 2048, 0);
    let key = r"software\microsoft\windows\currentversion\explorer\volumecaches\previous installations";
    sys.reg_keys.insert((Hive::LocalMachine, key.into()));
    sys.respond(|_, _| CmdOutput::ok(&[]));
    let opts = Options {
        apply: true,
        opt_ins: ["PreviousWindows"].into(),
        ..Options::default()
    };

    let run = run_with(&sys, &opts, &TestUi::answering(false), &["PreviousWindows"]);
    assert_eq!(run.row("Previous Windows install").note, "cancelled by user");
    assert!(sys.change_log().is_empty());

    run_with(&sys, &opts, &TestUi::answering(true), &["PreviousWindows"]);
    let changes = sys.change_log();
    assert!(
        changes[0].starts_with("regset ") && changes[0].ends_with(r"Previous Installations\StateFlags0042=2")
    );
    assert_eq!(changes[1], "run cleanmgr.exe /sagerun:42");
    assert_eq!(changes.iter().filter(|c| c.starts_with("regdel ")).count(), 2);
}

#[test]
fn previous_windows_none_present() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let run = dry(&sys, &["PreviousWindows"]);
    let row = run.row("Previous Windows install");
    assert_eq!((row.found_bytes, row.note.as_str()), (Some(0), "none present"));
}

// ---- report-only and engine ------------------------------------------------------------------------

#[test]
fn report_only_rows_appear_only_for_present_items_and_never_count() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    write_file(
        &sys.env_dir("USERPROFILE").join(r".ollama\models\blob"),
        3 * GB as usize / 1024,
        0,
    );
    sys.add_tool("docker.exe");
    sys.respond(|_, _| CmdOutput::ok(&["Images|1GB (10%)", "Build Cache|2.5GB (100%)"]));
    let run = dry(&sys, &["Report"]);
    let cats: Vec<&str> = run.report.rows.iter().map(|r| r.category.as_str()).collect();
    assert_eq!(cats, vec!["Ollama models", "Docker build cache"]);
    assert_eq!(run.row("Docker build cache").found_bytes, Some(2_500_000_000));
    assert!(run.report.rows.iter().all(|r| r.mode == Mode::Report));
    assert_eq!(run.report.totals().found_bytes, 0);
}

#[test]
fn docker_sizes_parse_like_the_script() {
    use crate::steps::report_only::parse_docker_size;
    assert_eq!(parse_docker_size("1.5GB (40%)"), Some(1_500_000_000));
    assert_eq!(parse_docker_size("  512kB"), Some(512_000));
    assert_eq!(parse_docker_size("12.3MB"), Some(12_300_000));
    assert_eq!(parse_docker_size("0B"), Some(0));
    assert_eq!(
        parse_docker_size("1gb"),
        None,
        "the script's pattern needs an upper-case unit"
    );
    assert_eq!(parse_docker_size("n/a"), None);
}

#[test]
fn cancel_stops_before_the_next_step() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let ui = TestUi::default();
    ui.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    let run = run_with(&sys, &opts_apply(), &ui, &["Temp", "VSCode"]);
    assert!(run.report.cancelled);
    assert!(run.report.rows.is_empty());
}

// ---- VS Code and IntelliSense ------------------------------------------------------------------------

#[test]
fn vscode_cleans_old_builds_and_crash_reports_but_leaves_web_caches_to_its_rule() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let code = sys.env_dir("APPDATA").join("Code");
    write_file(&code.join(r"Cache\Cache_Data\a"), 10, 0);
    write_file(&code.join(r"CachedData\old\x"), 10, 0);
    std::thread::sleep(Duration::from_millis(50));
    write_file(&code.join(r"CachedData\new\x"), 10, 0);
    write_file(&code.join(r"Crashpad\reports\r.dmp"), 10, 0);
    write_file(&code.join(r"User\settings.json"), 10, 0);
    let run = apply(&sys, &["VSCode"]);
    let names: Vec<&str> = run.report.rows.iter().map(|r| r.category.as_str()).collect();
    assert_eq!(
        names,
        [
            "VS Code CachedExtensionVSIXs",
            "VS Code old CachedData",
            "VS Code crash reports"
        ]
    );
    let builds = run.row("VS Code old CachedData");
    assert_eq!((builds.found_bytes, builds.freed_bytes), (Some(10), Some(10)));
    assert_eq!(run.row("VS Code crash reports").freed_bytes, Some(10));
    assert!(!code.join(r"CachedData\old").exists());
    assert!(
        code.join(r"CachedData\new\x").exists(),
        "the newest build is kept"
    );
    assert!(
        code.join(r"Cache\Cache_Data\a").exists(),
        "the web caches are the opt-in AppCache rule's"
    );
    assert!(code.join(r"User\settings.json").exists());
}

#[test]
fn vscode_without_its_folder_reports_only_the_extension_cache() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let run = dry(&sys, &["VSCode"]);
    let names: Vec<&str> = run.report.rows.iter().map(|r| r.category.as_str()).collect();
    assert_eq!(names, ["VS Code CachedExtensionVSIXs"]);
}

#[test]
fn intellisense_browse_database_folders_go_whole_after_30_days_unused() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let tools = sys.env_dir("LOCALAPPDATA").join(r"Microsoft\vscode-cpptools");
    // Not opened for 40 days: the database and its journal go, with their folder.
    write_file(&tools.join(r"old\.BROWSE.VC.DB"), 10, 40);
    write_file(&tools.join(r"old\.BROWSE.VC.DB-wal"), 10, 40);
    // An old database whose journal was written yesterday is in use: nothing in it goes.
    write_file(&tools.join(r"used\.BROWSE.VC.DB"), 10, 40);
    write_file(&tools.join(r"used\.BROWSE.VC.DB-shm"), 10, 1);
    fs::create_dir_all(tools.join("new")).unwrap();
    // A folder without a browse database is not one, however old.
    write_file(&tools.join(r"other\notes.txt"), 10, 40);
    write_file(&tools.join(r"ipch\x\old.ipch"), 10, 40);
    write_file(&tools.join(r"ipch\x\keep.txt"), 10, 40);

    let scan = dry(&sys, &["Ipch"]);
    let dbs = scan.row("C++ IntelliSense browse databases (>30 days)");
    assert_eq!(dbs.found_bytes, Some(20));
    assert!(
        tools.join(r"old\.BROWSE.VC.DB").exists(),
        "a scan deletes nothing"
    );

    let run = apply(&sys, &["Ipch"]);
    assert_eq!(run.row("C++ IntelliSense ipch (>14 days)").freed_bytes, Some(10));
    let dbs = run.row("C++ IntelliSense browse databases (>30 days)");
    assert_eq!((dbs.found_bytes, dbs.freed_bytes), (Some(20), Some(20)));
    assert!(!tools.join("old").exists());
    assert!(tools.join(r"used\.BROWSE.VC.DB").exists());
    assert!(tools.join(r"used\.BROWSE.VC.DB-shm").exists());
    assert!(tools.join("new").is_dir(), "a folder cpptools just made stays");
    assert!(tools.join(r"other\notes.txt").exists());
    assert!(
        tools.join(r"ipch\x\keep.txt").exists(),
        "ipch is not a browse database folder"
    );
}

// ---- Poetry ------------------------------------------------------------------------------------------

#[test]
fn poetry_cache_names_skip_messages() {
    let lines: Vec<String> = ["PyPI", " bart-source ", "", "No caches found", "_default_cache"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        crate::steps::caches::poetry_cache_names(&lines),
        ["PyPI", "bart-source", "_default_cache"]
    );
}

#[test]
fn poetry_versions_read_in_both_formats() {
    let v = |line: &str| crate::steps::caches::poetry_version(&[line.to_string()]);
    assert_eq!(v("Poetry (version 2.1.3)"), Some((2, 1)));
    assert_eq!(v("Poetry version 1.1.15"), Some((1, 1)));
    assert_eq!(v("Poetry (version 2.0.0b1)"), Some((2, 0)));
    assert_eq!(v("command not found"), None);
}

#[test]
fn poetry_before_1_4_is_not_run() {
    for (version, runs) in [
        ("Poetry (version 1.3.2)", false),
        ("Poetry (version 1.4.0)", true),
    ] {
        let t = tempfile::tempdir().unwrap();
        let mut sys = FakeSys::new(t.path());
        sys.add_tool("poetry.exe");
        let dir = t.path().join("pypoetry");
        write_file(&dir.join(r"cache\repositories\PyPI\a"), 10, 0);
        let dir_text = dir.display().to_string();
        sys.respond(move |_, args| match args.join(" ").as_str() {
            "config cache-dir" => CmdOutput::ok(&[&dir_text]),
            "--version" => CmdOutput::ok(&[version]),
            "cache list" => CmdOutput::ok(&["PyPI"]),
            _ => CmdOutput::ok(&[]),
        });
        let run = apply(&sys, &["Poetry"]);
        let row = run.row("Poetry cache");
        if runs {
            assert_eq!(sys.change_log(), ["run poetry.exe cache clear --all PyPI -n"]);
        } else {
            assert_eq!(
                (row.note.as_str(), row.freed_bytes),
                ("Poetry 1.4 or later needed", Some(0))
            );
            assert!(sys.change_log().is_empty());
        }
    }
}

#[test]
fn poetry_clears_each_listed_cache_and_keeps_virtualenvs() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.add_tool("poetry.exe");
    let dir = t.path().join("pypoetry");
    write_file(&dir.join(r"cache\repositories\PyPI\_http\a"), 10, 0);
    write_file(&dir.join(r"virtualenvs\proj\pyvenv.cfg"), 10, 0);
    let dir_text = dir.display().to_string();
    // No answer to `--version`: a version that cannot be read does not stop the clean.
    sys.respond(move |_, args| match args.join(" ").as_str() {
        "config cache-dir" => CmdOutput::ok(&[&dir_text]),
        "cache list" => CmdOutput::ok(&["PyPI", "bart-source"]),
        _ => CmdOutput::ok(&[]),
    });
    let scan = dry(&sys, &["Poetry"]);
    assert_eq!(scan.row("Poetry cache").found_bytes, Some(10));
    assert!(sys.change_log().is_empty());
    let run = apply(&sys, &["Poetry"]);
    assert_eq!(
        run.row("Poetry cache").note,
        "package caches; artifacts and virtualenvs kept"
    );
    assert_eq!(
        sys.change_log(),
        [
            "run poetry.exe cache clear --all PyPI -n",
            "run poetry.exe cache clear --all bart-source -n"
        ]
    );
    assert!(dir.join(r"virtualenvs\proj\pyvenv.cfg").exists());
}

#[test]
fn poetry_missing_is_reported_not_run() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let run = apply(&sys, &["Poetry"]);
    assert_eq!(run.row("Poetry cache").note, "tool not installed");
    assert!(sys.change_log().is_empty());
}
