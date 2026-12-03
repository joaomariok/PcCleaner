//! Folder rules: loading and merging rules.json, the refusal list, wildcard folders, the rule steps
//! (skip while running, filters, ages) and the custom folders editor.

use std::fs;
use std::path::{Path, PathBuf};

use crate::ctx::Options;
use crate::report::Status;
use crate::rules::{
    CustomFolder, LoadedRules, Rule, check_pattern, expand_vars, load, merge, refusal, resolve, rules_path,
    save_custom, view,
};
use crate::sys::Sys;
use crate::testing::{FakeSys, TestUi, junction, run_with, write_file};

fn env_of(sys: &FakeSys) -> impl Fn(&str) -> Option<String> + '_ {
    move |k: &str| sys.env(k)
}

fn ids(l: &LoadedRules) -> Vec<&str> {
    l.rules.iter().map(|r| r.id.as_str()).collect()
}

fn rule(l: &LoadedRules, id: &str) -> Rule {
    l.rules.iter().find(|r| r.id == id).unwrap().clone()
}

// ---- loading ---------------------------------------------------------------------------------------

#[test]
fn built_in_rules_load_and_only_name_cache_folders() {
    let l = merge(None);
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    assert_eq!(
        ids(&l),
        vec![
            "chrome",
            "edge",
            "brave",
            "firefox",
            "chrome-canary",
            "chromium",
            "samsung-internet",
            "discord",
            "slack",
            "teams-classic",
            "teams",
            "vscode",
            "app-updaters",
            "thumbnails"
        ]
    );
    for r in &l.rules {
        assert!(
            ["BrowserCache", "AppCache", "Thumbnails"].contains(&r.step),
            "{}",
            r.id
        );
        if r.step == "BrowserCache" || r.step == "AppCache" {
            // Never cookies, logins or site storage: only the cache folders themselves. The one
            // exception names a single file, the installers apps leave in their updater folder.
            if r.id == "app-updaters" {
                assert_eq!(r.paths, vec![r"%LOCALAPPDATA%\*-updater"]);
                assert_eq!(r.filter, "installer.exe");
            }
            for p in r.paths.iter().filter(|_| r.id != "app-updaters") {
                let last = p.rsplit('\\').next().unwrap();
                assert!(
                    ["Cache", "Code Cache", "GPUCache", "cache2"].contains(&last),
                    "{}: {p}",
                    r.id
                );
            }
            assert!(!r.skip_if_running.is_empty(), "{} needs its app closed", r.id);
        }
    }
    assert_eq!(rule(&l, "thumbnails").filter, "thumbcache_*.db");
}

#[test]
fn user_rules_add_replace_and_switch_off_built_in_rules_by_id() {
    let text = r#"{"rules": [
        {"id": "edge", "enabled": false},
        {"id": "Chrome", "name": "Chrome (mine)", "paths": ["%LOCALAPPDATA%\\x"]},
        {"id": "builds", "name": "Builds", "paths": ["D:\\b"], "olderThanDays": 7,
         "filter": "*.obj", "skipIfRunning": ["MSBuild.EXE"]},
        {"id": "off", "name": "Off", "paths": ["D:\\o"], "enabled": false}
    ]}"#;
    let l = merge(Some(text));
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    assert!(!ids(&l).contains(&"edge") && !ids(&l).contains(&"off"));
    let chrome = rule(&l, "Chrome");
    assert_eq!(
        (chrome.name.as_str(), chrome.step),
        ("Chrome (mine)", "BrowserCache")
    );
    assert_eq!(chrome.paths, vec![r"%LOCALAPPDATA%\x"]);
    let b = rule(&l, "builds");
    assert_eq!(b.step, "CustomFolders");
    assert_eq!((b.older_than_days, b.filter.as_str()), (7, "*.obj"));
    assert_eq!(b.skip_if_running, vec!["MSBuild"]);
    assert_eq!(
        ids(&l).last(),
        Some(&"builds"),
        "custom rules come after the built-in ones"
    );
}

