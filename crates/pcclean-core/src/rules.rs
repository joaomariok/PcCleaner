//! Folder rules: the built-in app caches (`default-rules.json`, compiled in) and the user's
//! `%LOCALAPPDATA%\PcClean\rules.json`, which adds custom folders and can replace or switch off a
//! built-in rule by its id.
//!
//! Whatever a rule says, [`refusal`] keeps the engine away from drive roots, the profile and system
//! folders, and anything reached through a link.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::fsops::{is_dir_attr, is_reparse};
use crate::util::wildcard_match;

/// The steps that run rules. Built-in rules name theirs; the user's own rules run in [`CUSTOM_STEP`].
pub const RULE_STEPS: [&str; 4] = ["BrowserCache", "AppCache", "Thumbnails", CUSTOM_STEP];
pub const CUSTOM_STEP: &str = "CustomFolders";

const BUILTIN_JSON: &str = include_str!("default-rules.json");
const MAX_DAYS: u32 = 3650;

/// A rule as the engine runs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub step: &'static str,
    /// Folder patterns: `%VAR%` is expanded; `*` and `?` match folder names within one level.
    pub paths: Vec<String>,
    /// Only files older than this many days (0 = any age).
    pub older_than_days: u32,
    /// File name pattern.
    pub filter: String,
    /// Process names (without `.exe`); while one runs, a clean leaves the rule alone.
    pub skip_if_running: Vec<String>,
}

/// One entry of a rules file, before it is checked.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawRule {
    id: String,
    name: Option<String>,
    step: Option<String>,
    paths: Option<Vec<String>>,
    older_than_days: Option<u32>,
    filter: Option<String>,
    skip_if_running: Option<Vec<String>>,
    enabled: Option<bool>,
}

/// The rules in effect, and what was wrong with the rules file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedRules {
    pub rules: Vec<Rule>,
    pub errors: Vec<String>,
}

impl LoadedRules {
    /// Fingerprint of the rules in effect: a clean refuses to run on other rules than its scan saw.
    pub fn digest(&self) -> String {
        let text = serde_json::to_string(&self.rules).unwrap_or_default();
        // FNV-1a: stable across builds, unlike std's hasher.
        let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        format!("{hash:016x}")
    }
}

pub fn rules_path(local_app_data: &Path) -> PathBuf {
    local_app_data.join(r"PcClean\rules.json")
}

/// The built-in rules plus the rules file at `path` (a missing file means no changes).
pub fn load(path: &Path) -> LoadedRules {
    match fs::read_to_string(path) {
        Ok(text) => merge(Some(&text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => merge(None),
        Err(e) => {
            let mut loaded = merge(None);
            loaded.errors.push(format!(
                "rules.json could not be read ({e}); only the built-in rules are used."
            ));
            loaded
        }
    }
}

/// The built-in rules merged with the text of a user rules file.
pub fn merge(user: Option<&str>) -> LoadedRules {
    let mut out = LoadedRules::default();
    let builtin: Vec<Value> = match serde_json::from_str::<FileShape>(BUILTIN_JSON) {
        Ok(f) => f.rules,
        Err(e) => {
            out.errors.push(format!("Built-in rules are broken: {e}"));
            Vec::new()
        }
    };
    for v in builtin {
        match serde_json::from_value::<RawRule>(v)
            .map_err(|e| e.to_string())
            .and_then(|raw| {
                let step = builtin_step(raw.step.as_deref())?;
                build(raw, step)
            }) {
            Ok(r) => out.rules.push(r),
            Err(e) => out.errors.push(format!("Built-in rule: {e}")),
        }
    }
    // Built-in rules come first; the user's new rules are appended after them.
    let mut builtin_count = out.rules.len();
    let Some(text) = user else { return out };
    let file = match serde_json::from_str::<FileShape>(text.trim_start_matches('\u{feff}')) {
        Ok(f) => f,
        Err(e) => {
            out.errors.push(format!(
                "rules.json is not valid ({e}); only the built-in rules are used."
            ));
            return out;
        }
    };
    let mut seen = HashSet::new();
    for (i, v) in file.rules.into_iter().enumerate() {
        let raw = match serde_json::from_value::<RawRule>(v) {
            Ok(r) => r,
            Err(e) => {
                out.errors.push(format!("rules.json, rule {}: {e}", i + 1));
                continue;
            }
        };
        let label = format!("rules.json, rule '{}'", raw.id);
        if let Err(e) = check_id(&raw.id) {
            out.errors.push(format!("rules.json, rule {}: {e}", i + 1));
            continue;
        }
        if !seen.insert(raw.id.to_lowercase()) {
            out.errors
                .push(format!("{label}: this id is used twice; only the first is used."));
            continue;
        }
        if raw.step.is_some() {
            out.errors
                .push(format!("{label}: \"step\" can only be set by built-in rules."));
            continue;
        }
        let enabled = raw.enabled.unwrap_or(true);
        let pos = out.rules[..builtin_count]
            .iter()
            .position(|r| r.id.eq_ignore_ascii_case(&raw.id));
        match pos {
            Some(p) if !enabled => {
                out.rules.remove(p);
                builtin_count -= 1;
            }
            Some(p) => {
                let step = out.rules[p].step;
                match build(raw, step) {
                    Ok(r) => out.rules[p] = r,
                    Err(e) => out
                        .errors
                        .push(format!("{label}: {e}; the built-in rule is used.")),
                }
            }
            None if !enabled => {}
            None => match build(raw, CUSTOM_STEP) {
                Ok(r) => out.rules.push(r),
                Err(e) => out.errors.push(format!("{label}: {e}")),
            },
        }
    }
    out
}

/// Ids of the built-in rules.
pub fn builtin_ids() -> Vec<String> {
    merge(None).rules.into_iter().map(|r| r.id).collect()
}

#[derive(Deserialize)]
struct FileShape {
    #[serde(default)]
    rules: Vec<Value>,
}

fn builtin_step(step: Option<&str>) -> Result<&'static str, String> {
    let s = step.ok_or("a built-in rule needs a step")?;
    RULE_STEPS
        .iter()
        .copied()
        .find(|r| *r == s && *r != CUSTOM_STEP)
        .ok_or_else(|| format!("unknown step '{s}'"))
}

fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "the id '{id}' must be 1 to 64 letters, digits, '-', '_' or '.'"
        ))
    }
}

