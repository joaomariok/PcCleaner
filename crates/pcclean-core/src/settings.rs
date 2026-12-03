//! The app's remembered choices: `%LOCALAPPDATA%\PcClean\settings.json`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::app_dir;
use crate::session::{REPORT_STEP, Request};
use crate::steps::STEP_NAMES;
use crate::util::{MAX_DAYS, write_json_atomic};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// The last ticked steps and options.
    pub selection: Request,
}

pub fn settings_path(local_app_data: &Path) -> PathBuf {
    app_dir(local_app_data).join("settings.json")
}

/// Reads the settings. A missing or unreadable file gives the defaults (the Standard preset);
/// unknown steps and out-of-range ages are dropped back to their defaults.
pub fn load(path: &Path) -> Settings {
    let Ok(text) = fs::read_to_string(path) else {
        return Settings::default();
    };
    let Ok(mut s) = serde_json::from_str::<Settings>(&text) else {
        return Settings::default();
    };
    let defaults = Request::default();
    let sel = &mut s.selection;
    sel.steps.retain(|t| {
        !t.eq_ignore_ascii_case(REPORT_STEP) && STEP_NAMES.iter().any(|s| s.eq_ignore_ascii_case(t))
    });
    if !(1..=MAX_DAYS).contains(&sel.older_than_days) {
        sel.older_than_days = defaults.older_than_days;
    }
    if sel.recycle_older_than_days > MAX_DAYS {
        sel.recycle_older_than_days = defaults.recycle_older_than_days;
    }
    s
}

/// Writes the settings through a temporary file, so a crash never leaves half a file.
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    write_json_atomic(path, settings)
}