#[test]
fn bad_rules_are_dropped_one_by_one_with_a_reason() {
    let text = r#"{"rules": [
        {"id": "a", "name": "A", "paths": ["D:\\a"]},
        {"id": "A", "name": "A2", "paths": ["D:\\b"]},
        {"id": "bad id!", "name": "x", "paths": ["D:\\c"]},
        {"id": "noname", "paths": ["D:\\d"]},
        {"id": "nopaths", "name": "N", "paths": []},
        {"id": "step", "name": "S", "paths": ["D:\\e"], "step": "BrowserCache"},
        {"id": "typo", "name": "T", "paths": ["D:\\f"], "olderThanDay": 3},
        {"id": "dots", "name": "D", "paths": ["D:\\x\\..\\y"]},
        {"id": "age", "name": "G", "paths": ["D:\\g"], "olderThanDays": 4000},
        {"id": "neg", "name": "G", "paths": ["D:\\g"], "olderThanDays": -1},
        {"id": "chrome", "name": "", "paths": []},
        42
    ]}"#;
    let l = merge(Some(text));
    assert_eq!(l.errors.len(), 11, "{:#?}", l.errors);
    assert!(l.errors.iter().any(|e| e.contains("used twice")));
    assert!(l.errors.iter().any(|e| e.contains("\"step\" can only")));
    assert!(l.errors.iter().any(|e| e.contains("olderThanDay")));
    assert!(l.errors.iter().any(|e| e.contains("built-in rule is used")));
    assert_eq!(rule(&l, "a").paths, vec![r"D:\a"], "the first 'a' wins");
    assert_eq!(rule(&l, "chrome"), rule(&merge(None), "chrome"), "built-in kept");
    assert_eq!(l.rules.len(), merge(None).rules.len() + 1);
}

#[test]
fn an_unreadable_rules_file_falls_back_to_the_built_in_rules() {
    let l = merge(Some("{ not json"));
    assert_eq!(l.rules, merge(None).rules);
    assert_eq!(l.errors.len(), 1);
    assert!(l.errors[0].contains("not valid"));
    let t = tempfile::tempdir().unwrap();
    let missing = load(&t.path().join("rules.json"));
    assert!(missing.errors.is_empty(), "a missing file is fine");
    // A BOM (Notepad) is accepted.
    let bom = merge(Some("\u{feff}{\"rules\": []}"));
    assert!(bom.errors.is_empty());
}

