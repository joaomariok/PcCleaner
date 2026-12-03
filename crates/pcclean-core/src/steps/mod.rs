//! The cleaning steps, in the script's order. Each step measures, and in apply mode cleans, then adds
//! its row(s) to the report.

pub(crate) mod caches;
pub(crate) mod capcut;
pub(crate) mod downloads;
pub(crate) mod report_only;
pub(crate) mod rules;
pub(crate) mod system;
pub(crate) mod wsl_dism;

use crate::ctx::Ctx;
use crate::report::Report;

/// Step names, in run order (same names as the script's -Skip / -Only).
pub const STEP_NAMES: [&str; 29] = [
    "Temp",
    "Dumps",
    "WindowsUpdate",
    "DeliveryOptimization",
    "Npm",
    "Pnpm",
    "Pip",
    "Yarn",
    "Bun",
    "Go",
    "Conda",
    "Cargo",
    "NuGet",
    "VSCode",
    "Ipch",
    "Scoop",
    "Uv",
    "CapCut",
    "BrowserCache",
    "AppCache",
    "Thumbnails",
    "CustomFolders",
    "Downloads",
    "ShaderCache",
    "PreviousWindows",
    "Wsl",
    "Dism",
    "RecycleBin",
    "Report",
];

/// Steps that need administrator rights for some or all of their work.
pub const ADMIN_STEPS: [&str; 5] = [
    "WindowsUpdate",
    "DeliveryOptimization",
    "PreviousWindows",
    "Wsl",
    "Dism",
];

pub fn run_step(ctx: &Ctx, report: &mut Report, name: &str) {
    match name {
        "Temp" => system::temp(ctx, report),
        "Dumps" => system::dumps(ctx, report),
        "WindowsUpdate" => system::windows_update(ctx, report),
        "DeliveryOptimization" => system::delivery_optimization(ctx, report),
        "Npm" => caches::npm(ctx, report),
        "Pnpm" => caches::pnpm(ctx, report),
        "Pip" => caches::pip(ctx, report),
        "Yarn" => caches::yarn(ctx, report),
        "Bun" => caches::bun(ctx, report),
        "Go" => caches::go(ctx, report),
        "Conda" => caches::conda(ctx, report),
        "Cargo" => caches::cargo(ctx, report),
        "NuGet" => caches::nuget(ctx, report),
        "VSCode" => caches::vscode(ctx, report),
        "Ipch" => caches::ipch(ctx, report),
        "Scoop" => caches::scoop(ctx, report),
        "Uv" => caches::uv(ctx, report),
        "CapCut" => capcut::capcut(ctx, report),
        "BrowserCache" => rules::browser_cache(ctx, report),
        "AppCache" => rules::app_cache(ctx, report),
        "Thumbnails" => rules::thumbnails(ctx, report),
        "CustomFolders" => rules::custom_folders(ctx, report),
        "Downloads" => downloads::downloads(ctx, report),
        "ShaderCache" => system::shader_cache(ctx, report),
        "PreviousWindows" => system::previous_windows(ctx, report),
        "Wsl" => wsl_dism::wsl(ctx, report),
        "Dism" => wsl_dism::dism(ctx, report),
        "RecycleBin" => system::recycle_bin(ctx, report),
        "Report" => report_only::report_only(ctx, report),
        _ => unreachable!("unknown step {name}"),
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
