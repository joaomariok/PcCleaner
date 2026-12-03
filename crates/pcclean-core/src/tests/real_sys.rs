//! The production delete code (WindowsSys), on a temp tree only: read-only files, locked files and
//! junctions behave as the script expects.

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;

use crate::ctx::{Ctx, Options};
use crate::fsops::{list_files, remove_empty_dirs, remove_file_list, remove_tree_safe};
use crate::log::MemLog;
use crate::sys_windows::WindowsSys;
use crate::testing::{TestUi, junction, write_file};

fn read_only(p: &std::path::Path) {
    let mut perm = fs::metadata(p).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(p, perm).unwrap();
}

#[test]
fn real_tree_delete_removes_read_only_files_and_links_but_not_link_targets() {
    let t = tempfile::tempdir().unwrap();
    let target = t.path().join("precious");
    write_file(&target.join("keep.txt"), 10, 0);
    let tree = t.path().join("tree");
    write_file(&tree.join(r"sub\ro.txt"), 10, 0);
    read_only(&tree.join(r"sub\ro.txt"));
    junction(&tree.join(r"sub\link"), &target);

    let opts = Options {
        apply: true,
        ..Options::default()
    };
    let (log, ui) = (MemLog::default(), TestUi::default());
    let ctx = Ctx::new(&WindowsSys, &opts, &log, &ui);
    remove_tree_safe(&ctx, &tree).unwrap();

    assert!(!tree.exists());
    assert!(target.join("keep.txt").exists(), "junction target must survive");
}

#[test]
fn real_file_list_delete_skips_locked_files_and_keeps_the_root() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("files");
    write_file(&dir.join("locked.txt"), 10, 30);
    write_file(&dir.join(r"deep\ro.txt"), 20, 30);
    read_only(&dir.join(r"deep\ro.txt"));
    let _hold = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join("locked.txt"))
        .unwrap();

    let opts = Options {
        apply: true,
        ..Options::default()
    };
    let (log, ui) = (MemLog::default(), TestUi::default());
    let ctx = Ctx::new(&WindowsSys, &opts, &log, &ui);
    let list = list_files(&ctx, std::slice::from_ref(&dir), 7, "*");
    let r = remove_file_list(&ctx, &list.files, "test");
    remove_empty_dirs(&ctx, &dir, 0);

    assert_eq!((r.freed, r.skipped), (20, 1));
    assert!(dir.join("locked.txt").exists());
    assert!(!dir.join("deep").exists(), "emptied folder removed");
    assert!(dir.exists(), "root kept");
    assert!(log.lines().iter().any(|l| l.starts_with("SKIP [test]")));
}

#[test]
fn real_sys_in_dry_run_deletes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("x.txt");
    write_file(&f, 10, 30);
    let opts = Options::default();
    let (log, ui) = (MemLog::default(), TestUi::default());
    let ctx = Ctx::new(&WindowsSys, &opts, &log, &ui);
    let list = list_files(&ctx, &[t.path().to_path_buf()], 0, "*");
    let r = remove_file_list(&ctx, &list.files, "test");
    assert_eq!((r.freed, r.skipped), (0, 1));
    assert!(f.exists());
    assert_eq!(ctx.blocked_changes(), 1);
}