#[test]
fn the_digest_follows_the_rules() {
    let a = merge(None);
    assert_eq!(a.digest(), merge(None).digest());
    let b = merge(Some(r#"{"rules": [{"id": "edge", "enabled": false}]}"#));
    assert_ne!(a.digest(), b.digest());
    assert_eq!(a.digest().len(), 16);
}

// ---- paths -----------------------------------------------------------------------------------------

#[test]
fn variables_expand_from_the_environment() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let env = env_of(&sys);
    let local = sys.env("LOCALAPPDATA").unwrap();
    assert_eq!(
        expand_vars(r"%LOCALAPPDATA%\x\%TEMP%", &env).unwrap(),
        format!(r"{local}\x\{}", sys.env("TEMP").unwrap())
    );
    assert!(expand_vars(r"%NOPE%\x", &env).unwrap_err().contains("%NOPE%"));
    assert!(expand_vars(r"%%\x", &env).is_err());
    assert!(check_pattern(r"%LOCALAPPDATA\x").is_err(), "unbalanced");
    assert!(check_pattern(r"\\server\share").is_err(), "network");
    assert!(check_pattern(r"D:\**\cache").is_err());
    assert!(resolve("relative\\x", &env).is_err());
    assert!(resolve(r"D:x", &env).is_err());
}

#[test]
fn the_refusal_list_cannot_be_reached_by_any_rule() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    sys.env
        .insert("ProgramFiles".into(), t.path().join("PF").display().to_string());
    sys.env.insert(
        "ProgramFiles(x86)".into(),
        t.path().join("PF86").display().to_string(),
    );
    let env = env_of(&sys);
    let d = |k: &str| sys.env_dir(k);
    let refused = [
        PathBuf::from(r"C:\"),
        PathBuf::from("D:"),
        d("USERPROFILE"),
        t.path().to_path_buf(), // parent of the profile: the Users folder
        d("USERPROFILE").join("AppData"),
        d("APPDATA"),
        d("LOCALAPPDATA"),
        d("ProgramData"),
        d("SystemDrive").join("Users"),
        d("windir"),
        d("windir").join(r"Temp\x"),
        t.path().join(r"PF\App\cache"),
        t.path().join("PF86"),
        d("LOCALAPPDATA").join(r"PcClean\logs"),
        d("LOCALAPPDATA").join("PCCLEAN"),
    ];
    for p in &refused {
        assert!(refusal(p, &env).is_some(), "not refused: {}", p.display());
    }
    let allowed = [
        d("LOCALAPPDATA").join(r"Google\Chrome\User Data\Default\Cache"),
        d("APPDATA").join(r"discord\Cache"),
        d("ProgramData").join(r"App\cache"),
        d("USERPROFILE").join(r"source\build"),
        t.path().join(r"custom\x"),
    ];
    for p in &allowed {
        assert_eq!(refusal(p, &env), None, "{}", p.display());
    }
}

#[test]
fn every_app_file_is_in_the_folder_the_refusal_list_protects() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let env = env_of(&sys);
    let local = sys.env_dir("LOCALAPPDATA");
    let dir = crate::paths::app_dir(&local);
    for p in [
        rules_path(&local),
        crate::settings::settings_path(&local),
        crate::log::log_dir(&local),
    ] {
        assert!(
            p.starts_with(&dir),
            "{} is outside {}",
            p.display(),
            dir.display()
        );
    }
    assert!(refusal(&dir, &env).is_some());
}

/// The 8.3 short form of an existing path (the path itself when the volume has no short names).
fn short_name(p: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: a NUL-terminated input and an output buffer of the size passed.
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    assert!(n > 0 && (n as usize) < buf.len(), "GetShortPathNameW failed");
    PathBuf::from(std::ffi::OsString::from_wide(&buf[..n as usize]))
}

#[test]
fn aliases_windows_resolves_to_a_protected_folder_are_refused_too() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    let pf = t.path().join("Program Files Long Name");
    fs::create_dir_all(pf.join("App")).unwrap();
    sys.env.insert("ProgramFiles".into(), pf.display().to_string());
    fs::create_dir_all(sys.env_dir("windir").join("Temp")).unwrap();
    let env = env_of(&sys);
    let windir = sys.env("windir").unwrap();
    // Win32 drops trailing dots and spaces, so these are the Windows folder.
    for alias in [
        format!(r"{windir}.\Temp"),
        format!(r"{windir} \Temp"),
        format!(r"{windir}.."),
    ] {
        assert!(refusal(Path::new(&alias), &env).is_some(), "not refused: {alias}");
        assert!(resolve(&alias, &env).is_err() || !resolve(&alias, &env).unwrap().refused.is_empty());
    }
    let short = short_name(&pf.join("App"));
    if short != pf.join("App") {
        assert!(
            refusal(&short, &env).is_some(),
            "8.3 alias not refused: {}",
            short.display()
        );
    } else {
        eprintln!("8.3 names are off on this volume; alias check skipped");
    }
    // And the profile given by its short path (the temp folder above it has a short name) is still
    // the profile.
    fs::create_dir_all(sys.env_dir("USERPROFILE")).unwrap();
    let profile_short = short_name(&sys.env_dir("USERPROFILE"));
    assert!(
        refusal(&profile_short, &env).is_some(),
        "{}",
        profile_short.display()
    );
}

