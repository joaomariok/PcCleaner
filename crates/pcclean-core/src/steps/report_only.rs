//! Report-only items: measured and shown with where to manage them, never deleted.

use std::fs;
use std::path::PathBuf;

use super::caches::cargo_home;
use crate::ctx::Ctx;
use crate::fsops::path_bytes;
use crate::report::{Mode, Report, RowSpec};

/// `1.2GB (45%)` style sizes from `docker system df` (decimal units); `None` if not recognised.
pub(crate) fn parse_docker_size(text: &str) -> Option<u64> {
    let t = text.trim_start();
    let num_len = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').count();
    if num_len == 0 {
        return None;
    }
    let value: f64 = t[..num_len].parse().ok()?;
    // Unit pattern `[kKMGT]?B`, as in the script.
    let mut chars = t[num_len..].trim_start().chars();
    let mult = match chars.next()? {
        'B' => return Some(value as u64),
        'k' | 'K' => 1e3,
        'M' => 1e6,
        'G' => 1e9,
        'T' => 1e12,
        _ => return None,
    };
    (chars.next() == Some('B')).then_some((value * mult) as u64)
}

pub fn report_only(ctx: &Ctx, report: &mut Report) {
    ctx.ui.step("Report-only items");
    let local = ctx.env_path("LOCALAPPDATA");
    let home = ctx.home();
    let l = |rel: &str| local.as_ref().map(|b| b.join(rel));
    let h = |rel: &str| home.as_ref().map(|b| b.join(rel));
    let chrome = l(r"Google\Chrome\User Data");
    let c = |rel: &str| chrome.as_ref().map(|b| b.join(rel));
    let spotify: Vec<Option<PathBuf>> = local
        .as_ref()
        .and_then(|lad| fs::read_dir(lad.join("Packages")).ok())
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .to_lowercase()
                        .starts_with("spotifyab.spotifymusic_")
                })
                .map(|e| Some(e.path().join("LocalCache")))
                .collect()
        })
        .unwrap_or_default();
    let items: Vec<(&str, Vec<Option<PathBuf>>, &str)> = vec![
        (
            "Claude-Data (desktop app VM)",
            vec![l("Claude-Data")],
            "Claude > Settings > This computer > System > Storage",
        ),
        (
            "Chrome on-device AI model",
            vec![c("OptGuideOnDeviceModel")],
            "Chrome's on-device AI setting",
        ),
        (
            "Chrome site storage",
            vec![c(r"Default\Service Worker"), c(r"Default\File System")],
            "Chrome > Settings > Privacy > Site settings",
        ),
        ("Spotify cache", spotify, "Spotify > Settings > Storage"),
        (
            "Playwright browsers",
            vec![l("ms-playwright")],
            "npx playwright uninstall",
        ),
        (
            "Puppeteer browsers",
            vec![h(r".cache\puppeteer")],
            "remove unused versions by hand",
        ),
        (
            "Codex runtimes",
            vec![h(r".cache\codex-runtimes")],
            "managed by Codex",
        ),
        ("Gradle", vec![h(".gradle")], "by hand when retiring projects"),
        (
            "Cargo home (all)",
            vec![cargo_home(ctx)],
            "registry src cleaned above; rest by hand",
        ),
        (
            "rustup toolchains",
            vec![h(".rustup")],
            "rustup toolchain list / uninstall",
        ),
        (
            "Hugging Face cache",
            vec![h(r".cache\huggingface")],
            "hf cache scan / delete",
        ),
        ("Ollama models", vec![h(r".ollama\models")], "ollama rm <model>"),
        (
            "LM Studio models",
            vec![h(".lmstudio"), h(r".cache\lm-studio")],
            "LM Studio > My Models",
        ),
    ];
    for (name, paths, hint) in items {
        let present: Vec<PathBuf> = paths.into_iter().flatten().filter(|p| p.exists()).collect();
        if present.is_empty() {
            continue;
        }
        let found = path_bytes(ctx, &present);
        report.add(
            ctx,
            "Report",
            RowSpec::new(name, Mode::Report)
                .found(Some(found))
                .note(hint)
                .folders(present),
        );
    }

    // Docker build cache lives inside the WSL disk, so pruning frees nothing on Windows until
    // --compact-wsl. Shown only when the Docker engine answers.
    if let Some(docker) = ctx.find_tool(&["docker.exe"]) {
        let r = ctx.query(
            &docker,
            &["system", "df", "--format", "{{.Type}}|{{.Reclaimable}}"],
            "Docker",
        );
        let line = r
            .stdout
            .iter()
            .find(|l| l.to_lowercase().starts_with("build cache|"));
        if let (0, Some(line)) = (r.code, line) {
            let size = line.split_once('|').and_then(|(_, s)| parse_docker_size(s));
            let spec = RowSpec::new("Docker build cache", Mode::Report)
                .found(size)
                .note("docker builder prune, then --compact-wsl");
            report.add(ctx, "Report", spec);
        }
    }
}
