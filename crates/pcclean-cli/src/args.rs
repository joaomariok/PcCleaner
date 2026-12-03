//! Command-line flags (the script's parameters in kebab-case, plus --preset, --json and --yes).

use pcclean_core::util::MAX_DAYS;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub apply: bool,
    pub downloads: bool,
    pub older_than_days: u32,
    pub shader_cache: bool,
    pub remove_previous_windows: bool,
    pub compact_wsl: bool,
    pub deep_clean: bool,
    pub recycle_older_than_days: u32,
    pub browser_cache: bool,
    pub app_cache: bool,
    pub thumbnails: bool,
    pub custom_folders: bool,
    pub no_elevate: bool,
    pub skip: Vec<String>,
    pub only: Vec<String>,
    pub preset: Option<String>,
    pub json: bool,
    pub yes: bool,
    pub help: bool,
    pub elevated_child: bool,
    pub original_sid: Option<String>,
}

pub const HELP: &str = "\
PcClean CLI - targeted, safe disk cleanup for Windows.

Runs as a DRY RUN by default: measures every category and prints what it WOULD free.
Nothing is deleted unless you pass --apply.

Usage: pcclean-cli [options]

  --apply                       Actually delete (default: dry run).
  --preset quick|standard|deep  quick: no admin steps, no DISM (no UAC prompt).
                                standard: the default categories.
                                deep: standard + --deep-clean + --shader-cache + --browser-cache
                                + --app-cache + --thumbnails.
  --browser-cache               Opt-in: Chrome, Edge, Brave and Firefox caches (never cookies or logins).
  --app-cache                   Opt-in: Discord, Slack and Teams caches.
  --thumbnails                  Opt-in: the Windows thumbnail cache.
  --custom-folders              Opt-in: your custom folders from rules.json (deleted permanently).
                                A browser or app that is running is skipped.
  --downloads                   Opt-in: move Downloads files older than --older-than-days to the Recycle Bin.
  --older-than-days N           Age threshold for --downloads (1-3650, default 90).
  --shader-cache                Opt-in: clear NVIDIA/AMD/Intel/DirectX shader caches.
  --remove-previous-windows     Opt-in: remove Windows.old etc. through Disk Cleanup (asks first).
  --compact-wsl                 Opt-in: shut down WSL and compact its virtual disks (asks first).
  --deep-clean                  uv cache clean instead of prune; Cargo registry cache too.
  --recycle-older-than-days N   Recycle Bin: only items deleted more than N days ago (0 = all, default).
  --yes                         Answer YES to the confirmations of --compact-wsl / --remove-previous-windows.
  --no-elevate                  Do not ask for administrator rights; admin-only categories are skipped.
  --skip A,B                    Steps not to run. Cannot be combined with --only.
  --only A,B                    Run only these steps.
  --json                        Print the result as JSON instead of the table. Never asks for
                                administrator rights: run it from an elevated terminal for admin rows.
  --help                        Show this help.

Step names: Temp, Dumps, WindowsUpdate, DeliveryOptimization, Npm, Pnpm, Pip, Yarn, Bun, Go, Conda, Cargo,
NuGet, VSCode, Ipch, Scoop, Uv, CapCut, BrowserCache, AppCache, Thumbnails, CustomFolders, Downloads,
ShaderCache, PreviousWindows, Wsl, Dism, RecycleBin, Report.
Rules: %LOCALAPPDATA%\\PcClean\\rules.json (custom folders; replace or switch off a built-in rule by id).
Logs: %LOCALAPPDATA%\\PcClean\\logs (the last 20 are kept).";

fn number(flag: &str, value: Option<String>, min: u32, max: u32) -> Result<u32, String> {
    let v = value.ok_or_else(|| format!("{flag} needs a number"))?;
    let n: u32 = v
        .trim()
        .parse()
        .map_err(|_| format!("{flag}: '{v}' is not a number"))?;
    if !(min..=max).contains(&n) {
        return Err(format!("{flag} must be between {min} and {max}"));
    }
    Ok(n)
}

