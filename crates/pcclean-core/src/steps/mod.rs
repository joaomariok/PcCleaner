//! The cleaning steps, in the script's order. Each step measures, and in apply mode cleans, then adds
//! its row(s) to the report.
//!
//! [`STEPS`] is the one place a step is described: its name, label, what runs it, whether it is
//! opt-in (with its console switch and what the presets do with it), and whether it needs admin, is
//! measured on demand or asks first. The console's flags and help, the presets, the window's step
//! list and the run itself are all derived from it.

pub(crate) mod caches;
pub(crate) mod capcut;
pub(crate) mod downloads;
pub(crate) mod report_only;
pub(crate) mod rules;
pub(crate) mod system;
pub(crate) mod wsl_dism;

use crate::ctx::Ctx;
use crate::report::Report;

/// What runs a step and how it relates to the opt-in ticks and the presets.
#[derive(Clone, Copy)]
pub enum Kind {
    /// Cleans in every run; the presets tick it (Quick leaves out the admin steps).
    Default(fn(&Ctx, &mut Report)),
    /// Cleans only when ticked.
    OptIn(OptIn),
    /// Measured by every run, never cleaned.
    Report(fn(&Ctx, &mut Report)),
}

#[derive(Clone, Copy)]
pub struct OptIn {
    /// The console switch, e.g. `--shader-cache`.
    pub flag: &'static str,
    /// Its line in `--help`, after "Opt-in: ".
    pub help: &'static str,
    pub presets: PresetTick,
    pub run: OptInRun,
}

/// What the presets do with an opt-in step's tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetTick {
    /// No preset ticks it (Downloads, previous Windows, WSL compaction).
    Never,
    /// Deep ticks it.
    Deep,
    /// The presets leave the tick as it is (the user's own folders).
    LeftAlone,
}

#[derive(Clone, Copy)]
pub enum OptInRun {
    /// Step code; `on` is whether the step is ticked. Unticked, it only measures.
    Code(fn(&Ctx, &mut Report, bool)),
    /// The folder rules that name this step (see [`crate::rules`]).
    Rules,
}

#[derive(Clone, Copy)]
pub struct StepDef {
    /// Used in `--skip` / `--only`, the report rows, the log and the saved selection.
    pub name: &'static str,
    /// The window's name for it.
    pub label: &'static str,
    /// One line under the step in the window; empty when the window builds it from its options.
    pub hint: &'static str,
    pub kind: Kind,
    /// Needs administrator rights for some or all of its work.
    pub admin: bool,
    /// Slow: a scan in the window skips it, and the window measures it on demand.
    pub on_demand: bool,
    /// Asks the user again just before it acts.
    pub asks_first: bool,
}

impl StepDef {
    const fn new(name: &'static str, label: &'static str, kind: Kind) -> StepDef {
        StepDef {
            name,
            label,
            hint: "",
            kind,
            admin: false,
            on_demand: false,
            asks_first: false,
        }
    }

    const fn hint(mut self, hint: &'static str) -> StepDef {
        self.hint = hint;
        self
    }

    const fn admin(mut self) -> StepDef {
        self.admin = true;
        self
    }

    const fn on_demand(mut self) -> StepDef {
        self.on_demand = true;
        self
    }

    const fn asks_first(mut self) -> StepDef {
        self.asks_first = true;
        self
    }

    pub fn opt_in(&self) -> Option<&OptIn> {
        match &self.kind {
            Kind::OptIn(o) => Some(o),
            _ => None,
        }
    }

    pub fn is_opt_in(&self) -> bool {
        self.opt_in().is_some()
    }

    pub fn is_report(&self) -> bool {
        matches!(self.kind, Kind::Report(_))
    }

    /// Runs folder rules rather than step code.
    pub fn runs_rules(&self) -> bool {
        self.opt_in().is_some_and(|o| matches!(o.run, OptInRun::Rules))
    }
}

const fn step(name: &'static str, label: &'static str, run: fn(&Ctx, &mut Report)) -> StepDef {
    StepDef::new(name, label, Kind::Default(run))
}

const fn opt_in(
    name: &'static str,
    label: &'static str,
    flag: &'static str,
    help: &'static str,
    presets: PresetTick,
    run: OptInRun,
) -> StepDef {
    StepDef::new(
        name,
        label,
        Kind::OptIn(OptIn {
            flag,
            help,
            presets,
            run,
        }),
    )
}

