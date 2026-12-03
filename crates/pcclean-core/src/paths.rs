//! Where PcClean keeps its own files. Every one of them is under [`app_dir`], and the refusal list
//! ([`crate::rules::refusal`]) keeps every folder rule out of that same folder.

use std::path::{Path, PathBuf};

/// Name of PcClean's folder in `%LOCALAPPDATA%`.
pub const APP_DIR_NAME: &str = "PcClean";

/// `%LOCALAPPDATA%\PcClean`: settings, rules, logs and the window's WebView2 data.
pub fn app_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join(APP_DIR_NAME)
}
