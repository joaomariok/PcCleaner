//! settings.json: defaults, round trip, and repair of hand-edited or stale files.

use std::fs;

use crate::session::Request;
use crate::settings::{Settings, load, save, settings_path};

#[test]
fn missing_or_broken_file_gives_the_standard_preset() {
    let t = tempfile::tempdir().unwrap();
    let path = settings_path(t.path());
    assert!(path.ends_with(r"PcClean\settings.json"));
    assert_eq!(load(&path), Settings::default());
    assert_eq!(load(&path).selection, Request::default());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "{ not json").unwrap();
    assert_eq!(load(&path), Settings::default());
}

#[test]
fn save_then_load_round_trips_and_leaves_no_temp_file() {
    let t = tempfile::tempdir().unwrap();
    let path = settings_path(t.path());
    let s = Settings {
        selection: Request {
            steps: vec!["Temp".into(), "Downloads".into()],
            deep_clean: true,
            older_than_days: 30,
            recycle_older_than_days: 7,
        },
    };
    save(&path, &s).unwrap();
    assert_eq!(load(&path), s);
    save(&path, &s).unwrap();
    let names: Vec<String> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["settings.json"]);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"selection\"") && text.contains("\"olderThanDays\": 30"));
}

#[test]
fn unknown_steps_and_out_of_range_ages_are_repaired() {
    let t = tempfile::tempdir().unwrap();
    let path = settings_path(t.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"{"selection": {"steps": ["Temp", "Nope", "Report", "npm"], "olderThanDays": 0,
            "recycleOlderThanDays": 9000, "deepClean": true}, "extra": 1}"#,
    )
    .unwrap();
    let s = load(&path);
    assert_eq!(s.selection.steps, vec!["Temp", "npm"]);
    assert_eq!(s.selection.ticked(), vec!["Temp", "Npm"]);
    assert_eq!(
        (s.selection.older_than_days, s.selection.recycle_older_than_days),
        (90, 0)
    );
    assert!(s.selection.deep_clean);
    assert!(s.selection.validate().is_ok());
}

#[test]
fn a_partial_file_keeps_the_defaults_it_does_not_mention() {
    let t = tempfile::tempdir().unwrap();
    let path = settings_path(t.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, r#"{"selection": {"deepClean": true}}"#).unwrap();
    let s = load(&path);
    assert!(s.selection.deep_clean);
    assert_eq!(s.selection.steps, Request::default().steps);
    assert_eq!(s.selection.older_than_days, 90);
}
