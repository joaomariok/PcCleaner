//! Package-manager caches cleaned through each tool's own command (the script's Invoke-ToolCache).

use std::path::{Path, PathBuf};

use crate::ctx::Ctx;
use crate::fsops::path_bytes;
use crate::report::{Mode, Report, RowSpec};

/// Strips a leading `label: ` (word characters or dashes, a colon, then whitespace), the way the
/// script's `-replace '^[\w-]+:\s+', ''` does. `C:\path` is left alone: no whitespace after the colon.
pub fn strip_label(line: &str) -> &str {
    let label_len = line
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .count();
    if label_len == 0 {
        return line;
    }
    let byte_len: usize = line.chars().take(label_len).map(char::len_utf8).sum();
    let rest = &line[byte_len..];
    let Some(after_colon) = rest.strip_prefix(':') else {
        return line;
    };
    let trimmed = after_colon.trim_start();
    if trimmed.len() == after_colon.len() {
        line
    } else {
        trimmed
    }
}

/// Runs a "print the cache directory" command and returns the first of its last three stdout lines
/// that is an existing path.
pub fn tool_path(ctx: &Ctx, exe: &Path, args: &[&str], category: &str) -> Option<PathBuf> {
    let out = ctx.query(exe, args, category);
    let start = out.stdout.len().saturating_sub(3);
    for line in &out.stdout[start..] {
        let t = strip_label(line).trim().trim_matches('"');
        if !t.is_empty() && Path::new(t).exists() {
            return Some(PathBuf::from(t));
        }
    }
    None
}

pub struct ToolCache<'a> {
    pub name: &'a str,
    pub step: &'static str,
    pub exe_names: &'a [&'a str],
    pub dir_args: &'a [&'a str],
    pub clean_args: &'a [&'a [&'a str]],
    pub note: &'a str,
    /// Measure only this subfolder of the reported cache dir (e.g. npm's `_cacache`).
    pub measure_subdir: Option<&'a str>,
}

pub fn run_tool_cache(ctx: &Ctx, report: &mut Report, t: &ToolCache) {
    ctx.ui.step(t.name);
    fn spec<'s>(name: &'s str, found: Option<u64>, freed: Option<i64>, note: &'s str) -> RowSpec<'s> {
        RowSpec::new(name, Mode::Default)
            .found(found)
            .freed(freed)
            .note(note)
    }
    let row = |found, freed, note| spec(t.name, found, freed, note);
    let Some(exe) = ctx.find_tool(t.exe_names) else {
        report.add(ctx, t.step, row(None, None, "tool not installed"));
        return;
    };
    // If the tool cannot say where its cache is, do not run its clean command blind.
    let Some(mut dir) = tool_path(ctx, &exe, t.dir_args, t.name) else {
        report.add(ctx, t.step, row(None, Some(0), "cache folder not found, skipped"));
        return;
    };
    if let Some(sub) = t.measure_subdir {
        dir = dir.join(sub);
    }
    let dirs = [dir];
    let found = path_bytes(ctx, &dirs);
    if !ctx.apply() {
        report.add(ctx, t.step, row(Some(found), None, t.note));
        return;
    }
    let mut fail = false;
    for args in t.clean_args {
        if ctx.run_change(&exe, args, t.name).code != 0 {
            fail = true;
        }
    }
    let freed = found as i64 - path_bytes(ctx, &dirs) as i64;
    let note = if fail {
        "tool reported an error, see log"
    } else {
        t.note
    };
    report.add(ctx, t.step, row(Some(found), Some(freed), note));
}

#[cfg(test)]
mod tests {
    use super::strip_label;

    #[test]
    fn strip_label_keeps_drive_letters() {
        assert_eq!(
            strip_label(r"C:\Users\me\AppData\npm-cache"),
            r"C:\Users\me\AppData\npm-cache"
        );
        assert_eq!(
            strip_label(r"http-cache: C:\nuget\v3-cache"),
            r"C:\nuget\v3-cache"
        );
        assert_eq!(strip_label(r"global-packages:   D:\pkgs"), r"D:\pkgs");
        assert_eq!(strip_label(r"info:C:\x"), r"info:C:\x");
        assert_eq!(strip_label(r":  C:\x"), r":  C:\x");
        assert_eq!(strip_label(""), "");
    }
}