fn build(raw: RawRule, step: &'static str) -> Result<Rule, String> {
    let name = raw.name.unwrap_or_default().trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("needs a name of 1 to 100 characters".into());
    }
    let paths: Vec<String> = raw
        .paths
        .unwrap_or_default()
        .iter()
        .map(|p| p.trim().to_string())
        .collect();
    if paths.is_empty() {
        return Err("needs at least one folder in \"paths\"".into());
    }
    for p in &paths {
        check_pattern(p)?;
    }
    let older_than_days = raw.older_than_days.unwrap_or(0);
    if older_than_days > MAX_DAYS {
        return Err(format!("\"olderThanDays\" must be 0 to {MAX_DAYS}"));
    }
    let filter = raw.filter.unwrap_or_else(|| "*".into()).trim().to_string();
    if filter.is_empty() || filter.contains(['\\', '/']) {
        return Err("\"filter\" must be a file name pattern such as *.tmp".into());
    }
    let mut skip_if_running = Vec::new();
    for p in raw.skip_if_running.unwrap_or_default() {
        let p = p.trim();
        let p = if p.to_ascii_lowercase().ends_with(".exe") {
            &p[..p.len() - 4]
        } else {
            p
        };
        if p.is_empty() || p.contains(['\\', '/']) {
            return Err("\"skipIfRunning\" takes process names such as chrome".into());
        }
        skip_if_running.push(p.to_string());
    }
    Ok(Rule {
        id: raw.id,
        name,
        step,
        paths,
        older_than_days,
        filter,
        skip_if_running,
    })
}

/// Checks a folder pattern's shape; `%VAR%` and the drive are checked when it is expanded.
pub fn check_pattern(pattern: &str) -> Result<(), String> {
    let p = pattern.trim();
    if p.is_empty() {
        return Err("a folder is empty".into());
    }
    if !p.matches('%').count().is_multiple_of(2) {
        return Err(format!("{p}: unbalanced %"));
    }
    if p.starts_with(r"\\") || p.starts_with("//") {
        return Err(format!("{p}: network paths are not supported"));
    }
    for seg in p.split(['\\', '/']) {
        if seg == "." || seg == ".." {
            return Err(format!("{p}: '.' and '..' are not allowed"));
        }
        if seg.contains("**") {
            return Err(format!(
                "{p}: '**' is not supported; use * within one folder name"
            ));
        }
    }
    Ok(())
}