#[test]
fn a_path_through_a_link_is_refused_at_any_level() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let env = env_of(&sys);
    let target = t.path().join("target");
    write_file(&target.join(r"sub\keep.txt"), 10, 0);
    junction(&t.path().join(r"data\link"), &target);
    let root_link = t.path().join(r"data\link");
    let mid_link = t.path().join(r"data\link\sub");
    for p in [&root_link, &mid_link] {
        let why = refusal(p, &env).expect("refused");
        assert!(why.contains("link"), "{why}");
    }
    assert_eq!(refusal(&target.join("sub"), &env), None);
}

#[test]
fn wildcards_match_profile_folders_but_never_enter_links() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let env = env_of(&sys);
    let ud = sys.env_dir("LOCALAPPDATA").join(r"Google\Chrome\User Data");
    for p in ["Default", "Profile 1", "Crashpad"] {
        fs::create_dir_all(ud.join(p)).unwrap();
    }
    fs::create_dir_all(ud.join(r"Default\Cache")).unwrap();
    fs::create_dir_all(ud.join(r"Profile 1\Cache")).unwrap();
    let elsewhere = t.path().join("elsewhere");
    fs::create_dir_all(elsewhere.join("Cache")).unwrap();
    junction(&ud.join("Linked"), &elsewhere);

    let r = resolve(r"%LOCALAPPDATA%\Google\Chrome\User Data\*\Cache", &env).unwrap();
    assert_eq!(
        r.folders,
        vec![ud.join(r"Default\Cache"), ud.join(r"Profile 1\Cache")]
    );
    // A profile without a Cache folder is missing, not an error; the link was never entered.
    assert!(r.refused.is_empty(), "{r:?}");
    assert_eq!(r.missing, vec![ud.join(r"Crashpad\Cache")]);
    let lit = resolve(r"%LOCALAPPDATA%\Nope\Cache", &env).unwrap();
    assert_eq!(lit.missing.len(), 1);
    assert!(lit.folders.is_empty());
    // A wildcard can not climb into a protected folder either.
    let up = resolve(r"%USERPROFILE%\*", &env).unwrap();
    assert!(up.refused.iter().any(|(p, _)| p.ends_with("AppData")), "{up:?}");
}

// ---- rule steps ----------------------------------------------------------------------------------------

fn custom_rule(id: &str, paths: &[&Path], days: u32, filter: &str, running: &[&str]) -> Rule {
    Rule {
        id: id.into(),
        name: format!("rule {id}"),
        step: "CustomFolders",
        paths: paths.iter().map(|p| p.display().to_string()).collect(),
        older_than_days: days,
        filter: filter.into(),
        skip_if_running: running.iter().map(|s| s.to_string()).collect(),
    }
}

fn opts(apply: bool, on: bool, rules: Vec<Rule>) -> Options {
    Options {
        apply,
        opt_ins: if on {
            ["BrowserCache", "AppCache", "Thumbnails", "CustomFolders"].into()
        } else {
            Default::default()
        },
        rules,
        ..Options::default()
    }
}

