//! Run logs in `%LOCALAPPDATA%\PcClean\logs`, same line format as the script; the last 20 are kept.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::clock::{stamp, time_of_day};
use crate::ctx::LogSink;
use crate::paths::app_dir;

pub const KEEP_LOGS: usize = 20;

pub fn log_dir(local_app_data: &Path) -> PathBuf {
    app_dir(local_app_data).join("logs")
}

pub struct FileLog {
    path: PathBuf,
    file: Mutex<File>,
}

impl FileLog {
    /// Creates `yyyyMMdd-HHmmss-apply.log` / `-dryrun.log` in `dir`, then prunes old logs.
    pub fn create(dir: &Path, apply: bool, now: SystemTime) -> io::Result<FileLog> {
        fs::create_dir_all(dir)?;
        let name = format!("{}{}.log", stamp(now), if apply { "-apply" } else { "-dryrun" });
        let path = dir.join(name);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        prune_logs(dir, KEEP_LOGS);
        Ok(FileLog {
            path,
            file: Mutex::new(file),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl LogSink for FileLog {
    fn line(&self, text: &str) {
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(f, "{} {}", time_of_day(SystemTime::now()), text);
        }
    }
}

/// Deletes all but the newest `keep` `*.log` files in `dir` (by last-write time).
pub fn prune_logs(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut logs: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("log"))
        })
        .filter(|e| e.metadata().map(|m| m.is_file()).unwrap_or(false))
        .map(|e| {
            (
                e.metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH),
                e.path(),
            )
        })
        .collect();
    logs.sort_by_key(|l| std::cmp::Reverse(l.0));
    for (_, p) in logs.into_iter().skip(keep) {
        let _ = fs::remove_file(p);
    }
}

/// In-memory log (tests, and callers that show the log themselves).
#[derive(Default)]
pub struct MemLog {
    lines: Mutex<Vec<String>>,
}

impl MemLog {
    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

impl LogSink for MemLog {
    fn line(&self, text: &str) {
        if let Ok(mut l) = self.lines.lock() {
            l.push(text.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn prune_keeps_newest_logs_only() {
        let dir = tempfile::tempdir().unwrap();
        let base = SystemTime::now() - Duration::from_secs(10_000);
        for i in 0..25u64 {
            let p = dir.path().join(format!("{i:02}.log"));
            let f = File::create(&p).unwrap();
            f.set_modified(base + Duration::from_secs(i * 10)).unwrap();
        }
        File::create(dir.path().join("keep.txt")).unwrap();
        prune_logs(dir.path(), 20);
        let mut left: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), 21);
        assert!(left.contains(&"keep.txt".to_string()));
        assert!(!left.contains(&"04.log".to_string()));
        assert!(left.contains(&"05.log".to_string()));
    }

    #[test]
    fn file_log_writes_timestamped_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log = FileLog::create(dir.path(), false, SystemTime::now()).unwrap();
        log.line("ROW  test");
        let name = log.path().file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with("-dryrun.log"), "{name}");
        let text = fs::read_to_string(log.path()).unwrap();
        assert!(text.trim_end().ends_with("ROW  test"));
        assert_eq!(text.as_bytes()[2], b':');
    }
}