/// Replaces each `%NAME%` from the environment. An unknown or empty variable is an error.
pub fn expand_vars(pattern: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after
            .find('%')
            .ok_or_else(|| format!("{pattern}: unbalanced %"))?;
        let name = &after[..end];
        let value = (!name.is_empty())
            .then(|| env(name))
            .flatten()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| format!("{pattern}: unknown variable %{name}%"))?;
        out.push_str(&value);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Where a folder pattern points now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    /// Existing folders the rule may clean.
    pub folders: Vec<PathBuf>,
    /// Folders the refusal list keeps out, with the reason.
    pub refused: Vec<(PathBuf, String)>,
    /// Folders the pattern names that do not exist.
    pub missing: Vec<PathBuf>,
}

/// Expands a folder pattern: `%VAR%`, then `*` / `?` segments against the folders that exist (links
/// are never entered). Each result is checked against [`refusal`]. Err for a malformed pattern.
pub fn resolve(pattern: &str, env: &dyn Fn(&str) -> Option<String>) -> Result<Resolved, String> {
    check_pattern(pattern)?;
    let expanded = expand_vars(pattern.trim(), env)?.replace('/', "\\");
    let bytes = expanded.as_bytes();
    let absolute =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    if !absolute {
        return Err(format!("{pattern}: must be a full path such as D:\\Builds"));
    }
    let mut current = vec![PathBuf::from(format!("{}\\", &expanded[..2]))];
    for seg in expanded[3..].split('\\').filter(|s| !s.is_empty()) {
        if seg == "." || seg == ".." {
            return Err(format!("{pattern}: '.' and '..' are not allowed"));
        }
        if seg.contains(['*', '?']) {
            let mut next = Vec::new();
            for base in &current {
                let Ok(entries) = fs::read_dir(base) else { continue };
                for e in entries.flatten() {
                    let Ok(md) = e.metadata() else { continue };
                    if is_dir_attr(&md)
                        && !is_reparse(&md)
                        && wildcard_match(seg, &e.file_name().to_string_lossy())
                    {
                        next.push(e.path());
                    }
                }
            }
            next.sort();
            current = next;
        } else {
            for c in &mut current {
                c.push(seg);
            }
        }
    }
    let mut out = Resolved::default();
    for path in current {
        if let Some(why) = refusal(&path, env) {
            out.refused.push((path, why));
        } else if path.is_dir() {
            out.folders.push(path);
        } else {
            out.missing.push(path);
        }
    }
    Ok(out)
}

/// Lower-case components (`c:`, `users`, ...) for comparing paths.
fn parts(path: &Path) -> Vec<String> {
    path.to_string_lossy()
        .replace('/', "\\")
        .split('\\')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect()
}

fn starts_with(long: &[String], prefix: &[String]) -> bool {
    long.len() >= prefix.len() && long[..prefix.len()] == *prefix
}

/// The path as Windows itself names it: the deepest existing folder in its long, final form (8.3
/// short names expanded), plus the rest as written. `None` when no part of it exists.
fn long_form(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(c) = fs::canonicalize(cur) {
            let s = c.to_string_lossy().into_owned();
            let mut p = PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s));
            for r in rest.iter().rev() {
                p.push(r);
            }
            return Some(p);
        }
        rest.push(cur.file_name()?.to_os_string());
        cur = cur.parent()?;
    }
}

/// The ways to compare a path: as written and, where it exists, as Windows resolves it.
fn forms(path: &Path) -> Vec<Vec<String>> {
    let mut out = vec![parts(path)];
    if let Some(l) = long_form(path).map(|l| parts(&l))
        && l != out[0]
    {
        out.push(l);
    }
    out
}