#[test]
fn a_rule_is_skipped_while_its_app_runs() {
    let t = tempfile::tempdir().unwrap();
    let mut sys = FakeSys::new(t.path());
    let cache = t.path().join(r"app\Cache");
    write_file(&cache.join("a"), 10, 0);
    sys.processes = vec!["Chrome".into()];
    let rules = vec![custom_rule("app", &[&cache], 0, "*", &["chrome"])];

    let scan = run_with(
        &sys,
        &opts(false, true, rules.clone()),
        &TestUi::default(),
        &["CustomFolders"],
    );
    assert_eq!(
        scan.row("rule app").note,
        "chrome is running: close it before cleaning"
    );
    let chrome = Some(Status::Running { app: "chrome".into() });
    assert_eq!(scan.row("rule app").status, chrome);
    assert_eq!(
        serde_json::to_value(scan.row("rule app")).unwrap()["status"],
        serde_json::json!({ "kind": "running", "app": "chrome" })
    );
    assert_eq!(scan.row("rule app").found_bytes, Some(10));

    let run = run_with(
        &sys,
        &opts(true, true, rules.clone()),
        &TestUi::default(),
        &["CustomFolders"],
    );
    let row = run.row("rule app");
    assert_eq!(row.note, "skipped: chrome is running");
    assert_eq!(row.status, chrome);
    assert_eq!(row.freed_bytes, Some(0));
    assert!(cache.join("a").exists() && sys.change_log().is_empty());

    sys.processes.clear();
    let run = run_with(
        &sys,
        &opts(true, true, rules),
        &TestUi::default(),
        &["CustomFolders"],
    );
    assert_eq!(run.row("rule app").freed_bytes, Some(10));
    assert_eq!(run.row("rule app").status, None);
    assert!(
        !cache.join("a").exists() && cache.is_dir(),
        "files go, the folder stays"
    );
}

#[test]
fn the_new_built_in_rules_clean_their_caches_and_only_updater_installers() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let local = sys.env_dir("LOCALAPPDATA");
    let code = sys.env_dir("APPDATA").join("Code");
    let teams = local.join(r"Packages\MSTeams_8wekyb3d8bbwe\LocalCache\Microsoft\MSTeams\EBWebView");
    let cleaned = [
        local.join(r"Google\Chrome SxS\User Data\Default\Cache\f"),
        local.join(r"Chromium\User Data\Default\Code Cache\f"),
        local.join(r"Samsung\Internet\User Data\Default\GPUCache\f"),
        local.join(r"Samsung\Internet Beta\User Data\Default\Cache\f"),
        teams.join(r"WV2Profile_tfw\Cache\f"),
        local.join(r"obsidian-updater\installer.exe"),
        code.join(r"Cache\Cache_Data\f"),
        code.join(r"Code Cache\js\f"),
        code.join(r"GPUCache\f"),
    ];
    let kept = [
        local.join(r"Samsung\Internet\User Data\Default\Cookies"),
        teams.join(r"WV2Profile_tfw\IndexedDB\f"),
        local.join(r"obsidian-updater\settings.json"),
        local.join(r"Obsidian\installer.exe"),
        code.join(r"User\settings.json"),
        code.join(r"CachedData\build\f"),
    ];
    for f in cleaned.iter().chain(&kept) {
        write_file(f, 10, 0);
    }
    let run = run_with(
        &sys,
        &opts(true, true, merge(None).rules),
        &TestUi::default(),
        &["BrowserCache", "AppCache"],
    );
    for name in [
        "Chrome Canary cache",
        "Chromium cache",
        "Samsung Internet cache",
        "Teams cache",
        "VS Code cache",
        "App update installers",
    ] {
        assert!(run.row(name).freed_bytes.unwrap_or(0) > 0, "{name} freed nothing");
    }
    assert_eq!(run.row("Samsung Internet cache").freed_bytes, Some(20));
    assert_eq!(run.row("VS Code cache").freed_bytes, Some(30));
    for f in &cleaned {
        assert!(!f.exists(), "not cleaned: {}", f.display());
    }
    for f in &kept {
        assert!(f.exists(), "touched: {}", f.display());
    }
}

#[test]
fn an_unticked_rule_step_only_measures() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let dir = t.path().join("c");
    write_file(&dir.join("a"), 10, 0);
    let run = run_with(
        &sys,
        &opts(true, false, vec![custom_rule("c", &[&dir], 0, "*", &[])]),
        &TestUi::default(),
        &["CustomFolders"],
    );
    let row = run.row("rule c");
    assert_eq!(row.mode.as_str(), "opt-in (off)");
    assert_eq!((row.found_bytes, row.freed_bytes), (Some(10), None));
    assert!(sys.change_log().is_empty());
}

