//! Console output: colours, the results table and the summary lines.

use std::io::IsTerminal;

use pcclean_core::Report;
use pcclean_core::util::format_gb;

pub const TOTAL_NOTE: &str =
    "Found is an upper bound; excludes report-only, opt-ins that are off, Downloads and WSL file sizes";

#[derive(Clone, Copy)]
pub enum Color {
    Cyan,
    Gray,
    Yellow,
    Red,
}

/// Enables ANSI colours on the Windows console; false when stdout is not a console.
pub fn enable_colors() -> bool {
    use windows_sys::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_OUTPUT_HANDLE, SetConsoleMode,
    };
    if !std::io::stdout().is_terminal() {
        return false;
    }
    // SAFETY: standard handle and console mode calls on this process's own console.
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0u32;
        GetConsoleMode(h, &mut mode) != 0 && SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
}

pub fn paint(colors: bool, c: Color, text: &str) -> String {
    if !colors {
        return text.to_string();
    }
    let code = match c {
        Color::Cyan => "36",
        Color::Gray => "90",
        Color::Yellow => "33",
        Color::Red => "31",
    };
    format!("\x1b[{code}m{text}\x1b[0m")
}

/// The display cells of each row plus the TOTAL row, like the script's Format-Table.
pub fn table_rows(report: &Report) -> Vec<[String; 6]> {
    let mut rows: Vec<[String; 6]> = report
        .rows
        .iter()
        .map(|r| {
            let freed = match (report.apply, r.freed_bytes) {
                (true, Some(f)) => format_gb(Some(f)),
                _ => "-".to_string(),
            };
            [
                r.category.clone(),
                r.mode.as_str().to_string(),
                format_gb(r.found_bytes.map(|b| b as i64)),
                freed,
                r.skipped
                    .filter(|s| *s > 0)
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                r.note.clone(),
            ]
        })
        .collect();
    let t = report.totals();
    rows.push([
        "TOTAL".into(),
        String::new(),
        format_gb(Some(t.found_bytes as i64)),
        if report.apply {
            format_gb(Some(t.freed_bytes))
        } else {
            "-".into()
        },
        String::new(),
        TOTAL_NOTE.into(),
    ]);
    rows
}

pub fn render_table(report: &Report) -> String {
    let header = ["Category", "Mode", "FoundGB", "FreedGB", "Skipped", "Note"].map(String::from);
    let rows = table_rows(report);
    let mut widths = [0usize; 6];
    for r in std::iter::once(&header).chain(rows.iter()) {
        for (i, cell) in r.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let line = |r: &[String; 6]| -> String {
        let mut s = String::new();
        for (i, cell) in r.iter().enumerate() {
            let w = widths[i];
            let padded = if (2..=4).contains(&i) {
                format!("{cell:>w$}")
            } else {
                format!("{cell:<w$}")
            };
            s.push_str(&padded);
            if i < 5 {
                s.push(' ');
            }
        }
        s.trim_end().to_string()
    };
    let rule: [String; 6] = std::array::from_fn(|i| "-".repeat(header[i].chars().count()));
    let mut out = vec![line(&header), line(&rule)];
    out.extend(rows.iter().map(line));
    out.join("\n")
}

/// `C: 10.00 -> 12.00 (+2.00)   D: ...` for drives present before and after.
pub fn free_space_line(report: &Report) -> String {
    let parts: Vec<String> = report
        .free_after
        .iter()
        .filter_map(|(drv, after)| {
            let before = *report.free_before.get(drv)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use pcclean_core::report::{Mode, Row};

    fn row(cat: &str, mode: Mode, found: Option<u64>, freed: Option<i64>, no_total: bool) -> Row {
        Row {
            category: cat.into(),
            step: "Temp",
            mode,
            found_bytes: found,
            freed_bytes: freed,
            skipped: None,
            note: String::new(),
            no_total,
            needs_admin: false,
            folders: Vec::new(),
        }
    }

    #[test]
    fn totals_exclude_report_off_and_no_total_rows() {
        let gb = 1u64 << 30;
        let mut r = Report::new(true);
        r.rows = vec![
            row("a", Mode::Default, Some(2 * gb), Some(gb as i64), false),
            row("b", Mode::Report, Some(5 * gb), None, false),
            row("c", Mode::OptInOff, Some(7 * gb), None, false),
            row("d", Mode::OptIn, Some(3 * gb), None, true),
            row("e", Mode::Default, None, None, false),
        ];
        let t = r.totals();
        assert_eq!(t.found_bytes, 2 * gb);
        assert_eq!(t.freed_bytes, gb as i64);
        let cells = table_rows(&r);
        assert_eq!(cells.last().unwrap()[2], "2.00");
        assert_eq!(cells[4][2], "n/a");
        assert_eq!(cells[3][3], "-");
    }

    #[test]
    fn dry_run_shows_dashes_for_freed() {
        let mut r = Report::new(false);
        r.rows = vec![row("a", Mode::Default, Some(1 << 30), None, false)];
        let cells = table_rows(&r);
        assert_eq!(cells[0][3], "-");
        assert_eq!(cells[1][3], "-");
        assert!(render_table(&r).contains("TOTAL"));
    }

    #[test]
    fn free_space_line_shows_change() {
        let mut r = Report::new(true);
        r.free_before.insert("C:".into(), 10 << 30);
        r.free_after.insert("C:".into(), 12 << 30);
        r.free_after.insert("E:".into(), 1 << 30);
        assert_eq!(free_space_line(&r), "Free space (GB):  C: 10.00 -> 12.00 (+2.00)");
    }
}