/// Why the engine must never clean `path`, or `None`. The rules file cannot change this list:
/// - a drive root;
/// - the profile, `AppData`, `Users` and `ProgramData` folders, or any folder holding one of them
///   (their subfolders are fine);
/// - `Windows`, both Program Files folders and PcClean's own folder, including everything in them;
/// - any path that goes through a link (junction, symlink, mount point).
///
/// Aliases Windows resolves to the same folder count as that folder: names ending in a dot or space
/// are refused outright, and 8.3 short names are compared in their long form.
pub fn refusal(path: &Path, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let raw = parts(path);
    if raw.len() <= 1 {
        return Some("it is a drive root".into());
    }
    if raw[1..].iter().any(|c| c.ends_with('.') || c.ends_with(' ')) {
        return Some("a folder name ends in a dot or a space".into());
    }
    let mine = forms(path);
    let var = |k: &str| env(k).filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    let profile = var("USERPROFILE");
    let mut whole = vec![
        profile.clone(),
        var("APPDATA"),
        var("LOCALAPPDATA"),
        var("ProgramData"),
        profile.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)),
        // `C:` joined with a name would be drive-relative, so build `C:\Users` as text.
        var("SystemDrive").map(|d| PathBuf::from(format!("{}\\Users", d.display()))),
    ];
    // %USERPROFILE%\AppData is covered as the parent of %APPDATA% and %LOCALAPPDATA%.
    whole.extend(
        [var("APPDATA"), var("LOCALAPPDATA")]
            .into_iter()
            .map(|v| v.and_then(|p| p.parent().map(Path::to_path_buf))),
    );
    let any = |protected: &Path, hit: &dyn Fn(&[String], &[String]) -> bool| {
        let theirs = forms(protected);
        mine.iter().any(|m| theirs.iter().any(|t| hit(m, t)))
    };
    for w in whole.into_iter().flatten() {
        if any(&w, &|m, t| starts_with(t, m)) {
            return Some(format!("it is or holds {}", w.display()));
        }
    }
    let subtrees = [
        var("windir"),
        var("SystemRoot"),
        var("ProgramFiles"),
        var("ProgramFiles(x86)"),
        var("ProgramW6432"),
        var("LOCALAPPDATA").map(|l| l.join("PcClean")),
    ];
    for s in subtrees.into_iter().flatten() {
        if any(&s, &|m, t| starts_with(m, t) || starts_with(t, m)) {
            return Some(format!("it is in or holds {}", s.display()));
        }
    }
    let mut chain: Vec<&Path> = path.ancestors().collect();
    chain.reverse();
    for a in chain {
        if fs::symlink_metadata(a).is_ok_and(|md| is_reparse(&md)) {
            return Some(format!("it goes through the link {}", a.display()));
        }
    }
    None
}

// ---- the custom folders editor -----------------------------------------------------------------------

/// A custom folder as the window's editor shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomFolder {
    /// Empty for a folder added in the editor; an id is made from the name when saved.
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub paths: Vec<String>,
    #[serde(default)]
    pub older_than_days: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// What the editor needs: the custom folders and whether the file can be saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesView {
    pub path: PathBuf,
    /// False when rules.json exists but is not valid JSON: the editor must not overwrite it.
    pub editable: bool,
    pub custom: Vec<CustomFolder>,
    pub errors: Vec<String>,
}

enum FileState {
    Missing,
    Broken(String),
    Ok(Map<String, Value>),
}

fn read_file(path: &Path) -> FileState {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return FileState::Missing,
        Err(e) => return FileState::Broken(e.to_string()),
    };
    match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        Ok(Value::Object(m)) if m.get("rules").is_none_or(Value::is_array) => FileState::Ok(m),
        Ok(_) => FileState::Broken("expected an object with a \"rules\" list".into()),
        Err(e) => FileState::Broken(e.to_string()),
    }
}

