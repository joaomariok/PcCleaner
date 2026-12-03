//! Test doubles: a strict fake machine rooted in a temp folder, a scripted UI, and fixture helpers.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, FileTimes};
use std::io::{self, Write};
use std::os::windows::fs::FileTimesExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use crate::ctx::{Ctx, Options, Ui};
use crate::engine;
use crate::log::MemLog;
use crate::report::Report;
use crate::selection::Selection;
use crate::sys::{CmdOutput, Drive, DriveKind, Hive, RegValues, Sys};

pub type Responder = Box<dyn Fn(&str, &[String]) -> CmdOutput + Send + Sync>;

/// A machine where every folder lives under `root`. Unknown environment variables are absent (never
/// the real ones), unknown commands fail, and any change outside `root` panics.
pub struct FakeSys {
    pub root: PathBuf,
    pub env: HashMap<String, String>,
    pub admin: bool,
    pub sid: Option<String>,
    pub processes: Vec<String>,
    pub tools: HashMap<String, PathBuf>,
    pub reg_keys: HashSet<(Hive, String)>,
    pub reg_tree: HashMap<(Hive, String), Vec<(String, RegValues)>>,
    pub running_services: HashSet<String>,
    pub fail_stop_service: bool,
    pub downloads: Option<PathBuf>,
    pub drives: Vec<Drive>,
    pub now: SystemTime,
    /// Answers commands by lower-case exe file name and arguments.
    pub responder: Responder,
    pub queries: Mutex<Vec<String>>,
    pub changes: Mutex<Vec<String>>,
}

