# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

PcClean is a Windows 11 disk cleanup tool: one Rust engine shipped as a Tauri 2 window (`pcclean.exe`)
and a console (`pcclean-cli.exe`). It is a port of a retired PowerShell script; `PcClean.ps1` still
lives in commit `44d5522`. `README.md` is the behaviour spec: steps, presets, the safety and refusal
list, the `rules.json` format, CLI flags. Read the relevant section there before changing behaviour.

## Commands

The verification command is `pwsh -File scripts/verify.ps1`. It runs svelte-check, vitest, a vite
build, `cargo fmt --check`, clippy with `-D warnings`, and `cargo test --workspace`.

- **One Rust test or module:** `cargo test -p pcclean-core tests::rules::`. Core tests are in-crate
  modules under `crates/pcclean-core/src/tests/`, so filter by path; `--test` finds nothing.
- **The console's tests:** `cargo test -p pcclean-cli`.
- **One vitest test:** in `app/`, run `npm test -- -t "<test name>"`.
- **The app crate needs `app/dist`.** The `pcclean` crate embeds it at compile time, and
  `--workspace` includes that crate, so run `npm run build` in `app/` first. Core and CLI build
  without it.
- **The window:**
  - `npm run tauri dev` in `app/` gives live reload.
  - For a release, build only through `npm run tauri build`, which `scripts/release.ps1` does when
    it builds `dist\PcClean`. A plain `cargo build` of the app makes an exe that loads the dev server.
- **Parity with the old script:** `pwsh -File scripts/parity.ps1`.
  - It dry-runs both tools and compares them row by row, taking the script from git history.
  - It fails under Windows PowerShell 5.1.

## Running against the real machine

Tests run on `FakeSys`, a fake machine in a temp folder, so they are safe. The CLI and the window act
on this PC. Use a dry run (`pcclean-cli --no-elevate`, or Scan in the window). Run `--apply` or a
window Clean only when the user asks for it. Even a dry run writes a log to
`%LOCALAPPDATA%\PcClean\logs` and deletes all but the newest 20 logs.

## Architecture

The workspace has four parts:

- `crates/pcclean-core`: the engine.
- `crates/pcclean-cli`: the console.
- `app/src-tauri`: crate `pcclean`, the window's Rust side.
- `app/src`: Svelte 5 and TypeScript.

**Sys → Ctx → steps → Report.**
- Every machine read and change goes through the `Sys` trait (`sys.rs`). The real one is in
  `sys_windows.rs`; `testing.rs::FakeSys` panics on any change outside its temp root.
- Steps get a `Ctx` (`ctx.rs`). Reads pass through. Every change is refused unless `Options.apply`
  is set, and each refusal is logged as `BLOCKED` and counted.
- Steps make every change through `Ctx` and the `fsops` helpers built on it. That keeps a dry run
  safe by construction, and `dry_run_changes_nothing_with_every_step_and_opt_in` proves it.
- `engine::run` runs the selected steps in `STEPS` order, hands each opt-in step whether it is
  ticked, and collects their rows into a `Report`.

**Two front doors.**
- The CLI builds `Options` and a `Selection` from its flags.
- The window goes through `session.rs`. One `Request` (the ticked steps and options) drives a Scan,
  an on-demand DISM Analyze or a Clean, so a scan measures with the options the clean will use.
- A Clean also takes `Picks`: the Downloads files left ticked and the rules digest. It refuses to
  run if the rules changed since the scan.
- Both then call `run::execute`. It takes the `Global\PcClean` mutex (`instance.rs`) before it opens
  the log, so only one run happens at a time and a refused run writes no log.

**Elevation.** Both front doors start unelevated and relaunch through UAC with
`--elevated-child --original-sid <SID>`. The child refuses to run as a different account
(`elevation::different_account`), because per-user paths would then point at the wrong profile.

**Folder rules.** `BrowserCache`, `AppCache`, `Thumbnails` and `CustomFolders` are data-driven.
- `rules.rs` merges the compiled-in `default-rules.json` by id with the user's
  `%LOCALAPPDATA%\PcClean\rules.json`.
- Every resolved folder must pass `rules::refusal` at run time. It checks both the raw path and its
  long form (`long_form`), which is how it catches 8.3 and trailing-dot aliases of a refused folder.
  It also refuses any path that goes through a link. Keep both forms checked when you change it.
- Browser rules name only the HTTP cache, `Code Cache` and `GPUCache` folders.

**The window.**
- Its Tauri commands are in `app/src-tauri/src/main.rs`.
- `openable.rs` lets "Open folder" open only paths the engine reported.
- In the frontend, `api.ts` wraps the commands. View logic goes in `model.ts`, which makes no
  Tauri calls, so `model.test.ts` can cover it with vitest.

## Adding or renaming a step

A step is described once, in `STEPS` in `steps/mod.rs`. The run order, presets, CLI switches and
`--help`, and the window's labels and hints all come from it. To add one:

- Add its entry to `STEPS`, in run order: name, label, what runs it, and as needed `.admin()`,
  `.hint()`, `.on_demand()`, `.asks_first()`. An opt-in step also needs its switch, `--help` text and
  `PresetTick`. Its function then takes `on: bool`, whether it is ticked. A step that runs folder rules
  uses `OptInRun::Rules` and needs no code.
- Write the step function.
- `rich_machine` in `tests/dry_run.rs` must give the step something to report, because the dry-run
  test wants a row from every step.
- Tests in `steps/mod.rs` pin today's admin, opt-in, preset and switch lists. Update them on purpose.
- `README.md`: the categories table and any new flag. `help_names_every_step` and
  `readme_documents_every_step_and_flag` enforce both.

A renamed step also loses its tick in saved settings, because `settings.json` stores step names.

## Toolchain pins

- `rust-version = "1.92"`: lower, and the MSRV-aware resolver silently picks an older tauri that
  rejects the 2.13 JS packages.
- TypeScript `^6`: svelte-check does not support 7 yet.
