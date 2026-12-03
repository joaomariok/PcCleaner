//! Walker and delete helpers: links are never followed, ages use the newer timestamp, locked files
//! are skipped and counted.

use std::fs::{self, File, FileTimes, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::time::{Duration, SystemTime};

use crate::ctx::{Ctx, Options};
use crate::fsops::{list_files, remove_empty_dirs, remove_file_list, remove_tree_safe};
use crate::log::MemLog;
use crate::testing::{FakeSys, TestUi, junction, write_file};

fn with_ctx<T>(sys: &FakeSys, apply: bool, f: impl FnOnce(&Ctx) -> T) -> T {
    let opts = Options {
        apply,
        ..Options::default()
    };
    let log = MemLog::default();
    let ui = TestUi::default();
    let ctx = Ctx::new(sys, &opts, &log, &ui);
    f(&ctx)
}

#[test]
fn walker_skips_and_counts_links_without_entering_them() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let outside = t.path().join("outside");
    write_file(&outside.join("big.bin"), 5000, 30);
    let root = t.path().join("scan");
    write_file(&root.join("a.txt"), 100, 30);
    junction(&root.join("link"), &outside);
    let list = with_ctx(&sys, false, |ctx| {
        list_files(ctx, std::slice::from_ref(&root), 0, "*")
    });
    assert_eq!(list.files.len(), 1);
    assert_eq!(list.bytes(), 100);
    assert_eq!(list.reparse_skipped, 1);
}

#[test]
fn age_is_the_newer_of_creation_and_last_write() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let root = t.path().join("scan");
    // Extracted from an archive: old last-write time, but created just now -> not old.
    let fresh = root.join("extracted.txt");
    write_file(&fresh, 10, 0);
    let old = SystemTime::now() - Duration::from_secs(30 * 86_400);
    File::options()
        .write(true)
        .open(&fresh)
        .unwrap()
        .set_times(FileTimes::new().set_modified(old))
        .unwrap();
    // Created long ago but written yesterday -> not old.
    let touched = root.join("touched.txt");
    write_file(&touched, 10, 30);
    let yesterday = SystemTime::now() - Duration::from_secs(86_400);
    File::options()
        .write(true)
        .open(&touched)
        .unwrap()
        .set_times(FileTimes::new().set_modified(yesterday))
        .unwrap();
    // Both old -> old.
    write_file(&root.join("old.txt"), 10, 30);
    let list = with_ctx(&sys, false, |ctx| {
        list_files(ctx, std::slice::from_ref(&root), 7, "*")
    });
    let names: Vec<_> = list
        .files
        .iter()
        .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["old.txt"]);
}

#[test]
fn filter_and_file_roots_are_honoured() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let root = t.path().join("ipch");
    write_file(&root.join("x.ipch"), 10, 30);
    write_file(&root.join("x.txt"), 10, 30);
    let single = t.path().join("MEMORY.DMP");
    write_file(&single, 7, 0);
    let list = with_ctx(&sys, false, |ctx| {
        list_files(
            ctx,
            &[root.clone(), single.clone(), t.path().join("missing")],
            0,
            "*.ipch",
        )
    });
    assert_eq!(list.files.len(), 1);
    let all = with_ctx(&sys, false, |ctx| {
        list_files(ctx, std::slice::from_ref(&single), 0, "*")
    });
    assert_eq!(all.bytes(), 7);
}

#[test]
fn locked_and_read_only_files() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let root = t.path().join("scan");
    write_file(&root.join("locked.txt"), 10, 30);
    write_file(&root.join("ro.txt"), 20, 30);
    let mut perm = fs::metadata(root.join("ro.txt")).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(root.join("ro.txt"), perm).unwrap();
    let _hold = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join("locked.txt"))
        .unwrap();
    let r = with_ctx(&sys, true, |ctx| {
        let list = list_files(ctx, std::slice::from_ref(&root), 0, "*");
        remove_file_list(ctx, &list.files, "test")
    });
    assert_eq!(r.skipped, 1, "locked file is skipped and counted");
    assert_eq!(r.freed, 20, "read-only file is deleted");
    assert!(root.join("locked.txt").exists());
    assert!(!root.join("ro.txt").exists());
}

#[test]
fn tree_delete_removes_links_but_not_their_targets() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let target = t.path().join("precious");
    write_file(&target.join("keep.txt"), 10, 0);
    let tree = t.path().join("tree");
    write_file(&tree.join(r"sub\a.txt"), 10, 0);
    junction(&tree.join(r"sub\link"), &target);
    with_ctx(&sys, true, |ctx| remove_tree_safe(ctx, &tree)).unwrap();
    assert!(!tree.exists());
    assert!(target.join("keep.txt").exists(), "junction target must survive");
}

#[test]
fn empty_dirs_removed_bottom_up_root_kept_links_untouched() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let root = t.path().join("Temp");
    fs::create_dir_all(root.join(r"a\b\c")).unwrap();
    write_file(&root.join(r"full\f.txt"), 1, 0);
    let target = t.path().join("target");
    fs::create_dir_all(&target).unwrap();
    junction(&root.join("link"), &target);
    with_ctx(&sys, true, |ctx| remove_empty_dirs(ctx, &root, 0));
    assert!(root.exists());
    assert!(!root.join("a").exists());
    assert!(root.join("full").exists());
    assert!(
        root.join("link").exists(),
        "link folders are neither entered nor removed"
    );
    assert!(target.exists());
}

#[test]
fn dry_run_ctx_refuses_every_change() {
    let t = tempfile::tempdir().unwrap();
    let sys = FakeSys::new(t.path());
    let f = t.path().join("x.txt");
    write_file(&f, 1, 0);
    let blocked = with_ctx(&sys, false, |ctx| {
        assert!(ctx.delete_file(&f).is_err());
        assert!(ctx.delete_dir(t.path()).is_err());
        assert_ne!(ctx.recycle(&f), 0);
        assert!(ctx.stop_service("bits").is_err());
        ctx.start_service("bits");
        assert_ne!(ctx.run_change(std::path::Path::new("x.exe"), &[], "t").code, 0);
        ctx.blocked_changes()
    });
    assert_eq!(blocked, 6);
    assert!(f.exists());
    assert!(sys.change_log().is_empty());
}
