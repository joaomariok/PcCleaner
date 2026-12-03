//! CapCut old app versions, with the script's strict guards: anything unusual means skip.

use std::fs;
use std::path::{Path, PathBuf};

use crate::ctx::Ctx;
use crate::fsops::{is_dir_attr, path_bytes, remove_directory_tree};
use crate::report::{Mode, Report, RowSpec};
use crate::util::{contains_standalone_version, is_version_name, version_key};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CapCutPlan {
    Skip(String),
    Remove { current: String, old: Vec<PathBuf> },
}

/// Reads a text file the way PowerShell's Get-Content -Raw does for the common encodings.
fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16(&units).ok();
    }
    let rest = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    String::from_utf8(rest.to_vec()).ok()
}

pub(crate) fn plan(root: &Path) -> CapCutPlan {
    let skip = |s: &str| CapCutPlan::Skip(s.to_string());
    if !root.exists() {
        return skip("not installed");
    }
    let xml_path = root.join("ProductInfo.xml");
    if !xml_path.exists() {
        return skip("skipped: ProductInfo.xml missing");
    }
    let Some(text) = read_text(&xml_path).filter(|t| roxmltree::Document::parse(t).is_ok()) else {
        return skip("skipped: ProductInfo.xml unreadable");
    };
    let mut versions: Vec<(String, PathBuf)> = fs::read_dir(root)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.metadata().map(|m| is_dir_attr(&m)).unwrap_or(false))
                .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                .filter(|(n, _)| is_version_name(n))
                .collect()
        })
        .unwrap_or_default();
    if versions.len() < 2 {
        return skip("nothing to remove");
    }
    let named: Vec<&String> = versions
        .iter()
        .map(|(n, _)| n)
        .filter(|n| contains_standalone_version(&text, n))
        .collect();
    if named.len() != 1 {
        return CapCutPlan::Skip(format!(
            "skipped: ProductInfo.xml names {} installed versions (expected 1)",
            named.len()
        ));
    }
    let current = named[0].clone();
    versions.sort_by_key(|v| std::cmp::Reverse(version_key(&v.0)));
    if versions[0].0 != current {
        return skip("skipped: current version is not the newest folder");
    }
    let old = versions
        .into_iter()
        .filter(|(n, _)| *n != current)
        .map(|(_, p)| p)
        .collect();
    CapCutPlan::Remove { current, old }
}

pub fn capcut(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "CapCut old versions";
    ctx.ui.step("CapCut old app versions");
    let row = || RowSpec::new(NAME, Mode::Default);
    let Some(root) = ctx.env_path("LOCALAPPDATA").map(|l| l.join(r"CapCut\Apps")) else {
        report.add(ctx, "CapCut", row().note("not installed"));
        return;
    };
    let (current, old) = match plan(&root) {
        CapCutPlan::Skip(reason) => {
            report.add(ctx, "CapCut", row().note(&reason));
            return;
        }
        CapCutPlan::Remove { current, old } => (current, old),
    };
    let found: u64 = old.iter().map(|o| path_bytes(ctx, std::slice::from_ref(o))).sum();
    let note = format!("keeps {current}; removes {} old", old.len());
    if !ctx.apply() {
        report.add(ctx, "CapCut", row().found(Some(found)).note(&note));
        return;
    }
    if ctx.process_running(&["CapCut*"]) {
        report.add(
            ctx,
            "CapCut",
            row()
                .found(Some(found))
                .freed(Some(0))
                .note("skipped: CapCut is running")
                .running("CapCut"),
        );
        return;
    }
    let freed: i64 = old.iter().map(|o| remove_directory_tree(ctx, o, "CapCut")).sum();
    report.add(
        ctx,
        "CapCut",
        row().found(Some(found)).freed(Some(freed)).note(&note),
    );
}
