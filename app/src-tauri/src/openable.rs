//! Paths the window may ask to open: only those the engine itself reported (report-row folders and
//! run logs) plus the log folder, so a page bug cannot open arbitrary paths.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use pcclean_core::session::Outcome;

pub struct Openable(Mutex<HashSet<PathBuf>>);

impl Openable {
    pub fn new(initial: impl IntoIterator<Item = PathBuf>) -> Self {
        Openable(Mutex::new(initial.into_iter().collect()))
    }

    fn set(&self) -> std::sync::MutexGuard<'_, HashSet<PathBuf>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add_outcome(&self, out: &Outcome) {
        let mut set = self.set();
        for row in &out.report.rows {
            set.extend(row.folders.iter().cloned());
        }
        set.insert(out.log_path.clone());
    }

    pub fn allows(&self, path: &Path) -> bool {
        self.set().contains(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcclean_core::report::{Mode, Report, Row, Totals};
    use pcclean_core::session::Kind;

    fn outcome(folders: &[&str], log: &str) -> Outcome {
        let mut report = Report::default();
        report.rows.push(Row {
            category: "Gradle".into(),
            step: "Report",
            mode: Mode::Report,
            found_bytes: Some(1),
            freed_bytes: None,
            skipped: None,
            note: String::new(),
            no_total: false,
            needs_admin: false,
            folders: folders.iter().map(PathBuf::from).collect(),
            status: None,
        });
        Outcome {
            kind: Kind::Scan,
            report,
            totals: Totals::default(),
            admin: false,
            log_path: PathBuf::from(log),
            rules_digest: String::new(),
            rule_errors: Vec::new(),
        }
    }

    #[test]
    fn only_reported_folders_logs_and_the_log_folder_open() {
        let o = Openable::new([PathBuf::from(r"C:\L\PcClean\logs")]);
        assert!(o.allows(Path::new(r"C:\L\PcClean\logs")));
        assert!(!o.allows(Path::new(r"C:\Users\me\.gradle")));
        o.add_outcome(&outcome(&[r"C:\Users\me\.gradle"], r"C:\L\PcClean\logs\a.log"));
        assert!(o.allows(Path::new(r"C:\Users\me\.gradle")));
        assert!(o.allows(Path::new(r"C:\L\PcClean\logs\a.log")));
        assert!(!o.allows(Path::new(r"C:\Windows\System32")));
        assert!(
            !o.allows(Path::new(r"C:\Users\me")),
            "a parent of a reported folder is not"
        );
    }
}
