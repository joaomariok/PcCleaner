//! pcclean-cli: the PcClean engine in a console.

mod args;
mod output;

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::SystemTime;

use pcclean_core::clock::format_local;
use pcclean_core::elevation::{different_account, relaunch_elevated};
use pcclean_core::instance::{self, LOCK_NAME};
use pcclean_core::log::{FileLog, log_dir};
use pcclean_core::rules::{self, rules_path};
use pcclean_core::selection::parse_step_list;
use pcclean_core::sys::Sys;
use pcclean_core::sys_windows::WindowsSys;
use pcclean_core::util::format_gb;
use pcclean_core::{Ctx, LogSink, Options, Preset, Selection, Ui, engine};

use output::{Color, free_space_line, paint, render_table};

struct CliUi {
    colors: bool,
    json: bool,
    yes: bool,
}

impl CliUi {
    /// Progress goes to stderr in --json mode so stdout stays valid JSON.
    fn say(&self, text: &str) {
        if self.json {
            eprintln!("{text}")
        } else {
            println!("{text}")
        }
    }
}

impl Ui for CliUi {
    fn step(&self, text: &str) {
        self.say(&paint(self.colors, Color::Gray, &format!("  - {text}")));
    }

    fn notice(&self, text: &str) {
        self.say(&paint(self.colors, Color::Yellow, &format!("  {text}")));
    }

    fn confirm(&self, title: &str, details: &[String]) -> bool {
        self.say("");
        self.say(&paint(self.colors, Color::Yellow, title));
        for d in details {
            self.say(d);
        }
        if self.yes {
            self.say("Confirmed by --yes.");
            return true;
        }
        eprint!("Type YES to continue: ");
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        // End of input (no console, piped stdin) counts as "no".
        match std::io::stdin().lock().read_line(&mut answer) {
            Ok(n) if n > 0 => answer.trim_end_matches(['\r', '\n']) == "YES",
            _ => false,
        }
    }
}

