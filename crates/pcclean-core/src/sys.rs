//! The boundary between the engine and the machine.
//!
//! Everything a step learns about the machine (environment, processes, registry, services, drives)
//! and every change it makes (deleting, recycling, stopping services, running commands that change
//! state) goes through [`Sys`]. Steps never see a `Sys` directly: they get a [`crate::Ctx`], which only
//! forwards changes when the run is in apply mode. Tests use a fake that is rooted in a temp folder.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Output of an external command. `stdout` and `stderr` are kept apart so a tool's answer on stdout
/// is never pushed out of view by warnings on stderr.
#[derive(Clone, Debug, Default)]
pub struct CmdOutput {
    pub code: i32,
    pub stdout: Vec<String>,
    pub stderr: Vec<String>,
}

impl CmdOutput {
    pub fn ok(stdout: &[&str]) -> Self {
        CmdOutput {
            code: 0,
            stdout: stdout.iter().map(|s| s.to_string()).collect(),
            stderr: Vec::new(),
        }
    }

    pub fn failed(code: i32, message: &str) -> Self {
        CmdOutput {
            code,
            stdout: Vec::new(),
            stderr: vec![message.to_string()],
        }
    }

    /// All output lines, stdout first.
    pub fn all_lines(&self) -> impl Iterator<Item = &String> {
        self.stdout.iter().chain(self.stderr.iter())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hive {
    CurrentUser,
    LocalMachine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Other,
}

#[derive(Clone, Debug)]
pub struct Drive {
    /// Root folder, e.g. `C:\`.
    pub root: PathBuf,
    pub kind: DriveKind,
    /// Free space available to the caller; `None` when the drive is not ready.
    pub free: Option<u64>,
}

impl Drive {
    /// `C:` style name.
    pub fn name(&self) -> String {
        self.root.to_string_lossy().chars().take(2).collect()
    }
}

/// A registry key's string values (REG_SZ / REG_EXPAND_SZ), keyed by value name.
pub type RegValues = BTreeMap<String, String>;

pub trait Sys: Send + Sync {
    // ---- reading -------------------------------------------------------------------------------
    fn env(&self, key: &str) -> Option<String>;
    fn now(&self) -> SystemTime;
    fn is_admin(&self) -> bool;
    fn user_sid(&self) -> Option<String>;
    /// Names of running processes, without the `.exe` extension.
    fn process_names(&self) -> Vec<String>;
    /// First of `names` found on PATH (exact file names, e.g. `npm.cmd`).
    fn find_on_path(&self, names: &[&str]) -> Option<PathBuf>;
    fn reg_key_exists(&self, hive: Hive, path: &str) -> bool;
    /// Subkeys of `path` with their string values.
    fn reg_subkeys(&self, hive: Hive, path: &str) -> Vec<(String, RegValues)>;
    fn service_running(&self, name: &str) -> bool;
    fn downloads_dir(&self) -> Option<PathBuf>;
    fn drives(&self) -> Vec<Drive>;
    fn free_space(&self, root: &Path) -> Option<u64>;
    fn sleep(&self, duration: Duration);
    /// Runs a command that only reads state (`npm config get cache`, `dism /AnalyzeComponentStore`).
    fn query(&self, exe: &Path, args: &[String]) -> CmdOutput;

    // ---- changing (only reached through Ctx in apply mode) --------------------------------------
    /// Runs a command that changes state (`npm cache clean`, `wsl --shutdown`, `cleanmgr`).
    fn run_change(&self, exe: &Path, args: &[String]) -> CmdOutput;
    /// Runs `diskpart /s` with these script lines.
    fn diskpart(&self, lines: &[String]) -> CmdOutput;
    /// Deletes one file; clears its read-only attribute first.
    fn delete_file(&self, path: &Path) -> io::Result<()>;
    /// Deletes an empty folder, or a folder link (junction/symlink) without touching its target.
    fn delete_dir(&self, path: &Path) -> io::Result<()>;
    /// Moves a file to the Recycle Bin without any UI. 0 on success, else a shell error code.
    fn recycle(&self, path: &Path) -> i32;
    fn stop_service(&self, name: &str) -> Result<(), String>;
    fn start_service(&self, name: &str);
    fn reg_set_dword(&self, hive: Hive, path: &str, name: &str, value: u32) -> io::Result<()>;
    fn reg_delete_value(&self, hive: Hive, path: &str, name: &str);
}
