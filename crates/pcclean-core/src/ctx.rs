//! What a step gets to work with: options, logging, UI hooks, and a gated view of [`Sys`].
//!
//! Reads go straight through. Every change (delete, recycle, service stop/start, registry write,
//! state-changing command) is refused unless `opts.apply` is set; a refusal is logged as `BLOCKED`
//! and counted, so a dry run is safe by construction and tests can prove no step tried to change
//! anything.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use crate::rules::Rule;
use crate::sys::{CmdOutput, Drive, Hive, RegValues, Sys};
use crate::util::wildcard_match;

/// Run options; mirrors the script's parameters.
#[derive(Clone, Debug)]
pub struct Options {
    /// Actually delete. Without it every step only measures.
    pub apply: bool,
    pub downloads: bool,
    /// Age threshold for Downloads, in days (1..=3650).
    pub older_than_days: u32,
    pub shader_cache: bool,
    pub remove_previous_windows: bool,
    pub compact_wsl: bool,
    pub deep_clean: bool,
    /// Recycle Bin: only items deleted more than this many days ago; 0 = all (except this run's).
    pub recycle_older_than_days: u32,
    /// When this run started; Recycle Bin items deleted after it are always kept.
    pub run_start: SystemTime,
    /// Opt-ins of the rule steps (browser caches, app caches, thumbnails, custom folders).
    pub browser_cache: bool,
    pub app_cache: bool,
    pub thumbnails: bool,
    pub custom_folders: bool,
    /// Folder rules in effect (built-in plus rules.json); see [`crate::rules::load`].
    pub rules: Vec<Rule>,
    /// Downloads files the user kept ticked; `None` = every listed file. A clean recycles only files
    /// that are both picked and still listed.
    pub downloads_picked: Option<Vec<PathBuf>>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            apply: false,
            downloads: false,
            older_than_days: 90,
            shader_cache: false,
            remove_previous_windows: false,
            compact_wsl: false,
            deep_clean: false,
            recycle_older_than_days: 0,
            run_start: SystemTime::now(),
            browser_cache: false,
            app_cache: false,
            thumbnails: false,
            custom_folders: false,
            rules: Vec::new(),
            downloads_picked: None,
        }
    }
}

/// Hooks to whoever drives the run (CLI or GUI).
pub trait Ui: Send + Sync {
    /// The run holds the single-instance lock and has opened its log; the steps start next.
    fn opened(&self, _log: &Path) {}
    /// Step `index` (0-based) of the `total` selected steps is about to run.
    fn begin(&self, _step: &'static str, _index: usize, _total: usize) {}
    /// The step finished and added these rows.
    fn finished(&self, _step: &'static str, _rows: &[crate::report::Row]) {}
    /// A step (or sub-step) started; the text is what the script printed with Write-Step.
    fn step(&self, _text: &str) {}
    /// Something the user should see while it happens (e.g. "DISM cleanup is running").
    fn notice(&self, _text: &str) {}
    /// Ask before a disruptive action. Returning false cancels just that action.
    fn confirm(&self, _title: &str, _details: &[String]) -> bool {
        false
    }
    /// True once the user asked to stop; checked between steps and between files.
    fn cancelled(&self) -> bool {
        false
    }
}

/// Destination of log lines (the run log file in production).
pub trait LogSink: Send + Sync {
    fn line(&self, text: &str);
}

pub struct Ctx<'a> {
    sys: &'a dyn Sys,
    pub opts: &'a Options,
    log: &'a dyn LogSink,
    pub ui: &'a dyn Ui,
    blocked: AtomicUsize,
}

impl<'a> Ctx<'a> {
    pub fn new(sys: &'a dyn Sys, opts: &'a Options, log: &'a dyn LogSink, ui: &'a dyn Ui) -> Self {
        Ctx {
            sys,
            opts,
            log,
            ui,
            blocked: AtomicUsize::new(0),
        }
    }

    pub fn apply(&self) -> bool {
        self.opts.apply
    }

    pub fn log(&self, text: &str) {
        self.log.line(text);
    }

    /// Number of changes refused because the run is not in apply mode. Always 0 for correct steps.
    pub fn blocked_changes(&self) -> usize {
        self.blocked.load(Ordering::SeqCst)
    }

    fn gate(&self, what: &str) -> bool {
        if self.opts.apply {
            return true;
        }
        self.blocked.fetch_add(1, Ordering::SeqCst);
        self.log(&format!("BLOCKED (dry run) {what}"));
        false
    }

    fn blocked_err(what: &str) -> io::Error {
        io::Error::other(format!("dry run: refused {what}"))
    }

    // ---- reading -------------------------------------------------------------------------------

    pub fn env(&self, key: &str) -> Option<String> {
        self.sys.env(key).filter(|v| !v.trim().is_empty())
    }

    pub fn env_path(&self, key: &str) -> Option<PathBuf> {
        self.env(key).map(PathBuf::from)
    }

    /// The user's profile folder (`$HOME` in the script).
    pub fn home(&self) -> Option<PathBuf> {
        self.env_path("USERPROFILE")
    }

