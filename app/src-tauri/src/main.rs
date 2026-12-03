//! PcClean desktop app: the cleaning engine behind a Tauri window.

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod launch;
mod openable;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pcclean_core::elevation::{ERROR_CANCELLED, relaunch_elevated};
use pcclean_core::instance::LOCK_NAME;
use pcclean_core::log::log_dir;
use pcclean_core::paths::app_dir;
use pcclean_core::rules::{self, CustomFolder, RulesView, rules_path};
use pcclean_core::selection::Preset;
use pcclean_core::session::{
    self, Control, Event, EventUi, Kind, Outcome, Picks, Request, RunEnv, StepInfo, preset_request,
    step_infos,
};
use pcclean_core::settings::{self, Settings, settings_path};
use pcclean_core::shell::open_path;
use pcclean_core::sys::Sys;
use pcclean_core::sys_windows::WindowsSys;
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use openable::Openable;

struct AppState {
    /// `%LOCALAPPDATA%`: settings, logs and the WebView2 data live under `PcClean` there.
    local: PathBuf,
    admin: bool,
    sid: Option<String>,
    /// Set when this elevated copy runs as another account: nothing may run.
    blocked: Option<String>,
    control: Arc<Control>,
    openable: Openable,
    /// The window was closed during a run: exit once the run has stopped.
    close_after_run: AtomicBool,
}

#[derive(Serialize)]
struct Presets {
    quick: Request,
    standard: Request,
    deep: Request,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Startup {
    admin: bool,
    blocked: Option<String>,
    settings: Settings,
    presets: Presets,
    steps: Vec<StepInfo>,
    drives: BTreeMap<String, u64>,
    log_dir: PathBuf,
    rules: RulesView,
}

#[tauri::command]
fn startup(state: State<AppState>) -> Startup {
    Startup {
        admin: state.admin,
        blocked: state.blocked.clone(),
        settings: settings::load(&settings_path(&state.local)),
        presets: Presets {
            quick: preset_request(Preset::Quick),
            standard: preset_request(Preset::Standard),
            deep: preset_request(Preset::Deep),
        },
        steps: step_infos(),
        drives: session::drives(&WindowsSys),
        log_dir: log_dir(&state.local),
        rules: rules::view(&rules_path(&state.local)),
    }
}

#[tauri::command]
fn drives() -> BTreeMap<String, u64> {
    session::drives(&WindowsSys)
}

/// A clean from the window must say which Downloads files and which rules its scan showed; without
/// that the engine would recycle every listed file, so it is refused instead.
fn run_picks(kind: Kind, picks: Option<Picks>) -> Result<Picks, String> {
    match (kind, picks) {
        (Kind::Clean, Some(p)) if p.downloads.is_some() && p.rules_digest.is_some() => Ok(p),
        (Kind::Clean, _) => Err("Scan again before cleaning: the scan's selection was not sent.".into()),
        (_, _) => Ok(Picks::default()),
    }
}

/// Runs a scan, DISM analysis or clean on a worker thread; progress goes to `on_event`. A clean
/// takes `picks` from the scan it follows (the ticked Downloads files and the rules fingerprint).
#[tauri::command]
async fn run(
    kind: Kind,
    request: Request,
    picks: Option<Picks>,
    on_event: Channel<Event>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Outcome, String> {
    if let Some(msg) = &state.blocked {
        return Err(msg.clone());
    }
    let picks = run_picks(kind, picks)?;
    let guard = state
        .control
        .try_begin()
        .ok_or_else(|| "A scan or clean is already running.".to_string())?;
    let control = state.control.clone();
    let logs = log_dir(&state.local);
    let rules_file = rules_path(&state.local);
    // The single-instance lock is a mutex owned by the thread that takes it, so the whole run,
    // lock included, stays on this one worker thread.
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let ui = EventUi::new(control, move |e| {
            let _ = on_event.send(e);
        });
        let sys = WindowsSys;
        let env = RunEnv {
            sys: &sys,
            log_dir: logs,
            rules_path: rules_file,
            lock_name: LOCK_NAME,
        };
        session::run(&env, kind, &request, &picks, &ui)
    })
    .await
    .map_err(|e| format!("The run stopped unexpectedly: {e}"))?;
    if let Ok(out) = &result {
        state.openable.add_outcome(out);
    }
    if state.close_after_run.load(Ordering::SeqCst) {
        app.exit(0);
    }
    result
}

#[tauri::command]
fn cancel(state: State<AppState>) {
    state.control.cancel();
}

/// Answers the confirmation the running clean is waiting for.
#[tauri::command]
fn answer(yes: bool, state: State<AppState>) -> bool {
    state.control.answer(yes)
}

