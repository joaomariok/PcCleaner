//! Developer caches: package managers, Cargo, NuGet, VS Code, C++ IntelliSense, scoop, uv.

use std::fs;
use std::path::{Path, PathBuf};

use super::FileCategory;
use crate::ctx::Ctx;
use crate::fsops::{is_dir_attr, is_reparse, path_bytes, remove_tree_safe};
use crate::report::{Mode, Report, RowSpec};
use crate::tools::{ToolCache, run_tool_cache, tool_path};

pub fn npm(ctx: &Ctx, report: &mut Report) {
    run_tool_cache(
        ctx,
        report,
        &ToolCache {
            name: "npm cache",
            step: "Npm",
            exe_names: &["npm.cmd", "npm.exe"],
            dir_args: &["config", "get", "cache"],
            clean_args: &[&["cache", "clean", "--force"]],
            note: "",
            measure_subdir: Some("_cacache"),
        },
    );
}

pub fn pnpm(ctx: &Ctx, report: &mut Report) {
    run_tool_cache(
        ctx,
        report,
        &ToolCache {
            name: "pnpm store",
            step: "Pnpm",
            exe_names: &["pnpm.cmd", "pnpm.exe"],
            dir_args: &["store", "path"],
            clean_args: &[&["store", "prune"]],
            note: "prune removes only unreferenced packages",
            measure_subdir: None,
        },
    );
}

pub fn pip(ctx: &Ctx, report: &mut Report) {
    run_tool_cache(
        ctx,
        report,
        &ToolCache {
            name: "pip cache",
            step: "Pip",
            exe_names: &["pip.exe", "pip3.exe"],
            dir_args: &["cache", "dir"],
            clean_args: &[&["cache", "purge"]],
            note: "",
            measure_subdir: None,
        },
    );
}

pub fn yarn(ctx: &Ctx, report: &mut Report) {
    run_tool_cache(
        ctx,
        report,
        &ToolCache {
            name: "yarn cache",
            step: "Yarn",
            exe_names: &["yarn.cmd", "yarn.exe"],
            dir_args: &["cache", "dir"],
            clean_args: &[&["cache", "clean"]],
            note: "yarn 1; yarn 2+ caches per project",
            measure_subdir: None,
        },
    );
}

pub fn bun(ctx: &Ctx, report: &mut Report) {
    run_tool_cache(
        ctx,
        report,
        &ToolCache {
            name: "bun cache",
            step: "Bun",
            exe_names: &["bun.exe"],
            dir_args: &["pm", "cache"],
            clean_args: &[&["pm", "cache", "rm"]],
            note: "",
            measure_subdir: None,
        },
    );
}

pub fn go(ctx: &Ctx, report: &mut Report) {
    run_tool_cache(
        ctx,
        report,
        &ToolCache {
            name: "Go build cache",
            step: "Go",
            exe_names: &["go.exe"],
            dir_args: &["env", "GOCACHE"],
            clean_args: &[&["clean", "-cache"]],
            note: "module cache kept",
            measure_subdir: None,
        },
    );
}

pub fn uv(ctx: &Ctx, report: &mut Report) {
    let deep = ctx.opts.deep_clean;
    let clean: &[&str] = if deep {
        &["cache", "clean"]
    } else {
        &["cache", "prune"]
    };
    run_tool_cache(
        ctx,
        report,
        &ToolCache {
            name: if deep {
                "uv cache (clean)"
            } else {
                "uv cache (prune)"
            },
            step: "Uv",
            exe_names: &["uv.exe"],
            dir_args: &["cache", "dir"],
            clean_args: &[clean],
            note: if deep {
                ""
            } else {
                "prune keeps entries still in use"
            },
            measure_subdir: None,
        },
    );
}

// ---- conda -----------------------------------------------------------------------------------------

fn find_conda(ctx: &Ctx) -> Option<PathBuf> {
    if let Some(c) = ctx.find_tool(&["conda.exe", "conda.bat"]) {
        return Some(c);
    }
    let mut candidates: Vec<PathBuf> = ctx.env_path("CONDA_EXE").into_iter().collect();
    if let Some(home) = ctx.home() {
        for b in ["miniforge3", "mambaforge", "miniconda3", "anaconda3"] {
            candidates.push(home.join(b).join(r"Scripts\conda.exe"));
        }
    }
    candidates.into_iter().find(|p| p.exists())
}