    /// `C:` style system drive.
    pub fn system_drive(&self) -> Option<String> {
        self.env("SystemDrive")
    }

    pub fn now(&self) -> SystemTime {
        self.sys.now()
    }

    /// `now - days`, or `None` for 0 days (no age limit).
    pub fn cutoff(&self, days: u32) -> Option<SystemTime> {
        if days == 0 {
            return None;
        }
        self.now()
            .checked_sub(Duration::from_secs(u64::from(days) * 86_400))
    }

    pub fn is_admin(&self) -> bool {
        self.sys.is_admin()
    }

    pub fn user_sid(&self) -> Option<String> {
        self.sys.user_sid()
    }

    /// True if any running process name (without `.exe`) matches one of the wildcard patterns.
    pub fn process_running(&self, patterns: &[&str]) -> bool {
        let names = self.sys.process_names();
        patterns
            .iter()
            .any(|p| names.iter().any(|n| wildcard_match(p, n)))
    }

    pub fn find_tool(&self, names: &[&str]) -> Option<PathBuf> {
        self.sys.find_on_path(names)
    }

    pub fn reg_key_exists(&self, hive: Hive, path: &str) -> bool {
        self.sys.reg_key_exists(hive, path)
    }

    pub fn reg_subkeys(&self, hive: Hive, path: &str) -> Vec<(String, RegValues)> {
        self.sys.reg_subkeys(hive, path)
    }

    pub fn service_running(&self, name: &str) -> bool {
        self.sys.service_running(name)
    }

    pub fn downloads_dir(&self) -> Option<PathBuf> {
        self.sys.downloads_dir()
    }

    pub fn drives(&self) -> Vec<Drive> {
        self.sys.drives()
    }

    pub fn free_space(&self, root: &Path) -> Option<u64> {
        self.sys.free_space(root)
    }

    pub fn sleep(&self, duration: Duration) {
        self.sys.sleep(duration)
    }

    /// Runs a read-only command and logs it like the script's Invoke-External.
    pub fn query(&self, exe: &Path, args: &[&str], category: &str) -> CmdOutput {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        self.log_run(exe, &args, category);
        let out = self.sys.query(exe, &args);
        self.log_output(&out);
        out
    }

    // ---- changing (gated) ------------------------------------------------------------------------

    pub fn run_change(&self, exe: &Path, args: &[&str], category: &str) -> CmdOutput {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        if !self.gate(&format!("[{category}] {} {}", exe.display(), args.join(" "))) {
            return CmdOutput::failed(-1, "dry run");
        }
        self.log_run(exe, &args, category);
        let out = self.sys.run_change(exe, &args);
        self.log_output(&out);
        out
    }

    pub fn diskpart(&self, lines: &[String], category: &str) -> CmdOutput {
        if !self.gate(&format!("[{category}] diskpart")) {
            return CmdOutput::failed(-1, "dry run");
        }
        self.log(&format!(
            "RUN  [{category}] diskpart.exe /s <{}>",
            lines.join("; ")
        ));
        let out = self.sys.diskpart(lines);
        self.log_output(&out);
        out
    }

    pub fn delete_file(&self, path: &Path) -> io::Result<()> {
        if !self.gate(&format!("delete {}", path.display())) {
            return Err(Self::blocked_err("delete"));
        }
        self.sys.delete_file(path)
    }

    pub fn delete_dir(&self, path: &Path) -> io::Result<()> {
        if !self.gate(&format!("rmdir {}", path.display())) {
            return Err(Self::blocked_err("rmdir"));
        }
        self.sys.delete_dir(path)
    }

    pub fn recycle(&self, path: &Path) -> i32 {
        if !self.gate(&format!("recycle {}", path.display())) {
            return -1;
        }
        self.sys.recycle(path)
    }

    pub fn stop_service(&self, name: &str) -> Result<(), String> {
        if !self.gate(&format!("stop service {name}")) {
            return Err("dry run".into());
        }
        self.sys.stop_service(name)
    }

    pub fn start_service(&self, name: &str) {
        if self.gate(&format!("start service {name}")) {
            self.sys.start_service(name);
        }
    }

    pub fn reg_set_dword(&self, hive: Hive, path: &str, name: &str, value: u32) -> io::Result<()> {
        if !self.gate(&format!("set registry {path}\\{name}")) {
            return Err(Self::blocked_err("registry write"));
        }
        self.sys.reg_set_dword(hive, path, name, value)
    }

    pub fn reg_delete_value(&self, hive: Hive, path: &str, name: &str) {
        if self.gate(&format!("delete registry value {path}\\{name}")) {
            self.sys.reg_delete_value(hive, path, name);
        }
    }

    // ---- logging helpers ---------------------------------------------------------------------------

    fn log_run(&self, exe: &Path, args: &[String], category: &str) {
        self.log(&format!("RUN  [{category}] {} {}", exe.display(), args.join(" ")));
    }

    fn log_output(&self, out: &CmdOutput) {
        for l in out.all_lines() {
            self.log(&format!("     {l}"));
        }
        self.log(&format!("     exit code {}", out.code));
    }
}