#[test]
fn age_and_filter_limit_what_a_rule_deletes() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let dir = t.path().join("b");
    write_file(&dir.join(r"x\old.obj"), 10, 40);
    write_file(&dir.join(r"x\new.obj"), 10, 1);
    write_file(&dir.join(r"x\old.txt"), 10, 40);
    let run = run_with(
        &sys,
        &opts(true, true, vec![custom_rule("b", &[&dir], 30, "*.obj", &[])]),
        &TestUi::default(),
        &["CustomFolders"],
    );
    let row = run.row("rule b");
    assert_eq!((row.found_bytes, row.freed_bytes), (Some(10), Some(10)));
    assert_eq!(row.note, "files older than 30 days");
    assert!(!dir.join(r"x\old.obj").exists());
    assert!(dir.join(r"x\new.obj").exists() && dir.join(r"x\old.txt").exists());
}

#[test]
fn only_a_rule_for_every_file_removes_empty_subfolders() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let filtered = t.path().join("thumbs");
    write_file(&filtered.join("thumbcache_1.db"), 10, 0);
    fs::create_dir_all(filtered.join("empty")).unwrap();
    let all = t.path().join("all");
    write_file(&all.join(r"sub\a.tmp"), 10, 0);
    let rules = vec![
        custom_rule("f", &[&filtered], 0, "thumbcache_*.db", &[]),
        custom_rule("a", &[&all], 0, "*", &[]),
    ];
    run_with(
        &sys,
        &opts(true, true, rules),
        &TestUi::default(),
        &["CustomFolders"],
    );
    assert!(!filtered.join("thumbcache_1.db").exists());
    assert!(
        filtered.join("empty").is_dir(),
        "a filtered rule leaves folders alone"
    );
    assert!(
        !all.join("sub").exists() && all.is_dir(),
        "emptied subfolders go, the root stays"
    );
}

#[test]
fn refused_missing_and_absent_folders_are_reported_not_cleaned() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let profile = sys.env_dir("USERPROFILE");
    write_file(&profile.join("precious.doc"), 10, 0);
    let target = t.path().join("target");
    write_file(&target.join("keep.txt"), 10, 0);
    junction(&t.path().join("viaLink"), &target);
    let mut builtin_absent = custom_rule("absent", &[&t.path().join("nothing")], 0, "*", &[]);
    builtin_absent.step = "AppCache";
    let rules = vec![
        custom_rule("profile", &[&profile], 0, "*", &[]),
        custom_rule("link", &[&t.path().join("viaLink")], 0, "*", &[]),
        custom_rule("missing", &[&t.path().join("nothing")], 0, "*", &[]),
        builtin_absent,
    ];
    let run = run_with(
        &sys,
        &opts(true, true, rules),
        &TestUi::default(),
        &["AppCache", "CustomFolders"],
    );
    assert!(run.row("rule profile").note.starts_with("refused"));
    assert!(run.row("rule link").note.contains("link"));
    assert_eq!(run.row("rule missing").note, "folder not found");
    assert!(
        !run.report.rows.iter().any(|r| r.category == "rule absent"),
        "a built-in rule for an app that is not installed adds no row"
    );
    assert!(sys.change_log().is_empty());
    assert!(profile.join("precious.doc").exists() && target.join("keep.txt").exists());
    assert!(run.log.iter().any(|l| l.starts_with("REFUSED [rule profile]")));
}

// ---- the custom folders editor -------------------------------------------------------------------------

fn folder(id: &str, name: &str, paths: &[&str], days: u32) -> CustomFolder {
    CustomFolder {
        id: id.into(),
        name: name.into(),
        paths: paths.iter().map(|s| s.to_string()).collect(),
        older_than_days: days,
        enabled: true,
    }
}