impl FakeSys {
    /// Standard layout: TEMP, LOCALAPPDATA, APPDATA, USERPROFILE, ProgramData, windir and SystemDrive
    /// all point at folders under `root`; one fixed drive with 100 GB free.
    pub fn new(root: &Path) -> FakeSys {
        let p = |rel: &str| root.join(rel).to_string_lossy().into_owned();
        let env = [
            ("TEMP", p("Temp")),
            ("LOCALAPPDATA", p(r"Profile\AppData\Local")),
            ("APPDATA", p(r"Profile\AppData\Roaming")),
            ("USERPROFILE", p("Profile")),
            ("ProgramData", p("ProgramData")),
            ("windir", p("Windows")),
            ("SystemDrive", p("SysDrive")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        FakeSys {
            root: root.to_path_buf(),
            env,
            admin: false,
            sid: Some("S-1-5-21-1000-2000-3000-1001".into()),
            processes: Vec::new(),
            tools: HashMap::new(),
            reg_keys: HashSet::new(),
            reg_tree: HashMap::new(),
            running_services: HashSet::new(),
            fail_stop_service: false,
            downloads: Some(root.join(r"Profile\Downloads")),
            drives: vec![Drive {
                root: root.join("DriveC"),
                kind: DriveKind::Fixed,
                free: Some(100 << 30),
            }],
            now: SystemTime::now(),
            responder: Box::new(|exe, args| {
                CmdOutput::failed(1, &format!("unexpected command {exe} {}", args.join(" ")))
            }),
            queries: Mutex::new(Vec::new()),
            changes: Mutex::new(Vec::new()),
        }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn env_dir(&self, key: &str) -> PathBuf {
        PathBuf::from(&self.env[key])
    }

    /// Registers a tool on the fake PATH (a real empty file under root, so path checks hold).
    pub fn add_tool(&mut self, name: &str) -> PathBuf {
        let p = self.root.join("bin").join(name);
        write_file(&p, 0, 0);
        self.tools.insert(name.to_lowercase(), p.clone());
        p
    }

    pub fn respond(&mut self, f: impl Fn(&str, &[String]) -> CmdOutput + Send + Sync + 'static) {
        self.responder = Box::new(f);
    }

    pub fn change_log(&self) -> Vec<String> {
        self.changes.lock().unwrap().clone()
    }

    pub fn query_log(&self) -> Vec<String> {
        self.queries.lock().unwrap().clone()
    }

    fn record_change(&self, what: String) {
        self.changes.lock().unwrap().push(what);
    }

    fn assert_inside(&self, path: &Path, what: &str) {
        assert!(
            path.starts_with(&self.root),
            "{what} outside the test root: {}",
            path.display()
        );
    }

    fn exe_name(exe: &Path) -> String {
        exe.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }
}

impl Sys for FakeSys {
    fn env(&self, key: &str) -> Option<String> {
        self.env
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
    }
    fn now(&self) -> SystemTime {
        self.now
    }
    fn is_admin(&self) -> bool {
        self.admin
    }
    fn user_sid(&self) -> Option<String> {
        self.sid.clone()
    }
    fn process_names(&self) -> Vec<String> {
        self.processes.clone()
    }
    fn find_on_path(&self, names: &[&str]) -> Option<PathBuf> {
        names
            .iter()
            .find_map(|n| self.tools.get(&n.to_lowercase()).cloned())
    }
    fn reg_key_exists(&self, hive: Hive, path: &str) -> bool {
        self.reg_keys.contains(&(hive, path.to_lowercase()))
    }
    fn reg_subkeys(&self, hive: Hive, path: &str) -> Vec<(String, RegValues)> {
        self.reg_tree
            .get(&(hive, path.to_lowercase()))
            .cloned()
            .unwrap_or_default()
    }
    fn service_running(&self, name: &str) -> bool {
        self.running_services.contains(name)
    }
    fn downloads_dir(&self) -> Option<PathBuf> {
        self.downloads.clone()
    }
    fn drives(&self) -> Vec<Drive> {
        self.drives.clone()
    }
    fn free_space(&self, root: &Path) -> Option<u64> {
        self.drives
            .iter()
            .find(|d| d.root == root)
            .and_then(|d| d.free)
            .or(Some(50 << 30))
    }
    fn sleep(&self, _duration: Duration) {}
    fn query(&self, exe: &Path, args: &[String]) -> CmdOutput {
        let name = Self::exe_name(exe);
        self.queries
            .lock()
            .unwrap()
            .push(format!("{name} {}", args.join(" ")));
        (self.responder)(&name, args)
    }
    fn run_change(&self, exe: &Path, args: &[String]) -> CmdOutput {
        let name = Self::exe_name(exe);
        self.record_change(format!("run {name} {}", args.join(" ")));
        (self.responder)(&name, args)
    }
    fn diskpart(&self, lines: &[String]) -> CmdOutput {
        self.record_change(format!("diskpart {}", lines.join("; ")));
        (self.responder)("diskpart.exe", lines)
    }
    fn delete_file(&self, path: &Path) -> io::Result<()> {
        self.assert_inside(path, "delete");
        self.record_change(format!("delete {}", path.display()));
        if let Ok(md) = fs::symlink_metadata(path) {
            let mut perm = md.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = fs::set_permissions(path, perm);
        }
        fs::remove_file(path)
    }
    fn delete_dir(&self, path: &Path) -> io::Result<()> {
        self.assert_inside(path, "rmdir");
        self.record_change(format!("rmdir {}", path.display()));
        fs::remove_dir(path)
    }
    fn recycle(&self, path: &Path) -> i32 {
        self.assert_inside(path, "recycle");
        self.record_change(format!("recycle {}", path.display()));
        let bin = self.root.join("recycled");
        let _ = fs::create_dir_all(&bin);
        match fs::rename(path, bin.join(path.file_name().unwrap())) {
            Ok(()) => 0,
            Err(_) => 5,
        }
    }
    fn stop_service(&self, name: &str) -> Result<(), String> {
        self.record_change(format!("stop {name}"));
        if self.fail_stop_service {
            Err("access denied".into())
        } else {
            Ok(())
        }
    }
    fn start_service(&self, name: &str) {
        self.record_change(format!("start {name}"));
    }
    fn reg_set_dword(&self, _hive: Hive, path: &str, name: &str, value: u32) -> io::Result<()> {
        self.record_change(format!("regset {path}\\{name}={value}"));
        Ok(())
    }
    fn reg_delete_value(&self, _hive: Hive, path: &str, name: &str) {
        self.record_change(format!("regdel {path}\\{name}"));
    }
}

/// UI double: fixed confirmation answer, optional cancel, records what it was asked.
#[derive(Default)]
pub struct TestUi {
    pub answer: bool,
    pub cancel: AtomicBool,
    pub confirms: Mutex<Vec<String>>,
    pub steps: Mutex<Vec<String>>,
}

impl TestUi {
    pub fn answering(answer: bool) -> TestUi {
        TestUi {
            answer,
            ..Default::default()
        }
    }
}

impl Ui for TestUi {
    fn step(&self, text: &str) {
        self.steps.lock().unwrap().push(text.to_string());
    }
    fn confirm(&self, title: &str, _details: &[String]) -> bool {
        self.confirms.lock().unwrap().push(title.to_string());
        self.answer
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

/// Result of a test run.
pub struct Run {
    pub report: Report,
    pub log: Vec<String>,
    pub blocked: usize,
}

impl Run {
    pub fn row(&self, category: &str) -> &crate::report::Row {
        self.report
            .rows
            .iter()
            .find(|r| r.category == category)
            .unwrap_or_else(|| {
                panic!(
                    "no row {category}; rows: {:?}",
                    self.report.rows.iter().map(|r| &r.category).collect::<Vec<_>>()
                )
            })
    }
}

pub fn run_with(sys: &FakeSys, opts: &Options, ui: &TestUi, only: &[&'static str]) -> Run {
    let log = MemLog::default();
    let ctx = Ctx::new(sys, opts, &log, ui);
    let sel = Selection::new(Vec::new(), only.to_vec()).unwrap();
    let report = engine::run(&ctx, &sel);
    Run {
        report,
        log: log.lines(),
        blocked: ctx.blocked_changes(),
    }
}

pub fn dry(sys: &FakeSys, only: &[&'static str]) -> Run {
    run_with(sys, &Options::default(), &TestUi::default(), only)
}

pub fn apply(sys: &FakeSys, only: &[&'static str]) -> Run {
    let opts = Options {
        apply: true,
        ..Options::default()
    };
    run_with(sys, &opts, &TestUi::default(), only)
}

/// Writes a file of `size` bytes whose creation and last-write times are `age_days` in the past.
pub fn write_file(path: &Path, size: usize, age_days: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = File::create(path).unwrap();
    f.write_all(&vec![b'x'; size]).unwrap();
    set_age(&f, age_days);
}

pub fn set_age(f: &File, age_days: u64) {
    let t = SystemTime::now() - Duration::from_secs(age_days * 86_400);
    f.set_times(FileTimes::new().set_modified(t).set_accessed(t).set_created(t))
        .unwrap();
}

/// Creates a directory junction (no admin needed).
pub fn junction(link: &Path, target: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}
