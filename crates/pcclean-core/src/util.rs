//! Small helpers shared by steps.

use std::fs;
use std::io;
use std::path::Path;

use serde::Serialize;

/// Largest age, in days, that any option or rule accepts (about ten years).
pub const MAX_DAYS: u32 = 3650;

/// Writes `value` as pretty JSON through a temporary file beside `path`, so a crash never leaves half
/// a file. Creates the folder first.
pub fn write_json_atomic(path: &Path, value: &impl Serialize) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(value).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// Case-insensitive wildcard match supporting `*` and `?` (what the script relies on from PowerShell's
/// `-like` and `Get-Process -Name`).
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Bytes as GB with two decimals, like the script's Format-GB.
pub fn format_gb(bytes: Option<i64>) -> String {
    match bytes {
        None => "n/a".to_string(),
        Some(b) => {
            let s = format!("{:.2}", b as f64 / 1_073_741_824.0);
            // A tiny negative change rounds to "-0.00"; the script (.NET Framework) prints "0.00".
            if s == "-0.00" { "0.00".to_string() } else { s }
        }
    }
}

/// True if `name` looks like `1.2`, `1.2.3` or `1.2.3.4` (the script's `^\d+(\.\d+){1,3}$`).
pub fn is_version_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    (2..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// Numeric version components for sorting; `None` if any part does not fit.
pub fn version_key(name: &str) -> Option<Vec<u64>> {
    name.split('.').map(|p| p.parse::<u64>().ok()).collect()
}

/// True if `needle` occurs in `hay` with no digit or dot right before or after it
/// (the script's `(?<![\d.])VERSION(?![\d.])`).
pub fn contains_standalone_version(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = hay.as_bytes();
    let boundary = |b: u8| b.is_ascii_digit() || b == b'.';
    let mut from = 0;
    while let Some(pos) = hay[from..].find(needle) {
        let start = from + pos;
        let end = start + needle.len();
        let before_ok = start == 0 || !boundary(bytes[start - 1]);
        let after_ok = end >= bytes.len() || !boundary(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matches_like_powershell() {
        assert!(wildcard_match("CapCut*", "CapCut"));
        assert!(wildcard_match("CapCut*", "capcut-helper"));
        assert!(wildcard_match("*.ipch", "a.IPCH"));
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("Rancher Desktop", "rancher desktop"));
        assert!(wildcard_match("$I*", "$IAB12.txt"));
        assert!(!wildcard_match("cargo", "cargo-watch"));
        assert!(!wildcard_match("*.ipch", "a.ipch.bak"));
        assert!(wildcard_match("a?c", "abc"));
    }

    #[test]
    fn format_gb_matches_script() {
        assert_eq!(format_gb(None), "n/a");
        assert_eq!(format_gb(Some(0)), "0.00");
        assert_eq!(format_gb(Some(1_073_741_824)), "1.00");
        assert_eq!(format_gb(Some(-536_870_912)), "-0.50");
        assert_eq!(format_gb(Some(-4096)), "0.00");
    }

    #[test]
    fn version_names() {
        assert!(is_version_name("1.2"));
        assert!(is_version_name("5.9.0.1234"));
        assert!(!is_version_name("5"));
        assert!(!is_version_name("1.2.3.4.5"));
        assert!(!is_version_name("1.2-beta"));
        assert!(!is_version_name("1..2"));
        assert!(version_key("10.2") > version_key("9.9"));
    }

    #[test]
    fn json_is_written_through_a_temp_file_into_a_new_folder() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join(r"new\file.json");
        write_json_atomic(&path, &serde_json::json!({ "a": 1 })).unwrap();
        write_json_atomic(&path, &serde_json::json!({ "a": 2 })).unwrap();
        let back: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back["a"], 2);
        let names: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["file.json"], "no temporary file is left behind");
    }

    #[test]
    fn standalone_version_respects_boundaries() {
        assert!(contains_standalone_version("<v>5.9.0</v>", "5.9.0"));
        assert!(!contains_standalone_version("<v>5.9.0.1</v>", "5.9.0"));
        assert!(!contains_standalone_version("<v>15.9.0</v>", "5.9.0"));
        assert!(contains_standalone_version("a 15.9.0 b 5.9.0", "5.9.0"));
    }
}