/// Bytes `conda clean --all` would remove, from conda's own JSON dry run; `None` if unreadable.
pub(crate) fn conda_reclaimable_from_json(ctx: &Ctx, text: &str) -> Option<u64> {
    let start = text.find('{')?;
    let json: serde_json::Value = serde_json::from_str(&text[start..]).ok()?;
    let mut sum = 0u64;
    for (_, v) in json.as_object()? {
        let Some(obj) = v.as_object() else { continue };
        if let Some(total) = obj.get("total_size") {
            sum += total
                .as_u64()
                .or_else(|| total.as_f64().map(|f| f as u64))
                .unwrap_or(0);
        } else if let Some(files) = obj.get("files").and_then(|f| f.as_array()) {
            let paths: Vec<PathBuf> = files
                .iter()
                .filter_map(|f| f.as_str())
                .map(PathBuf::from)
                .collect();
            sum += path_bytes(ctx, &paths);
        }
    }
    Some(sum)
}

pub fn conda(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "conda packages";
    ctx.ui.step(NAME);
    let row = || RowSpec::new(NAME, Mode::Default);
    let Some(exe) = find_conda(ctx) else {
        report.add(ctx, "Conda", row().note("tool not installed"));
        return;
    };
    let pkgs = exe
        .parent()
        .and_then(Path::parent)
        .map(|p| p.join("pkgs"))
        .unwrap_or_default();
    let pkgs = [pkgs];
    let out = ctx.query(&exe, &["clean", "--all", "--dry-run", "--json"], "conda");
    let parsed = if out.code == 0 {
        conda_reclaimable_from_json(ctx, &out.stdout.join("\n"))
    } else {
        None
    };
    let (found, note) = match parsed {
        Some(f) => (f, "unused packages, archives, index cache; environments kept"),
        None => (
            path_bytes(ctx, &pkgs),
            "found = whole pkgs folder (conda dry run unreadable)",
        ),
    };
    if !ctx.apply() {
        report.add(ctx, "Conda", row().found(Some(found)).note(note));
        return;
    }
    let before = path_bytes(ctx, &pkgs) as i64;
    let r = ctx.run_change(&exe, &["clean", "--all", "--yes"], "conda");
    let freed = before - path_bytes(ctx, &pkgs) as i64;
    let note = if r.code != 0 {
        "conda reported an error, see log"
    } else {
        note
    };
    report.add(
        ctx,
        "Conda",
        row().found(Some(found)).freed(Some(freed)).note(note),
    );
}

// ---- Cargo -----------------------------------------------------------------------------------------

pub(crate) fn cargo_home(ctx: &Ctx) -> Option<PathBuf> {
    ctx.env_path("CARGO_HOME")
        .or_else(|| ctx.home().map(|h| h.join(".cargo")))
}

pub fn cargo(ctx: &Ctx, report: &mut Report) {
    let deep = ctx.opts.deep_clean;
    let name = if deep {
        "Cargo registry src + cache"
    } else {
        "Cargo registry src"
    };
    ctx.ui.step(name);
    let note = if deep {
        "crates re-downloaded on next build"
    } else {
        r"unpacked again from registry\cache on next build"
    };
    let row = || RowSpec::new(name, Mode::Default);
    let Some(home) = cargo_home(ctx).filter(|h| h.join("registry").exists()) else {
        report.add(ctx, "Cargo", row().note("not installed"));
        return;
    };
    let mut dirs = vec![home.join(r"registry\src")];
    if deep {
        dirs.push(home.join(r"registry\cache"));
    }
    let found = path_bytes(ctx, &dirs);
    if !ctx.apply() {
        report.add(ctx, "Cargo", row().found(Some(found)).note(note));
        return;
    }
    if ctx.process_running(&["cargo", "rustc"]) {
        report.add(
            ctx,
            "Cargo",
            row()
                .found(Some(found))
                .freed(Some(0))
                .note("skipped: cargo/rustc is running")
                .running("cargo/rustc"),
        );
        return;
    }
    let mut skipped = 0u32;
    for d in dirs.iter().filter(|d| d.exists()) {
        let Ok(children) = fs::read_dir(d) else { continue };
        for child in children.flatten() {
            let p = child.path();
            match remove_tree_safe(ctx, &p) {
                Ok(()) => ctx.log(&format!("DELDIR [Cargo] {}", p.display())),
                Err(e) => {
                    skipped += 1;
                    ctx.log(&format!("SKIP [Cargo] {} : {e}", p.display()));
                }
            }
        }
    }
    let freed = found as i64 - path_bytes(ctx, &dirs) as i64;
    report.add(
        ctx,
        "Cargo",
        row()
            .found(Some(found))
            .freed(Some(freed))
            .skipped(Some(skipped))
            .note(note),
    );
}

// ---- NuGet -----------------------------------------------------------------------------------------

