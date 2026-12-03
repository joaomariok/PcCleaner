//! PcClean cleaning engine: measures and (in apply mode) removes reclaimable files on Windows.
//!
//! A port of `PcClean.ps1`. Every machine access goes through [`sys::Sys`]; steps get a [`Ctx`] that
//! only lets changes through in apply mode.

pub mod clock;
pub mod ctx;
pub mod elevation;
pub mod engine;
pub mod fsops;
pub mod instance;
pub mod log;
pub mod paths;
pub mod recycle_bin;
pub mod report;
pub mod rules;
pub mod run;
pub mod selection;
pub mod session;
pub mod settings;
pub mod shell;
pub mod steps;
pub mod sys;
pub mod sys_windows;
pub mod tools;
pub mod util;

#[cfg(test)]
pub mod testing;
#[cfg(test)]
mod tests;

pub use ctx::{Ctx, LogSink, Options, Ui};
pub use report::{Mode, Report, Row};
pub use selection::{Preset, Selection};