#[tauri::command]
fn save_settings(settings: Settings, state: State<AppState>) -> Result<(), String> {
    settings::save(&settings_path(&state.local), &settings)
        .map_err(|e| format!("Could not save the settings: {e}"))
}

#[tauri::command]
fn rules_view(state: State<AppState>) -> RulesView {
    rules::view(&rules_path(&state.local))
}

/// Replaces the custom folders in rules.json; Err lists what is wrong (nothing is saved then).
#[tauri::command]
fn save_custom_folders(folders: Vec<CustomFolder>, state: State<AppState>) -> Result<RulesView, Vec<String>> {
    if let Some(msg) = &state.blocked {
        return Err(vec![msg.clone()]);
    }
    let path = rules_path(&state.local);
    let sys = WindowsSys;
    rules::save_custom(&path, &folders, &|k: &str| sys.env(k))?;
    Ok(rules::view(&path))
}

/// Opens rules.json in the default editor for .json files, creating an empty one first.
#[tauri::command]
fn open_rules_file(state: State<AppState>) -> Result<(), String> {
    let path = rules_path(&state.local);
    rules::ensure_file(&path).map_err(|e| format!("Could not create {}: {e}", path.display()))?;
    open_path(&path).map_err(|code| format!("Could not open {} (Windows error {code}).", path.display()))
}

#[tauri::command]
fn open(path: PathBuf, state: State<AppState>) -> Result<(), String> {
    if !state.openable.allows(&path) {
        return Err(format!("{} cannot be opened from here.", path.display()));
    }
    open_path(&path).map_err(|code| format!("Could not open {} (Windows error {code}).", path.display()))
}

/// Saves the selection, starts an elevated copy through UAC and exits. `Ok(false)` when the user
/// declined the prompt. The prompt blocks, so it runs off the UI thread.
#[tauri::command]
async fn restart_as_admin(
    settings: Settings,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    if state.control.is_busy() {
        return Err("Wait until the current run finishes.".into());
    }
    settings::save(&settings_path(&state.local), &settings)
        .map_err(|e| format!("Could not save the settings: {e}"))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let args = launch::elevated_args(state.sid.as_deref());
    let r = tauri::async_runtime::spawn_blocking(move || relaunch_elevated(&exe, &args))
        .await
        .map_err(|e| e.to_string())?;
    match r {
        Ok(()) => {
            app.exit(0);
            Ok(true)
        }
        Err(ERROR_CANCELLED) => Ok(false),
        Err(code) => Err(format!(
            "Could not restart as administrator (Windows error {code})."
        )),
    }
}

fn main() {
    let launch = launch::parse(&std::env::args().skip(1).collect::<Vec<_>>());
    let sys = WindowsSys;
    let sid = sys.user_sid();
    let admin = sys.is_admin();
    let local = sys
        .env("LOCALAPPDATA")
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let webview_dir = app_dir(&local).join("webview");
    let title = if admin {
        "PcClean (Administrator)"
    } else {
        "PcClean"
    };
    let state = AppState {
        blocked: launch::blocked_message(&launch, sid.as_deref()),
        openable: Openable::new([log_dir(&local)]),
        local,
        admin,
        sid,
        control: Arc::new(Control::default()),
        close_after_run: AtomicBool::new(false),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            startup,
            drives,
            run,
            cancel,
            answer,
            save_settings,
            rules_view,
            save_custom_folders,
            open_rules_file,
            open,
            restart_as_admin
        ])
        .setup(move |app| {
            // One WebView2 data folder for the normal and the elevated copy (tested in M0).
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title(title)
                .inner_size(980.0, 760.0)
                .min_inner_size(760.0, 540.0)
                .data_directory(webview_dir.clone())
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if state.control.is_busy() {
                    // Stop after the current step instead of killing a delete or diskpart midway.
                    api.prevent_close();
                    state.close_after_run.store(true, Ordering::SeqCst);
                    state.control.cancel();
                    let _ = window.emit("closing", ());
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running PcClean");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_needs_the_scans_picks_and_other_runs_ignore_them() {
        let full = Picks {
            downloads: Some(Vec::new()),
            rules_digest: Some("d".into()),
        };
        assert_eq!(run_picks(Kind::Clean, Some(full.clone())), Ok(full.clone()));
        for missing in [
            None,
            Some(Picks::default()),
            Some(Picks {
                downloads: None,
                ..full.clone()
            }),
            Some(Picks {
                rules_digest: None,
                ..full.clone()
            }),
        ] {
            assert!(run_picks(Kind::Clean, missing).is_err());
        }
        assert_eq!(run_picks(Kind::Scan, Some(full)), Ok(Picks::default()));
        assert_eq!(run_picks(Kind::Analyze, None), Ok(Picks::default()));
    }
}