fn entries(map: &Map<String, Value>) -> Vec<Value> {
    map.get("rules")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The custom rule an entry stands for (None for built-in overrides and entries that do not parse).
fn as_custom(v: &Value, builtin: &[String]) -> Option<CustomFolder> {
    let raw: RawRule = serde_json::from_value(v.clone()).ok()?;
    if builtin.iter().any(|b| b.eq_ignore_ascii_case(&raw.id)) {
        return None;
    }
    Some(CustomFolder {
        id: raw.id,
        name: raw.name.unwrap_or_default(),
        paths: raw.paths.unwrap_or_default(),
        older_than_days: raw.older_than_days.unwrap_or(0),
        enabled: raw.enabled.unwrap_or(true),
    })
}

pub fn view(path: &Path) -> RulesView {
    let errors = load(path).errors;
    let builtin = builtin_ids();
    let (editable, custom) = match read_file(path) {
        FileState::Missing => (true, Vec::new()),
        FileState::Broken(_) => (false, Vec::new()),
        FileState::Ok(m) => (
            true,
            entries(&m)
                .iter()
                .filter_map(|v| as_custom(v, &builtin))
                .collect(),
        ),
    };
    RulesView {
        path: path.to_path_buf(),
        editable,
        custom,
        errors,
    }
}

/// Checks one custom folder as the engine would run it, against the folders on this machine now.
pub fn check_custom(f: &CustomFolder, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let label = if f.name.trim().is_empty() {
        "A custom folder".to_string()
    } else {
        format!("'{}'", f.name.trim())
    };
    let mut errors = Vec::new();
    if f.name.trim().is_empty() || f.name.trim().chars().count() > 100 {
        errors.push(format!("{label} needs a name of 1 to 100 characters."));
    }
    if f.older_than_days > MAX_DAYS {
        errors.push(format!("{label}: the age must be 0 to {MAX_DAYS} days."));
    }
    let paths = clean_paths(&f.paths);
    if paths.is_empty() {
        errors.push(format!("{label} needs at least one folder."));
    }
    for p in &paths {
        match resolve(p, env) {
            Ok(r) => {
                for (path, why) in r.refused {
                    errors.push(format!("{label}: {} is refused: {why}.", path.display()));
                }
            }
            Err(e) => errors.push(format!("{label}: {e}.")),
        }
    }
    errors
}

/// Trims each folder, drops empty lines and the quotes Explorer's "Copy as path" adds.
fn clean_paths(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(|p| p.trim().trim_matches('"').trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.trim_matches('-').chars().take(40).collect();
    let s = s.trim_end_matches('-');
    if s.is_empty() {
        "custom".into()
    } else {
        format!("custom-{s}")
    }
}

/// Replaces the custom folders in the rules file with `folders`, keeping the built-in overrides, the
/// entries that do not parse, and the fields the editor does not show. Writes through a temporary
/// file. Refuses (with the reasons) when a folder is invalid or the file is not valid JSON.
pub fn save_custom(
    path: &Path,
    folders: &[CustomFolder],
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<(), Vec<String>> {
    let errors: Vec<String> = folders.iter().flat_map(|f| check_custom(f, env)).collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    let mut map = match read_file(path) {
        FileState::Missing => Map::new(),
        FileState::Broken(e) => {
            return Err(vec![format!(
                "rules.json is not valid ({e}). Fix or delete it first: nothing was saved."
            )]);
        }
        FileState::Ok(m) => m,
    };
    let builtin = builtin_ids();
    let old = entries(&map);
    let is_owned = |v: &Value| as_custom(v, &builtin).is_some();
    let mut used: HashSet<String> = builtin.iter().map(|b| b.to_lowercase()).collect();
    used.extend(
        old.iter()
            .filter(|v| !is_owned(v))
            .filter_map(|v| v.get("id").and_then(Value::as_str))
            .map(str::to_lowercase),
    );
    let mut out: Vec<Value> = old.iter().filter(|v| !is_owned(v)).cloned().collect();
    for f in folders {
        let existing = (!f.id.is_empty())
            .then(|| {
                old.iter().find(|v| {
                    is_owned(v)
                        && v.get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| id.eq_ignore_ascii_case(&f.id))
                })
            })
            .flatten();
        // A folder keeps its id (and the fields the editor does not show) unless the id is taken.
        let (id, mut obj) = match existing {
            Some(v) if used.insert(f.id.to_lowercase()) => {
                (f.id.clone(), v.as_object().cloned().unwrap_or_default())
            }
            _ => {
                let base = slug(&f.name);
                let mut id = base.clone();
                let mut n = 2;
                while !used.insert(id.to_lowercase()) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                (id, Map::new())
            }
        };
        obj.insert("id".into(), Value::from(id));
        obj.insert("name".into(), Value::from(f.name.trim()));
        obj.insert("paths".into(), Value::from(clean_paths(&f.paths)));
        if f.older_than_days > 0 {
            obj.insert("olderThanDays".into(), Value::from(f.older_than_days));
        } else {
            obj.remove("olderThanDays");
        }
        if f.enabled {
            obj.remove("enabled");
        } else {
            obj.insert("enabled".into(), Value::from(false));
        }
        out.push(Value::Object(obj));
    }
    map.insert("rules".into(), Value::Array(out));
    write_atomic(path, &Value::Object(map)).map_err(|e| vec![format!("Could not save rules.json: {e}")])
}

/// Creates an empty rules file (for "Open rules.json") unless one exists.
pub fn ensure_file(path: &Path) -> io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    write_atomic(path, &serde_json::json!({ "rules": [] }))
}

fn write_atomic(path: &Path, value: &Value) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(value).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}