#[test]
fn the_editor_saves_custom_folders_and_keeps_everything_else() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let env = env_of(&sys);
    let file = rules_path(&sys.env_dir("LOCALAPPDATA"));
    let v = view(&file);
    assert!(v.editable && v.custom.is_empty() && v.errors.is_empty());

    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let existing = serde_json::json!({"rules": [
        {"id": "edge", "enabled": false},
        {"id": "x", "weird": 1},
        {"id": "builds", "name": "Builds", "paths": ["D:\\b"], "filter": "*.obj",
         "skipIfRunning": ["MSBuild"]}
    ]});
    fs::write(&file, existing.to_string()).unwrap();
    let v = view(&file);
    assert_eq!(v.custom, vec![folder("builds", "Builds", &[r"D:\b"], 0)]);
    assert_eq!(v.errors.len(), 1, "the 'weird' entry: {:?}", v.errors);

    let dir = t.path().join("mine");
    let quoted = format!("\"{}\"", dir.display());
    let saved = [
        folder("builds", "Builds renamed", &[r"D:\b", ""], 14),
        folder("", "My Temp!", &[&quoted], 0),
        folder("", "My Temp!", &[r"%TEMP%\y"], 0),
    ];
    save_custom(&file, &saved, &env).unwrap();
    assert!(!file.with_extension("json.tmp").exists());

    let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let rules = json["rules"].as_array().unwrap();
    assert_eq!(rules[0], serde_json::json!({"id": "edge", "enabled": false}));
    assert_eq!(rules[1], serde_json::json!({"id": "x", "weird": 1}));
    assert_eq!(rules[2]["id"], "builds");
    assert_eq!(rules[2]["name"], "Builds renamed");
    assert_eq!(rules[2]["olderThanDays"], 14);
    assert_eq!(
        rules[2]["filter"], "*.obj",
        "fields the editor does not show are kept"
    );
    assert_eq!(rules[2]["skipIfRunning"], serde_json::json!(["MSBuild"]));
    assert_eq!(rules[3]["id"], "custom-my-temp");
    assert_eq!(rules[3]["paths"], serde_json::json!([dir.display().to_string()]));
    assert_eq!(rules[4]["id"], "custom-my-temp-2");

    let l = load(&file);
    assert_eq!(l.errors.len(), 1, "{:?}", l.errors);
    assert_eq!(rule(&l, "custom-my-temp").step, "CustomFolders");
    assert!(!ids(&l).contains(&"edge"));

    // Removing a folder in the editor removes its rule; the rest stays.
    save_custom(&file, &[], &env).unwrap();
    let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(json["rules"].as_array().unwrap().len(), 2);
}

#[test]
fn the_editor_refuses_bad_folders_and_never_overwrites_a_broken_file() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let env = env_of(&sys);
    let file = rules_path(&sys.env_dir("LOCALAPPDATA"));
    let profile = sys.env("USERPROFILE").unwrap();
    for bad in [
        folder("", "Home", &[&profile], 0),
        folder("", "", &[r"D:\x"], 0),
        folder("", "None", &["  "], 0),
        folder("", "Rel", &["build"], 0),
        folder("", "Var", &[r"%NOPE%\x"], 0),
        folder("", "Old", &[r"D:\x"], 4000),
        folder("", "Win", &[r"%windir%\Temp"], 0),
    ] {
        let errs = save_custom(&file, std::slice::from_ref(&bad), &env).unwrap_err();
        assert!(!errs.is_empty(), "{bad:?}");
        assert!(!file.exists(), "nothing saved for {bad:?}");
    }
    let errs = save_custom(&file, &[folder("", "Home", &[&profile], 0)], &env).unwrap_err();
    assert!(errs[0].contains("refused"), "{errs:?}");

    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{ broken").unwrap();
    let v = view(&file);
    assert!(!v.editable && !v.errors.is_empty());
    let errs = save_custom(&file, &[folder("", "Ok", &[r"D:\ok"], 0)], &env).unwrap_err();
    assert!(errs[0].contains("not valid"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{ broken", "left as it was");
}