pub fn nuget(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "NuGet http-cache + temp";
    ctx.ui.step(NAME);
    let row = || RowSpec::new(NAME, Mode::Default);
    let Some(dotnet) = ctx.find_tool(&["dotnet.exe"]) else {
        report.add(ctx, "NuGet", row().note("dotnet not installed"));
        return;
    };
    let locals = ["http-cache", "temp"];
    let dirs: Vec<PathBuf> = locals
        .iter()
        .filter_map(|loc| tool_path(ctx, &dotnet, &["nuget", "locals", loc, "--list"], "NuGet"))
        .collect();
    let found = path_bytes(ctx, &dirs);
    if !ctx.apply() {
        report.add(
            ctx,
            "NuGet",
            row().found(Some(found)).note("global-packages kept"),
        );
        return;
    }
    for loc in locals {
        ctx.run_change(&dotnet, &["nuget", "locals", loc, "--clear"], "NuGet");
    }
    let freed = found as i64 - path_bytes(ctx, &dirs) as i64;
    report.add(
        ctx,
        "NuGet",
        row()
            .found(Some(found))
            .freed(Some(freed))
            .note("global-packages kept"),
    );
}

// ---- VS Code / IntelliSense --------------------------------------------------------------------------

pub fn vscode(ctx: &Ctx, report: &mut Report) {
    let paths: Vec<PathBuf> = ctx
        .env_path("APPDATA")
        .map(|a| a.join(r"Code\CachedExtensionVSIXs"))
        .into_iter()
        .collect();
    FileCategory::new("VS Code CachedExtensionVSIXs", "VSCode", paths).run(ctx, report);
}

pub fn ipch(ctx: &Ctx, report: &mut Report) {
    let paths: Vec<PathBuf> = ctx
        .env_path("LOCALAPPDATA")
        .map(|l| l.join(r"Microsoft\vscode-cpptools\ipch"))
        .into_iter()
        .collect();
    let mut c = FileCategory::new("C++ IntelliSense ipch (>14 days)", "Ipch", paths);
    c.days = 14;
    c.filter = "*.ipch";
    c.run(ctx, report);
}

// ---- scoop -----------------------------------------------------------------------------------------

/// Download cache plus every app version folder that `current` does not point to.
pub(crate) fn scoop_reclaimable(ctx: &Ctx, root: &Path) -> u64 {
    let mut sum = path_bytes(ctx, &[root.join("cache")]);
    let Ok(apps) = fs::read_dir(root.join("apps")) else {
        return sum;
    };
    for app in apps.flatten() {
        let Ok(md) = app.metadata() else { continue };
        if !is_dir_attr(&md) {
            continue;
        }
        let current = app.path().join("current");
        let Ok(cur_md) = fs::symlink_metadata(&current) else {
            continue;
        };
        if !is_reparse(&cur_md) {
            continue;
        }
        let Ok(target) = fs::read_link(&current) else {
            continue;
        };
        let Some(leaf) = target.file_name().map(|l| l.to_string_lossy().to_lowercase()) else {
            continue;
        };
        let Ok(versions) = fs::read_dir(app.path()) else {
            continue;
        };
        for v in versions.flatten() {
            let Ok(vmd) = v.metadata() else { continue };
            if !is_dir_attr(&vmd) {
                continue;
            }
            let vname = v.file_name().to_string_lossy().to_lowercase();
            if vname != "current" && vname != leaf {
                sum += path_bytes(ctx, &[v.path()]);
            }
        }
    }
    sum
}

pub fn scoop(ctx: &Ctx, report: &mut Report) {
    const NAME: &str = "scoop old versions + cache";
    const NOTE: &str = "found = whole cache + old versions; only outdated downloads are removed";
    ctx.ui.step(NAME);
    let row = || RowSpec::new(NAME, Mode::Default);
    let Some(exe) = ctx.find_tool(&["scoop.cmd"]) else {
        report.add(ctx, "Scoop", row().note("scoop not installed"));
        return;
    };
    let Some(root) = ctx
        .env_path("SCOOP")
        .or_else(|| ctx.home().map(|h| h.join("scoop")))
    else {
        report.add(ctx, "Scoop", row().note("scoop folder not found"));
        return;
    };
    let found = scoop_reclaimable(ctx, &root);
    if !ctx.apply() {
        report.add(ctx, "Scoop", row().found(Some(found)).note(NOTE));
        return;
    }
    let r = ctx.run_change(&exe, &["cleanup", "--all", "--cache"], "scoop");
    let freed = found as i64 - scoop_reclaimable(ctx, &root) as i64;
    let note = if r.code != 0 {
        "scoop reported an error, see log"
    } else {
        NOTE
    };
    report.add(
        ctx,
        "Scoop",
        row().found(Some(found)).freed(Some(freed)).note(note),
    );
}
