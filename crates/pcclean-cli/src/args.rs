//! Command-line flags (the script's parameters in kebab-case, plus --preset, --json and --yes). The
//! opt-in switches and their help come from the engine's step table.

use pcclean_core::steps::{self, PresetTick, STEP_NAMES, STEPS, StepDef};
use pcclean_core::util::MAX_DAYS;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub apply: bool,
    /// The opt-in steps whose switch was given, in the order given.
    pub opt_ins: Vec<&'static str>,
    pub older_than_days: u32,
    pub deep_clean: bool,
    pub recycle_older_than_days: u32,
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

const HEAD: &str = "\
PcClean CLI - targeted, safe disk cleanup for Windows.

Runs as a DRY RUN by default: measures every category and prints what it WOULD free.
Nothing is deleted unless you pass --apply.

Usage: pcclean-cli [options]
";

const TAIL: &str = "\
Rules: %LOCALAPPDATA%\\PcClean\\rules.json (custom folders; replace or switch off a built-in rule by id).
Logs: %LOCALAPPDATA%\\PcClean\\logs (the last 20 are kept).";

/// Where an option's text starts in `--help`.
const TEXT_COLUMN: usize = 32;
/// `--help` lines wrap before they get longer than this.
const HELP_WIDTH: usize = 110;

/// `lead` followed by `text`, word-wrapped; continuation lines start at column `indent`.
fn wrapped(lead: &str, indent: usize, text: &str) -> String {
    let mut lines = vec![lead.to_string()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("never empty");
        let has_text = line.len() > indent && !line.trim().is_empty();
        if has_text && line.len() + 1 + word.len() > HELP_WIDTH {
            lines.push(format!("{:indent$}{word}", ""));
        } else {
            if has_text {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines.join("\n")
}

/// One option of `--help`: the option, then its text from [`TEXT_COLUMN`] on.
fn option(name: &str, text: &str) -> String {
    wrapped(&format!("  {name:<w$}", w = TEXT_COLUMN - 2), TEXT_COLUMN, text)
}

/// A further paragraph of the option above.
fn more(text: &str) -> String {
    wrapped(&" ".repeat(TEXT_COLUMN), TEXT_COLUMN, text)
}

pub fn help() -> String {
    let flags_where = |keep: &dyn Fn(&StepDef) -> bool| -> Vec<&'static str> {
        STEPS
            .iter()
            .filter(|d| keep(d))
            .filter_map(|d| d.opt_in().map(|o| o.flag))
            .collect()
    };
    let deep = flags_where(&|d| d.opt_in().is_some_and(|o| o.presets == PresetTick::Deep));
    let asks = flags_where(&|d| d.asks_first);
    let mut lines = vec![
        HEAD.to_string(),
        option("--apply", "Actually delete (default: dry run)."),
        option(
            "--preset quick|standard|deep",
            "quick: no admin steps, no DISM (no UAC prompt).",
        ),
        more("standard: the default categories."),
        more(&format!("deep: standard + --deep-clean + {}.", deep.join(" + "))),
    ];
    for o in STEPS.iter().filter_map(StepDef::opt_in) {
        lines.push(option(o.flag, &format!("Opt-in: {}", o.help)));
    }
    lines.extend([
        option(
            "--older-than-days N",
            &format!("Age threshold for --downloads (1-{MAX_DAYS}, default 90)."),
        ),
        option(
            "--deep-clean",
            "uv cache clean instead of prune; Cargo registry cache too.",
        ),
        option(
            "--recycle-older-than-days N",
            "Recycle Bin: only items deleted more than N days ago (0 = all, default).",
        ),
        option(
            "--yes",
            &format!("Answer YES to the confirmations of {}.", asks.join(" / ")),
        ),
        option(
            "--no-elevate",
            "Do not ask for administrator rights; admin-only categories are skipped.",
        ),
        option("--skip A,B", "Steps not to run. Cannot be combined with --only."),
        option("--only A,B", "Run only these steps."),
        option(
            "--json",
            "Print the result as JSON instead of the table. Never asks for administrator rights: run it \
             from an elevated terminal for admin rows.",
        ),
        option("--help", "Show this help."),
        String::new(),
        wrapped("Step names:", 0, &format!("{}.", STEP_NAMES.join(", "))),
        TAIL.to_string(),
    ]);
    lines.join("\n")
}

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
            "--older-than-days" => cli.older_than_days = number(&flag, value(), 1, MAX_DAYS)?,
            "--deep-clean" => cli.deep_clean = true,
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
            other => match steps::by_flag(other) {
                Some(d) if !cli.opt_ins.contains(&d.name) => cli.opt_ins.push(d.name),
                Some(_) => {}
                None => return Err(format!("Unknown option '{arg}'. Use --help for the list.")),
            },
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
        assert!(!c.apply && c.opt_ins.is_empty() && !c.json);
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
        assert!(c.apply && c.yes && c.json);
        assert_eq!(c.opt_ins, ["Downloads"]);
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
        assert_eq!(
            c.opt_ins,
            ["BrowserCache", "AppCache", "Thumbnails", "CustomFolders"]
        );
        let twice = p(&["--compact-wsl", "--shader-cache", "--COMPACT-WSL"]).unwrap();
        assert_eq!(twice.opt_ins, ["Wsl", "ShaderCache"]);
    }

    #[test]
    fn help_names_every_step() {
        let help = help();
        for s in pcclean_core::steps::STEP_NAMES {
            assert!(help.contains(s), "--help misses {s}");
        }
    }

    #[test]
    fn help_lists_every_opt_in_switch_and_fits_the_width() {
        let help = help();
        for d in STEPS.iter().filter(|d| d.is_opt_in()) {
            let flag = d.opt_in().unwrap().flag;
            assert!(
                help.lines()
                    .any(|l| l.starts_with(&format!("  {flag} ")) && l.contains("Opt-in: ")),
                "--help has no line for {flag}"
            );
        }
        assert!(help.contains("deep: standard + --deep-clean + --browser-cache + --app-cache"));
        assert!(help.contains("--remove-previous-windows / --compact-wsl"));
        for l in help.lines() {
            assert!(l.len() <= HELP_WIDTH, "too long: {l}");
        }
    }

    #[test]
    fn readme_documents_every_step_and_flag() {
        const README: &str = include_str!("../../../README.md");
        for s in pcclean_core::steps::STEP_NAMES {
            assert!(README.contains(&format!("`{s}`")), "README misses step {s}");
        }
        let help = help();
        let flags: Vec<&str> = help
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