fn pause_if_child(child: bool) {
    if child {
        print!("Press Enter to close");
        let _ = std::io::stdout().flush();
        let _ = std::io::stdin().lock().read_line(&mut String::new());
    }
}

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let colors = output::enable_colors();
    let fail = |msg: &str| {
        eprintln!("{}", paint(colors, Color::Red, msg));
        2
    };
    let cli = match args::parse(&raw) {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    if cli.help {
        println!("{}", args::HELP);
        return 0;
    }

    // Step selection is checked before elevation so typos fail in the original window.
    let mut skip = match parse_step_list(&cli.skip, "skip") {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };
    let only = match parse_step_list(&cli.only, "only") {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };
    if !skip.is_empty() && !only.is_empty() {
        return fail("Use either --skip or --only, not both.");
    }
    let mut opts = Options {
        apply: cli.apply,
        downloads: cli.downloads,
        older_than_days: cli.older_than_days,
        shader_cache: cli.shader_cache,
        remove_previous_windows: cli.remove_previous_windows,
        compact_wsl: cli.compact_wsl,
        deep_clean: cli.deep_clean,
        recycle_older_than_days: cli.recycle_older_than_days,
        run_start: SystemTime::now(),
        browser_cache: cli.browser_cache,
        app_cache: cli.app_cache,
        thumbnails: cli.thumbnails,
        custom_folders: cli.custom_folders,
        ..Options::default()
    };
    // --json never relaunches: the JSON would go to the new elevated window, not to the caller.
    let mut no_elevate = cli.no_elevate || cli.json;
    if let Some(name) = &cli.preset {
        let Some(preset) = Preset::parse(name) else {
            return fail("--preset must be quick, standard or deep");
        };
        // --only names the exact steps, so a preset's extra skips do not apply then.
        let mut ignored = Vec::new();
        let target = if only.is_empty() { &mut skip } else { &mut ignored };
        if preset.apply(&mut opts, target) {
            no_elevate = true;
        }
    }
    let selection = match Selection::new(skip, only) {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };

    let sys = WindowsSys;
    let is_admin = sys.is_admin();
    let sid = sys.user_sid();

    if !is_admin && !no_elevate && !cli.elevated_child {
        let mut fwd = raw.clone();
        fwd.extend([
            "--elevated-child".to_string(),
            "--original-sid".to_string(),
            sid.clone().unwrap_or_default(),
        ]);
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pcclean-cli.exe"));
        match relaunch_elevated(&exe, &fwd) {
            Ok(()) => {
                println!("Continuing in the elevated (administrator) window.");
                return 0;
            }
            Err(_) => eprintln!(
                "{}",
                paint(
                    colors,
                    Color::Yellow,
                    "WARNING: Administrator rights were declined. Admin-only categories will be skipped."
                )
            ),
        }
    }

    if different_account(cli.elevated_child, cli.original_sid.as_deref(), sid.as_deref()) {
        eprintln!(
            "{}",
            paint(
                colors,
                Color::Yellow,
                "WARNING: The elevated window runs as a different account than the one that started PcClean. \
                 Per-user folders would point at the wrong profile, so nothing will be done. \
                 Run from an account that is itself an administrator, or use --no-elevate."
            )
        );
        pause_if_child(true);
        return 1;
    }

    let Some(lock) = instance::acquire(LOCK_NAME) else {
        eprintln!(
            "{}",
            paint(
                colors,
                Color::Yellow,
                "WARNING: PcClean is already running in another window. Nothing was done."
            )
        );
        pause_if_child(cli.elevated_child);
        return 1;
    };

    let Some(local) = sys.env("LOCALAPPDATA").map(PathBuf::from) else {
        return fail("LOCALAPPDATA is not set");
    };
    let rules_file = rules_path(&local);
    let loaded = rules::load(&rules_file);
    for e in &loaded.errors {
        eprintln!("{}", paint(colors, Color::Yellow, &format!("WARNING: {e}")));
    }
    let rules_digest = loaded.digest();
    opts.rules = loaded.rules;
    let log = match FileLog::create(&log_dir(&local), opts.apply, opts.run_start) {
        Ok(l) => l,
        Err(e) => return fail(&format!("Could not create the log: {e}")),
    };
    let ui = CliUi {
        colors,
        json: cli.json,
        yes: cli.yes,
    };
    let mode_text = if opts.apply {
        "APPLY (files will be deleted)"
    } else {
        "DRY RUN (nothing will be deleted)"
    };
    ui.say("");
    ui.say(&paint(colors, Color::Cyan, &format!("PcClean - {mode_text}")));
    ui.say(&format!(
        "Administrator: {is_admin}   Log: {}",
        log.path().display()
    ));
    ui.say("");
    log.line(&format!(
        "START mode={mode_text} admin={is_admin} args={}",
        raw.join(" ")
    ));
    log.line(&format!(
        "RULES {} in effect ({rules_digest}); file {}",
        opts.rules.len(),
        rules_file.display()
    ));
    for e in &loaded.errors {
        log.line(&format!("RULES error: {e}"));
    }

    let ctx = Ctx::new(&sys, &opts, &log, &ui);
    let report = engine::run(&ctx, &selection);
    let totals = report.totals();
    log.line(&format!(
        "ROW  TOTAL | found {} | freed {}",
        format_gb(Some(totals.found_bytes as i64)),
        if opts.apply {
            format_gb(Some(totals.freed_bytes))
        } else {
            "-".into()
        }
    ));
    let free_line = free_space_line(&report);

    if cli.json {
        let mut v = serde_json::to_value(&report).unwrap_or_default();
        v["admin"] = serde_json::json!(is_admin);
        v["logPath"] = serde_json::json!(log.path());
        v["totals"] = serde_json::to_value(&totals).unwrap_or_default();
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        println!();
        if !report.not_run.is_empty() {
            let how = if selection.only.is_empty() {
                "--skip".to_string()
            } else {
                format!("--only {}", selection.only.join(","))
            };
            println!(
                "{}",
                paint(
                    colors,
                    Color::Gray,
                    &format!("Skipped ({how}): {}", report.not_run.join(", "))
                )
            );
        }
        println!("{}\n", render_table(&report));
        if opts.downloads && !opts.apply && !report.downloads.is_empty() {
            let total: u64 = report.downloads.iter().map(|f| f.bytes).sum();
            println!(
                "Downloads older than {} days ({} files, {} GB):",
                opts.older_than_days,
                report.downloads.len(),
                format_gb(Some(total as i64))
            );
            for f in &report.downloads {
                let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(f.age_unix);
                println!(
                    "  {:>8.1} MB  {}  {}",
                    f.bytes as f64 / 1_048_576.0,
                    &format_local(when)[..10],
                    f.path.display()
                );
            }
            println!();
        }
        println!("{free_line}");
        if report.cancelled {
            println!(
                "{}",
                paint(
                    colors,
                    Color::Yellow,
                    "Cancelled: the remaining steps did not run."
                )
            );
        }
        if !opts.apply {
            println!(
                "{}",
                paint(
                    colors,
                    Color::Cyan,
                    "Dry run: nothing was deleted. Re-run with --apply to clean."
                )
            );
        }
        println!("Log: {}", log.path().display());
    }
    log.line(&format!("END {free_line}"));
    drop(lock);
    pause_if_child(cli.elevated_child);
    0
}
