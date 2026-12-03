//! Recycle Bin contents: pairs each `$I` metadata file with its `$R` item.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::ctx::Ctx;
use crate::fsops::path_bytes;
use crate::sys::Drive;

/// Seconds between 1601-01-01 (FILETIME epoch) and 1970-01-01.
const FILETIME_UNIX_OFFSET_SECS: u64 = 11_644_473_600;

/// Deletion time from a `$I` file: int64 version (1 = Vista..8.1, 2 = Windows 10+), int64 original
/// size, int64 FILETIME of deletion. `None` if the data is not a known `$I` layout.
pub fn parse_deletion_time(bytes: &[u8]) -> Option<SystemTime> {
    if bytes.len() < 24 {
        return None;
    }
    let version = i64::from_le_bytes(bytes[0..8].try_into().ok()?);
    if version != 1 && version != 2 {
        return None;
    }
    let filetime = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
    let secs_since_1601 = filetime / 10_000_000;
    let nanos = (filetime % 10_000_000) * 100;
    let unix_secs = secs_since_1601.checked_sub(FILETIME_UNIX_OFFSET_SECS)?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(unix_secs, nanos as u32))
}

#[derive(Clone, Debug)]
pub struct BinItem {
    pub info: PathBuf,
    pub data: PathBuf,
    pub deleted: SystemTime,
    pub bytes: u64,
}

/// The current user's bin folder on a drive: NTFS keeps `$Recycle.Bin\<SID>`, FAT/exFAT keeps the
/// `$I`/`$R` files directly in `$Recycle.Bin`.
pub fn bin_folder(drive_root: &Path, sid: &str) -> Option<PathBuf> {
    let base = drive_root.join("$Recycle.Bin");
    let per_user = base.join(sid);
    if per_user.is_dir() {
        Some(per_user)
    } else if base.is_dir() {
        Some(base)
    } else {
        None
    }
}

/// Items deleted before `deleted_before` on the given drives.
pub fn list_items(ctx: &Ctx, drives: &[Drive], sid: &str, deleted_before: SystemTime) -> Vec<BinItem> {
    let mut items = Vec::new();
    for d in drives {
        let Some(bin) = bin_folder(&d.root, sid) else {
            continue;
        };
        let Ok(entries) = fs::read_dir(&bin) else { continue };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.metadata().map(|m| m.is_file()).unwrap_or(false))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            // Names can hold any Unicode after the prefix, so never slice them by byte offset blindly.
            .filter(|n| n.len() > 2 && n.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("$I")))
            .collect();
        names.sort();
        for name in names {
            let info = bin.join(&name);
            let Ok(bytes) = fs::read(&info) else { continue };
            let Some(deleted) = parse_deletion_time(&bytes) else {
                continue;
            };
            if deleted >= deleted_before {
                continue;
            }
            let data = bin.join(format!("$R{}", name.get(2..).unwrap_or_default()));
            let size = if data.exists() {
                path_bytes(ctx, std::slice::from_ref(&data))
            } else {
                0
            };
            items.push(BinItem {
                info,
                data,
                deleted,
                bytes: size,
            });
        }
    }
    items
}

/// Builds `$I` bytes (v2 layout) for tests.
#[cfg(test)]
pub fn make_info_bytes(version: i64, deleted: SystemTime, original_path: &str) -> Vec<u8> {
    let unix = deleted.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    let filetime =
        (unix.as_secs() + FILETIME_UNIX_OFFSET_SECS) * 10_000_000 + u64::from(unix.subsec_nanos()) / 100;
    let mut b = Vec::new();
    b.extend_from_slice(&version.to_le_bytes());
    b.extend_from_slice(&1234i64.to_le_bytes());
    b.extend_from_slice(&filetime.to_le_bytes());
    let wide: Vec<u16> = original_path.encode_utf16().chain(std::iter::once(0)).collect();
    if version == 2 {
        b.extend_from_slice(&(wide.len() as u32).to_le_bytes());
    }
    for w in wide {
        b.extend_from_slice(&w.to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v1_and_v2_deletion_times() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for v in [1, 2] {
            let parsed = parse_deletion_time(&make_info_bytes(v, t, r"C:\x.txt")).unwrap();
            assert_eq!(
                parsed.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs(),
                1_700_000_000
            );
        }
    }

    #[test]
    fn rejects_unknown_layouts() {
        let t = SystemTime::now();
        assert!(parse_deletion_time(&make_info_bytes(3, t, "x")).is_none());
        assert!(parse_deletion_time(&[0u8; 10]).is_none());
    }
}