pub fn parse(raw: &[String]) -> Result<Cli, String> {
    let mut cli = Cli {
        older_than_days: 90,
        ..Cli::default()
    };
    let mut it = raw.iter().cloned();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| it.next());
        match flag.to_ascii_lowercase().as_str() {
            "--apply" => cli.apply = true,
            "--downloads" => cli.downloads = true,
            "--older-than-days" => cli.older_than_days = number(&flag, value(), 1, MAX_DAYS)?,
            "--shader-cache" => cli.shader_cache = true,
            "--remove-previous-windows" => cli.remove_previous_windows = true,
            "--compact-wsl" => cli.compact_wsl = true,
            "--deep-clean" => cli.deep_clean = true,
            "--browser-cache" => cli.browser_cache = true,
            "--app-cache" => cli.app_cache = true,
            "--thumbnails" => cli.thumbnails = true,
            "--custom-folders" => cli.custom_folders = true,
            "--recycle-older-than-days" => cli.recycle_older_than_days = number(&flag, value(), 0, MAX_DAYS)?,
            "--no-elevate" => cli.no_elevate = true,
            "--skip" => cli.skip.push(value().ok_or("--skip needs step names")?),
            "--only" => cli.only.push(value().ok_or("--only needs step names")?),
            "--preset" => cli.preset = Some(value().ok_or("--preset needs quick, standard or deep")?),
            "--json" => cli.json = true,
            "--yes" => cli.yes = true,
            "--help" | "-h" | "/?" => cli.help = true,
            "--elevated-child" => cli.elevated_child = true,
            "--original-sid" => cli.original_sid = Some(value().ok_or("--original-sid needs a value")?),
            _ => return Err(format!("Unknown option '{arg}'. Use --help for the list.")),
        }
    }
    Ok(cli)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Cli, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn defaults_are_a_dry_run() {
        let c = p(&[]).unwrap();
        assert!(!c.apply && !c.downloads && !c.json);
        assert_eq!(c.older_than_days, 90);
        assert_eq!(c.recycle_older_than_days, 0);
    }

    #[test]
    fn parses_flags_and_values() {
        let c = p(&[
            "--apply",
            "--downloads",
            "--older-than-days",
            "120",
            "--recycle-older-than-days=7",
            "--skip",
            "Dism,Wsl",
            "--skip=Npm",
            "--preset",
            "deep",
            "--yes",
            "--json",
        ])
        .unwrap();
        assert!(c.apply && c.downloads && c.yes && c.json);
        assert_eq!(c.older_than_days, 120);
        assert_eq!(c.recycle_older_than_days, 7);
        assert_eq!(c.skip, vec!["Dism,Wsl", "Npm"]);
        assert_eq!(c.preset.as_deref(), Some("deep"));
    }

    #[test]
    fn parses_the_rule_step_opt_ins() {
        let c = p(&[
            "--browser-cache",
            "--APP-CACHE",
            "--thumbnails",
            "--custom-folders",
        ])
        .unwrap();
        assert!(c.browser_cache && c.app_cache && c.thumbnails && c.custom_folders);
        let d = p(&[]).unwrap();
        assert!(!d.browser_cache && !d.app_cache && !d.thumbnails && !d.custom_folders);
    }

    #[test]
    fn help_names_every_step() {
        for s in pcclean_core::steps::STEP_NAMES {
            assert!(HELP.contains(s), "--help misses {s}");
        }
    }

    #[test]
    fn readme_documents_every_step_and_flag() {
        const README: &str = include_str!("../../../README.md");
        for s in pcclean_core::steps::STEP_NAMES {
            assert!(README.contains(&format!("`{s}`")), "README misses step {s}");
        }
        let flags: Vec<&str> = HELP
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|w| w.starts_with("--") && w.len() > 2)
            .collect();
        assert!(flags.len() > 15, "{flags:?}");
        for f in flags {
            assert!(README.contains(f), "README misses {f}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(p(&["--older-than-days", "0"]).is_err());
        assert!(p(&["--older-than-days", "3651"]).is_err());
        assert!(p(&["--older-than-days", "abc"]).is_err());
        assert!(p(&["--older-than-days"]).is_err());
        assert!(p(&["--recycle-older-than-days", "-1"]).is_err());
        assert!(p(&["--Apply-now"]).is_err());
        assert!(p(&["-Apply"]).is_err());
    }

    #[test]
    fn elevated_hand_off_flags_round_trip() {
        let c = p(&["--apply", "--elevated-child", "--original-sid", "S-1-5-21-1"]).unwrap();
        assert!(c.elevated_child);
        assert_eq!(c.original_sid.as_deref(), Some("S-1-5-21-1"));
    }
}