/// Every step, in run order.
pub const STEPS: &[StepDef] = &[
    step("Temp", "Temporary files", system::temp),
    step("Dumps", "Crash dumps and error reports", system::dumps),
    step("WindowsUpdate", "Windows Update cache", system::windows_update).admin(),
    step(
        "DeliveryOptimization",
        "Delivery Optimization cache",
        system::delivery_optimization,
    )
    .admin(),
    step("Npm", "npm cache", caches::npm),
    step("Pnpm", "pnpm store", caches::pnpm),
    step("Pip", "pip cache", caches::pip),
    step("Poetry", "Poetry cache", caches::poetry),
    step("Yarn", "Yarn cache", caches::yarn),
    step("Bun", "Bun cache", caches::bun),
    step("Go", "Go build cache", caches::go),
    step("Conda", "Conda packages", caches::conda),
    step("Cargo", "Cargo registry", caches::cargo),
    step("NuGet", "NuGet caches", caches::nuget),
    step("VSCode", "VS Code caches", caches::vscode),
    step("Ipch", "C++ IntelliSense cache", caches::ipch),
    step("Scoop", "Scoop cache and old versions", caches::scoop),
    step("Uv", "uv cache", caches::uv),
    step("CapCut", "CapCut old versions", capcut::capcut),
    opt_in(
        "BrowserCache",
        "Browser caches",
        "--browser-cache",
        "Chrome, Edge, Brave, Firefox, Chromium and Samsung Internet caches (never cookies or logins); \
         an open browser is skipped.",
        PresetTick::Deep,
        OptInRun::Rules,
    )
    .hint(
        "Chrome, Edge, Brave, Firefox, Chromium and Samsung Internet: cached pages and scripts only, never \
         cookies or logins. A browser that is open is skipped.",
    ),
    opt_in(
        "AppCache",
        "App caches",
        "--app-cache",
        "Discord, Slack, Teams and VS Code caches, and the installers app updaters keep (their next \
         update then downloads in full); an open app is skipped.",
        PresetTick::Deep,
        OptInRun::Rules,
    )
    .hint(
        "Discord, Slack, Teams and VS Code caches, and the installers app updaters keep: those apps then \
         download their next update in full. An app that is open is skipped.",
    ),
    opt_in(
        "Thumbnails",
        "Thumbnail cache",
        "--thumbnails",
        "the Windows thumbnail cache.",
        PresetTick::Deep,
        OptInRun::Rules,
    )
    .hint("Explorer rebuilds thumbnails as you browse; files it has open are skipped."),
    opt_in(
        crate::rules::CUSTOM_STEP,
        "Custom folders",
        "--custom-folders",
        "your custom folders from rules.json (deleted permanently).",
        PresetTick::LeftAlone,
        OptInRun::Rules,
    )
    .hint("Your own folders, deleted permanently (not to the Recycle Bin). Edit them with Custom folders."),
    // The window builds this hint from its Downloads age.
    opt_in(
        "Downloads",
        "Old Downloads",
        "--downloads",
        "move Downloads files older than --older-than-days to the Recycle Bin.",
        PresetTick::Never,
        OptInRun::Code(downloads::downloads),
    ),
    opt_in(
        "ShaderCache",
        "GPU shader caches",
        "--shader-cache",
        "clear NVIDIA/AMD/Intel/DirectX shader caches.",
        PresetTick::Deep,
        OptInRun::Code(system::shader_cache),
    )
    .hint("Games and apps rebuild these; the first start after cleaning is slower."),
    opt_in(
        "PreviousWindows",
        "Previous Windows installation",
        "--remove-previous-windows",
        "remove Windows.old etc. through Disk Cleanup (asks first).",
        PresetTick::Never,
        OptInRun::Code(system::previous_windows),
    )
    .hint("Removes the option to roll back to the previous Windows version.")
    .admin()
    .asks_first(),
    opt_in(
        "Wsl",
        "WSL disk compaction",
        "--compact-wsl",
        "shut down WSL and compact its virtual disks (asks first).",
        PresetTick::Never,
        OptInRun::Code(wsl_dism::wsl),
    )
    .hint("Shuts down WSL and every distro, then compacts their virtual disks.")
    .admin()
    .asks_first(),
    step("Dism", "Windows component store (DISM)", wsl_dism::dism)
        .hint("Analysis takes several minutes; the cleanup itself 10-30 minutes.")
        .admin()
        .on_demand(),
    // The window builds this hint from its Recycle Bin age.
    step("RecycleBin", "Recycle Bin", system::recycle_bin),
    StepDef::new(
        "Report",
        "Not cleaned: manage these yourself",
        Kind::Report(report_only::report_only),
    ),
];

/// Step names, in run order (same names as the script's -Skip / -Only).
pub const STEP_NAMES: [&str; STEPS.len()] = {
    let mut out = [""; STEPS.len()];
    let mut i = 0;
    while i < STEPS.len() {
        out[i] = STEPS[i].name;
        i += 1;
    }
    out
};

/// The step called exactly `name`.
pub fn get(name: &str) -> Option<&'static StepDef> {
    STEPS.iter().find(|d| d.name == name)
}

/// The opt-in step whose console switch is `flag` (case-insensitive).
pub fn by_flag(flag: &str) -> Option<&'static StepDef> {
    STEPS
        .iter()
        .find(|d| d.opt_in().is_some_and(|o| o.flag.eq_ignore_ascii_case(flag)))
}

/// Names of the steps that match `keep`, in run order.
pub fn names_where(keep: impl Fn(&StepDef) -> bool) -> Vec<&'static str> {
    STEPS.iter().filter(|d| keep(d)).map(|d| d.name).collect()
}

