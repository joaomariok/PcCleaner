//! Result rows and totals; mirrors the script's Add-Row / Get-Totals rules.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

use serde::Serialize;

use crate::ctx::Ctx;
use crate::util::format_gb;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Mode {
    #[serde(rename = "default")]
    Default,
    #[serde(rename = "opt-in")]
    OptIn,
    #[serde(rename = "opt-in (off)")]
    OptInOff,
    #[serde(rename = "report")]
    Report,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Default => "default",
            Mode::OptIn => "opt-in",
            Mode::OptInOff => "opt-in (off)",
            Mode::Report => "report",
        }
    }

    /// Opt-in steps are "opt-in" when switched on and "opt-in (off)" otherwise.
    pub fn opt_in(on: bool) -> Mode {
        if on { Mode::OptIn } else { Mode::OptInOff }
    }
}

/// Why a row was left alone, for code that must not read the note (which says the same in words, and
/// which the log and the parity check compare as it is).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Status {
    /// An app that uses these files is open: a scan warns, a clean leaves the row alone.
    Running { app: String },
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub category: String,
    /// Step name (`Temp`, `Npm`, ...) this row belongs to.
    pub step: &'static str,
    pub mode: Mode,
    /// Bytes found; `None` when not measured (e.g. needs admin).
    pub found_bytes: Option<u64>,
    /// Bytes freed (apply mode only); can be negative when a cache grew meanwhile.
    pub freed_bytes: Option<i64>,
    pub skipped: Option<u32>,
    pub note: String,
    /// Found is not space a clean would free (a disk's file size, files moved to the Recycle Bin).
    pub no_total: bool,
    /// Not measured or cleaned because the process is not elevated (note "needs admin").
    pub needs_admin: bool,
    /// Folders the row measured, for the app's "Open folder" (report-only rows).
    pub folders: Vec<PathBuf>,
    pub status: Option<Status>,
}

impl Row {
    /// Counted in the TOTAL row (report-only rows and opt-ins that are off are not).
    pub fn in_total(&self) -> bool {
        !matches!(self.mode, Mode::Report | Mode::OptInOff)
    }
}

/// A file listed for the user (Downloads candidates).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedFile {
    pub path: PathBuf,
    pub bytes: u64,
    /// Newer of creation and last-write time, as Unix seconds.
    pub age_unix: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub found_bytes: u64,
    pub freed_bytes: i64,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub apply: bool,
    pub rows: Vec<Row>,
    /// Old Downloads files, largest first (filled by the Downloads step).
    pub downloads: Vec<ListedFile>,
    pub free_before: BTreeMap<String, u64>,
    pub free_after: BTreeMap<String, u64>,
    pub not_run: Vec<String>,
    pub cancelled: bool,
}

/// Note of rows that need administrator rights.
pub const NEEDS_ADMIN: &str = "needs admin";

/// Arguments of one row, built with the helpers below.
pub struct RowSpec<'s> {
    pub category: &'s str,
    pub mode: Mode,
    pub found: Option<u64>,
    pub freed: Option<i64>,
    pub skipped: Option<u32>,
    pub note: &'s str,
    pub no_total: bool,
    pub needs_admin: bool,
    pub folders: Vec<PathBuf>,
    pub status: Option<Status>,
}

impl<'s> RowSpec<'s> {
    pub fn new(category: &'s str, mode: Mode) -> Self {
        RowSpec {
            category,
            mode,
            found: None,
            freed: None,
            skipped: None,
            note: "",
            no_total: false,
            needs_admin: false,
            folders: Vec::new(),
            status: None,
        }
    }
    /// Left alone because `app` is open. The note still says so in words.
    pub fn running(mut self, app: &str) -> Self {
        self.status = Some(Status::Running { app: app.to_string() });
        self
    }
    /// Not run because the process is not elevated; the note becomes "needs admin".
    pub fn needs_admin(mut self) -> Self {
        self.needs_admin = true;
        self.note = NEEDS_ADMIN;
        self
    }
    pub fn folders(mut self, v: Vec<PathBuf>) -> Self {
        self.folders = v;
        self
    }
    pub fn found(mut self, v: Option<u64>) -> Self {
        self.found = v;
        self
    }
    pub fn freed(mut self, v: Option<i64>) -> Self {
        self.freed = v;
        self
    }
    pub fn skipped(mut self, v: Option<u32>) -> Self {
        self.skipped = v;
        self
    }
    pub fn note(mut self, v: &'s str) -> Self {
        self.note = v;
        self
    }
    pub fn no_total(mut self) -> Self {
        self.no_total = true;
        self
    }
}

impl Report {
    pub fn new(apply: bool) -> Self {
        Report {
            apply,
            ..Default::default()
        }
    }

    /// Adds a row and writes the script's `ROW` log line.
    pub fn add(&mut self, ctx: &Ctx, step: &'static str, spec: RowSpec) {
        let row = Row {
            category: spec.category.to_string(),
            step,
            mode: spec.mode,
            found_bytes: spec.found,
            // In a dry run nothing is freed, whatever the step passed.
            freed_bytes: if self.apply { spec.freed } else { None },
            skipped: spec.skipped,
            note: spec.note.to_string(),
            no_total: spec.no_total,
            needs_admin: spec.needs_admin,
            folders: spec.folders,
            status: spec.status,
        };
        ctx.log(&format!(
            "ROW  {} | {} | found {} | freed {} | skipped {} | {}",
            row.category,
            row.mode.as_str(),
            format_gb(row.found_bytes.map(|b| b as i64)),
            format_gb(spec.freed),
            row.skipped.map(|s| s.to_string()).unwrap_or_default(),
            row.note
        ));
        self.rows.push(row);
    }

    /// `Free space (GB):  C: 10.00 -> 12.00 (+2.00)   D: ...` for the drives present before and after.
    pub fn free_space_line(&self) -> String {
        let parts: Vec<String> = self
            .free_after
            .iter()
            .filter_map(|(drv, after)| {
                let before = *self.free_before.get(drv)?;
                let chg = *after as i64 - before as i64;
                let sign = if (chg as f64 / 1_073_741_824.0 * 100.0).round() > 0.0 {
                    "+"
                } else {
                    ""
                };
                Some(format!(
                    "{drv} {} -> {} ({sign}{})",
                    format_gb(Some(before as i64)),
                    format_gb(Some(*after as i64)),
                    format_gb(Some(chg))
                ))
            })
            .collect();
        format!("Free space (GB):  {}", parts.join("   "))
    }

    pub fn totals(&self) -> Totals {
        let mut t = Totals::default();
        for r in self.rows.iter().filter(|r| r.in_total()) {
            if !r.no_total {
                t.found_bytes += r.found_bytes.unwrap_or(0);
            }
            if self.apply {
                t.freed_bytes += r.freed_bytes.unwrap_or(0);
            }
        }
        t
    }
}

/// Newer of creation and last-write time (extracted files often keep an old last-write time).
pub fn file_age(md: &std::fs::Metadata) -> SystemTime {
    let modified = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    match md.created() {
        Ok(c) if c > modified => c,
        _ => modified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_line_shows_change() {
        let mut r = Report::new(true);
        r.free_before.insert("C:".into(), 10 << 30);
        r.free_after.insert("C:".into(), 12 << 30);
        r.free_after.insert("E:".into(), 1 << 30);
        assert_eq!(r.free_space_line(), "Free space (GB):  C: 10.00 -> 12.00 (+2.00)");
    }
}
