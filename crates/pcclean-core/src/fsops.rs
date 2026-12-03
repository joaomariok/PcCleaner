//! File listing and deletion helpers (the script's Get-FileList, Remove-FileList, Remove-EmptyDirs,
//! Remove-TreeSafe). Listing never follows links; deletion removes links without entering them.

use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::ctx::Ctx;
use crate::report::file_age;
use crate::util::wildcard_match;

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

pub fn is_reparse(md: &fs::Metadata) -> bool {
    md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub fn is_dir_attr(md: &fs::Metadata) -> bool {
    md.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0
}

#[derive(Clone, Debug)]
pub struct FileItem {
    pub path: PathBuf,
    pub len: u64,
    pub age: SystemTime,
}

#[derive(Clone, Debug, Default)]
pub struct FileList {
    pub files: Vec<FileItem>,
    /// Links, junctions and cloud placeholders that were skipped (never entered, never listed).
    pub reparse_skipped: usize,
}

impl FileList {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.len).sum()
    }
}

/// Recursive listing of files under `paths` that are older than `older_than_days` (0 = any age) and
/// whose name matches `filter`. A root that is a file is checked on its own. Entries with the
/// reparse-point attribute are skipped and counted; the roots themselves are entered as given.
pub fn list_files(ctx: &Ctx, paths: &[PathBuf], older_than_days: u32, filter: &str) -> FileList {
    let cutoff = ctx.cutoff(older_than_days);
    let old_enough = |age: SystemTime| cutoff.is_none_or(|c| age < c);
    let mut out = FileList::default();
    for root in paths {
        let Ok(md) = fs::metadata(root) else { continue };
        if !md.is_dir() {
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if old_enough(file_age(&md)) && wildcard_match(filter, &name) {
                out.files.push(FileItem {
                    path: root.clone(),
                    len: md.len(),
                    age: file_age(&md),
                });
            }
            continue;
        }
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(_) => {
                    ctx.log(&format!("NOACCESS {}", dir.display()));
                    continue;
                }
            };
            for entry in entries.flatten() {
                // DirEntry metadata on Windows comes from the directory listing and does not follow links.
                let Ok(md) = entry.metadata() else { continue };
                if is_reparse(&md) {
                    out.reparse_skipped += 1;
                    continue;
                }
                if is_dir_attr(&md) {
                    stack.push(entry.path());
                } else {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let age = file_age(&md);
                    if old_enough(age) && wildcard_match(filter, &name) {
                        out.files.push(FileItem {
                            path: entry.path(),
                            len: md.len(),
                            age,
                        });
                    }
                }
            }
        }
    }
    out
}

/// Total size of all files under `paths` (links not followed).
pub fn path_bytes(ctx: &Ctx, paths: &[PathBuf]) -> u64 {
    list_files(ctx, paths, 0, "*").bytes()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub freed: u64,
    pub skipped: u32,
}

/// Deletes each file; files that cannot be deleted (locked, access denied) are counted and logged.
/// Stops early if the user cancels.
pub fn remove_file_list(ctx: &Ctx, files: &[FileItem], category: &str) -> Removed {
    let mut r = Removed::default();
    for f in files {
        if ctx.ui.cancelled() {
            break;
        }
        match ctx.delete_file(&f.path) {
            Ok(()) => {
                r.freed += f.len;
                ctx.log(&format!("DEL  [{category}] {}", f.path.display()));
            }
            Err(e) => {
                r.skipped += 1;
                ctx.log(&format!("SKIP [{category}] {} : {e}", f.path.display()));
            }
        }
    }
    r
}

/// Bottom-up removal of empty subfolders of `root` (the root itself is kept). Link folders are
/// neither entered nor removed. With `older_than_days`, only folders last written before the cutoff.
pub fn remove_empty_dirs(ctx: &Ctx, root: &Path, older_than_days: u32) {
    if !root.is_dir() {
        return;
    }
    let cutoff = ctx.cutoff(older_than_days);
    let mut dirs: Vec<(PathBuf, SystemTime)> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(md) = entry.metadata() else { continue };
            if is_dir_attr(&md) && !is_reparse(&md) {
                dirs.push((entry.path(), md.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
                stack.push(entry.path());
            }
        }
    }
    dirs.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
    for (d, modified) in dirs {
        let old_enough = cutoff.is_none_or(|c| modified < c);
        let empty = fs::read_dir(&d).map(|mut e| e.next().is_none()).unwrap_or(false);
        if old_enough && empty {
            let _ = ctx.delete_dir(&d);
        }
    }
}

/// Depth-first delete of `path`. A junction or symlink is removed as a link and never entered, so its
/// target is untouched. Stops at the first error (like the script's Remove-TreeSafe).
pub fn remove_tree_safe(ctx: &Ctx, path: &Path) -> io::Result<()> {
    let md = fs::symlink_metadata(path)?;
    if !is_dir_attr(&md) {
        return ctx.delete_file(path);
    }
    if !is_reparse(&md) {
        for entry in fs::read_dir(path)? {
            remove_tree_safe(ctx, &entry?.path())?;
        }
    }
    ctx.delete_dir(path)
}

/// Removes a whole folder tree and returns the bytes that are gone (before minus after).
pub fn remove_directory_tree(ctx: &Ctx, path: &Path, category: &str) -> i64 {
    let paths = [path.to_path_buf()];
    let before = path_bytes(ctx, &paths) as i64;
    match remove_tree_safe(ctx, path) {
        Ok(()) => ctx.log(&format!("DELDIR [{category}] {}", path.display())),
        Err(e) => ctx.log(&format!("PARTIAL [{category}] {} : {e}", path.display())),
    }
    let after = if path.exists() {
        path_bytes(ctx, &paths) as i64
    } else {
        0
    };
    before - after
}