/// Runs one step. Whether an opt-in step is ticked is looked up here, once, from its own entry, and
/// handed to the step.
pub fn run_step(ctx: &Ctx, report: &mut Report, def: &StepDef) {
    match def.kind {
        Kind::Default(run) | Kind::Report(run) => run(ctx, report),
        Kind::OptIn(o) => {
            let on = ctx.opts.opted_in(def.name);
            match o.run {
                OptInRun::Code(run) => run(ctx, report, on),
                OptInRun::Rules => rules::run_rules(ctx, report, def.name, on),
            }
        }
    }
}

/// Generic "file category": measure, then (in apply mode, when enabled) delete the files.
pub(crate) struct FileCategory<'a> {
    pub name: &'a str,
    pub step: &'static str,
    pub mode: crate::report::Mode,
    pub paths: Vec<std::path::PathBuf>,
    pub days: u32,
    pub filter: &'a str,
    pub enabled: bool,
    pub note: &'a str,
    pub empty_dir_roots: Vec<std::path::PathBuf>,
}

impl<'a> FileCategory<'a> {
    pub fn new(name: &'a str, step: &'static str, paths: Vec<std::path::PathBuf>) -> Self {
        FileCategory {
            name,
            step,
            mode: crate::report::Mode::Default,
            paths,
            days: 0,
            filter: "*",
            enabled: true,
            note: "",
            empty_dir_roots: Vec::new(),
        }
    }

    pub fn run(self, ctx: &Ctx, report: &mut Report) {
        use crate::fsops::{list_files, remove_empty_dirs, remove_file_list};
        use crate::report::RowSpec;
        ctx.ui.step(self.name);
        let files = list_files(ctx, &self.paths, self.days, self.filter);
        let found = files.bytes();
        let spec = RowSpec::new(self.name, self.mode)
            .found(Some(found))
            .note(self.note);
        if ctx.apply() && self.enabled {
            let r = remove_file_list(ctx, &files.files, self.name);
            for root in &self.empty_dir_roots {
                remove_empty_dirs(ctx, root, self.days);
            }
            report.add(
                ctx,
                self.step,
                spec.freed(Some(r.freed as i64)).skipped(Some(r.skipped)),
            );
        } else {
            report.add(ctx, self.step, spec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Today's facts, written out: a change to the table must change these on purpose.

    #[test]
    fn names_are_unique_and_every_step_has_a_label() {
        for (i, d) in STEPS.iter().enumerate() {
            assert!(!d.label.trim().is_empty(), "{} has no label", d.name);
            assert!(
                !STEPS[..i].iter().any(|e| e.name.eq_ignore_ascii_case(d.name)),
                "{} twice",
                d.name
            );
            assert_eq!(STEP_NAMES[i], d.name);
            assert_eq!(get(d.name).map(|g| g.name), Some(d.name));
        }
        assert!(get("temp").is_none(), "get is exact; the front doors fold case");
    }

    #[test]
    fn the_admin_opt_in_and_rule_steps_are_these() {
        assert_eq!(
            names_where(|d| d.admin),
            [
                "WindowsUpdate",
                "DeliveryOptimization",
                "PreviousWindows",
                "Wsl",
                "Dism"
            ]
        );
        assert_eq!(
            names_where(StepDef::is_opt_in),
            [
                "BrowserCache",
                "AppCache",
                "Thumbnails",
                "CustomFolders",
                "Downloads",
                "ShaderCache",
                "PreviousWindows",
                "Wsl"
            ]
        );
        assert_eq!(
            names_where(StepDef::runs_rules),
            ["BrowserCache", "AppCache", "Thumbnails", "CustomFolders"]
        );
        assert_eq!(names_where(|d| d.on_demand), ["Dism"]);
        assert_eq!(names_where(|d| d.asks_first), ["PreviousWindows", "Wsl"]);
        assert_eq!(names_where(StepDef::is_report), ["Report"]);
    }

    #[test]
    fn presets_tick_opt_ins_as_the_readme_says() {
        let with = |t: PresetTick| names_where(|d| d.opt_in().is_some_and(|o| o.presets == t));
        assert_eq!(
            with(PresetTick::Deep),
            ["BrowserCache", "AppCache", "Thumbnails", "ShaderCache"]
        );
        assert_eq!(with(PresetTick::Never), ["Downloads", "PreviousWindows", "Wsl"]);
        assert_eq!(with(PresetTick::LeftAlone), ["CustomFolders"]);
    }

    #[test]
    fn every_opt_in_has_its_own_console_switch() {
        let flags: Vec<&str> = STEPS.iter().filter_map(|d| d.opt_in()).map(|o| o.flag).collect();
        assert_eq!(
            flags,
            [
                "--browser-cache",
                "--app-cache",
                "--thumbnails",
                "--custom-folders",
                "--downloads",
                "--shader-cache",
                "--remove-previous-windows",
                "--compact-wsl"
            ]
        );
        for d in STEPS.iter().filter(|d| d.is_opt_in()) {
            let o = d.opt_in().unwrap();
            assert!(!o.help.trim().is_empty(), "{} has no help", d.name);
            assert_eq!(by_flag(&o.flag.to_uppercase()).map(|f| f.name), Some(d.name));
        }
        assert!(by_flag("--apply").is_none());
    }
}
