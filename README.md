# PcClean

> **PcClean is now part of [PcTools](https://github.com/joaomariok/PcTools)**, one app that also graphs your sensors. On its first start, it copies your choices and custom folders from PcClean. This repository is archived, and gets no more updates.

Targeted, safe disk cleanup for Windows 11. It measures what each category would free, lets you tick
what to clean, and only then deletes. It cleans caches and leftovers that tools and Windows rebuild
on their own, and it never touches documents, cookies, logins or site data.

PcClean ships as two portable files, with nothing to install:

- **`pcclean.exe`** opens the window (Tauri 2, using the WebView2 that comes with Windows 11).
- **`pcclean-cli.exe`** runs the same engine in a console, for scripts and quick runs.

Requirements: Windows 11 x64. WebView2 is already part of Windows 11.

## Using the window

1. **Scan.** Every category is measured; nothing is deleted. Sizes fill in as each step finishes.
2. **Tick** what to clean, or pick a preset:

   | Preset | What it ticks |
   | --- | --- |
   | Quick | The default categories that need no administrator rights (no UAC prompt). |
   | Standard | The default categories. |
   | Deep | Standard plus GPU shader caches, browser, app and thumbnail caches, and the deep uv / Cargo clean. |

   A preset never ticks Old Downloads, Previous Windows installation or WSL disk compaction, and it
   leaves the Custom folders tick as it is. The last selection is remembered.
3. **Clean selected…** shows what will happen first: the categories, the size from the scan, the
   Downloads files that will go to the Recycle Bin, custom folders that are deleted for good, apps
   that were open, and steps skipped for lack of administrator rights. After the clean you see what
   was freed, the free space before and after, and the log.

Other controls:

- **Restart as admin** relaunches the window elevated (one UAC prompt) so the admin-only categories
  can run. An elevated copy refuses to run if it is a different account from the one that started it,
  because the per-user folders would then point at the wrong profile.
- **Analyze** on the DISM row runs the component store analysis (several minutes; admin only). A scan
  never runs it.
- **Show N files** on the Old Downloads row lists each old file; untick the ones to keep.
- **Custom folders…** edits your own folders (see [Custom folders and rules.json](#custom-folders-and-rulesjson)).
- **Open folder** on the "Not cleaned" rows opens folders that are large but yours to manage.
- **Cancel** stops after the current file or step. Closing the window during a run does the same.

A clean needs a complete scan made with the current options: after changing an age, Deep clean or
the custom folders, scan again.

## Categories

Steps run in this order. "Default" steps are ticked by Standard; "opt-in" steps only clean when
ticked. Every step is measured by a scan either way.

| Step | What it cleans | Type | Notes |
| --- | --- | --- | --- |
| `Temp` | User temp and Windows temp files older than 2 days | default | Windows temp needs admin |
| `Dumps` | Crash dumps and Windows Error Reporting files | default | System dumps need admin |
| `WindowsUpdate` | Downloaded update files | default, admin | Skipped while a reboot is pending or updates install |
| `DeliveryOptimization` | Delivery Optimization cache | default, admin | Uses `Delete-DeliveryOptimizationCache` |
| `Npm` | `npm cache clean --force` | default | |
| `Pnpm` | `pnpm store prune` | default | Removes only unreferenced packages |
| `Pip` | `pip cache purge` | default | |
| `Poetry` | `poetry cache clear --all` for each cache | default | Virtualenvs and artifacts kept; needs Poetry 1.4 or later |
| `Yarn` | `yarn cache clean` | default | Yarn 1; Yarn 2+ caches per project |
| `Bun` | `bun pm cache rm` | default | |
| `Go` | `go clean -cache` | default | Module cache kept |
| `Conda` | `conda clean --all` | default | |
| `Cargo` | Cargo `registry\src` (Deep: `registry\cache` too) | default | Skipped while cargo or rustc runs |
| `NuGet` | NuGet http-cache and temp | default | global-packages kept |
| `VSCode` | VS Code cached extension packages, `CachedData` of old builds, crash reports | default | The newest build is kept; the web caches are in `AppCache` |
| `Ipch` | C++ IntelliSense `*.ipch` older than 14 days, and the browse database of each workspace not opened for 30 days | default | Rebuilt when the workspace is opened |
| `Scoop` | Scoop download cache and old app versions | default | |
| `Uv` | `uv cache prune` (Deep: `uv cache clean`) | default | |
| `CapCut` | Old CapCut versions | default | Strict checks; skipped while CapCut runs |
| `BrowserCache` | Chrome, Chrome Canary, Chromium, Edge, Brave, Samsung Internet: `Cache`, `Code Cache`, `GPUCache` of each profile; Firefox: `cache2` | opt-in | Never cookies or logins; a browser that is open is skipped |
| `AppCache` | Discord, Slack, Teams (new and classic), VS Code: `Cache`, `Code Cache`, `GPUCache`; the `installer.exe` app updaters keep in `%LOCALAPPDATA%\*-updater` | opt-in | An app that is open is skipped; without its `installer.exe`, an app's next update downloads in full |
| `Thumbnails` | Windows thumbnail cache (`thumbcache_*.db`) | opt-in | Files Explorer has open are skipped |
| `CustomFolders` | Your own folders from `rules.json` | opt-in | Deleted for good; presets leave the tick alone |
| `Downloads` | Downloads files older than N days (default 90) | opt-in | Moved to the Recycle Bin, so recoverable |
| `ShaderCache` | NVIDIA, AMD, Intel and DirectX shader caches | opt-in | Games rebuild them |
| `PreviousWindows` | `Windows.old` and setup leftovers, through Disk Cleanup | opt-in, admin | Asks first; removes the rollback option |
| `Wsl` | Shuts down WSL and compacts its virtual disks | opt-in, admin | Asks first |
| `Dism` | Windows component store cleanup | default, admin | Analysis on demand in the window |
| `RecycleBin` | Recycle Bin on every drive | default | Optional age limit; items recycled by this run are kept |
| `Report` | Large folders to manage yourself (AI models, browsers for testing, Gradle, ...) | report only | Never cleaned |

## Safety

- A scan (or a CLI run without `--apply`) only measures: every change goes through one gate that
  refuses it, and tests check that no step tries.
- Links, junctions and cloud placeholders (OneDrive) are never followed; a link inside a cleaned
  folder is removed as a link, never entered.
- Old Downloads go to the Recycle Bin, never straight to deletion. In the window, a clean only
  recycles files you saw in the scan and left ticked.
- WSL compaction and removing the previous Windows installation ask again just before they act.
- Browser and app caches are skipped while their app is open.
- Folder rules can never reach these folders, whatever `rules.json` says:
  - a drive root;
  - your profile, `AppData` and its `Local` / `Roaming`, `Users` and `ProgramData`, or any folder
    holding one of them (their subfolders are fine);
  - `Windows`, both Program Files folders and PcClean's own folder, with everything in them;
  - any path that goes through a link, and aliases such as 8.3 short names or names ending in a dot.
- Only one PcClean runs at a time (window or console).

## Custom folders and rules.json

The browser, app and thumbnail caches are built-in rules. `%LOCALAPPDATA%\PcClean\rules.json` adds
your own folders and can change or switch off a built-in rule. The **Custom folders…** editor writes
this file for you; you can also edit it by hand:

```json
{
  "rules": [
    { "id": "edge", "enabled": false },
    {
      "id": "build-output",
      "name": "Old build output",
      "paths": ["D:\\Builds\\*\\obj", "%LOCALAPPDATA%\\MyTool\\cache"],
      "olderThanDays": 14,
      "filter": "*",
      "skipIfRunning": ["MyTool"]
    }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `id` | Letters, digits, `-`, `_`, `.`. A built-in id (`chrome`, `edge`, `brave`, `firefox`, `chrome-canary`, `chromium`, `samsung-internet`, `discord`, `slack`, `teams-classic`, `teams`, `vscode`, `app-updaters`, `thumbnails`) replaces that rule. |
| `name` | The row's name. |
| `paths` | Full folder paths. `%VAR%` is expanded; `*` and `?` match folder names within one level. |
| `olderThanDays` | Only files older than this (0 = any age, the default). |
| `filter` | File name pattern (default `*`). Empty subfolders are only removed when it is `*`. |
| `skipIfRunning` | Process names; while one runs, the rule is skipped. |
| `enabled` | `false` switches the rule off (for a built-in rule, `{"id": "...", "enabled": false}` is enough). |

Custom folders are emptied for good (not to the Recycle Bin): their files are deleted and emptied
subfolders removed, and the folder itself stays. If `rules.json` is not valid JSON, the built-in
rules are used, the window shows the error, and the editor will not overwrite the file. A single bad
rule is skipped with its reason. A clean refuses to run if the rules changed since its scan.

## Command line

```text
pcclean-cli [options]
```

It is a dry run unless you pass `--apply`. Unless you pass `--no-elevate`, `--json` or
`--preset quick`, it asks for administrator rights through UAC and continues in an elevated window.

| Option | Meaning |
| --- | --- |
| `--apply` | Actually delete (default: dry run). |
| `--preset quick\|standard\|deep` | The window's presets. |
| `--browser-cache`, `--app-cache`, `--thumbnails`, `--custom-folders` | Opt-in rule steps. |
| `--downloads` | Move Downloads files older than `--older-than-days` (1-3650, default 90) to the Recycle Bin. |
| `--older-than-days N` | Age for `--downloads`. |
| `--shader-cache` | GPU shader caches. |
| `--remove-previous-windows` | Remove the previous Windows installation (asks first). |
| `--compact-wsl` | Shut down WSL and compact its disks (asks first). |
| `--deep-clean` | `uv cache clean` instead of prune; Cargo registry cache too. |
| `--recycle-older-than-days N` | Recycle Bin: only items deleted more than N days ago (0 = all). |
| `--yes` | Answer YES to the WSL / previous Windows questions. |
| `--no-elevate` | Do not ask for administrator rights; admin-only categories are skipped. |
| `--skip A,B` / `--only A,B` | Leave out, or run only, these steps (names from the table above). |
| `--json` | Print the result as JSON (never asks for elevation). |
| `--help` | Show the help. |

The console runs DISM by default; `--skip Dism` leaves it out. Examples:

```powershell
pcclean-cli --no-elevate
pcclean-cli --apply --preset deep
pcclean-cli --apply --downloads --older-than-days 120 --compact-wsl
pcclean-cli --only Npm,Pnpm,Cargo --json
```

## Where things are kept

Everything lives in `%LOCALAPPDATA%\PcClean`:

| Path | What |
| --- | --- |
| `settings.json` | The window's last selection. |
| `rules.json` | Your custom folders and rule changes (only once you create it). |
| `logs\` | One log per run, `*-dryrun.log` or `*-apply.log`; the last 20 are kept. |
| `webview\` | The window's WebView2 data. |

Delete the folder to reset PcClean.

## Building from source

Needs Rust 1.92 or later, Node.js with npm, and PowerShell 7 (`pwsh`).

```powershell
pwsh -File scripts/verify.ps1     # type check, tests, lint, format check
pwsh -File scripts/release.ps1    # builds dist\PcClean with both exes and this README
cd app; npm run tauri dev         # the window with live reload
```

Build the window with `npm run tauri build` (as `release.ps1` does): a plain `cargo build` of the app
makes an exe that expects the dev server.

`scripts/parity.ps1` compares the console's dry run with the original `PcClean.ps1`, which it takes
from git history (the script was retired after the port). Run it with `pwsh`.

Layout:

- `crates/pcclean-core`: the engine (steps, rules, safety checks, logs).
- `crates/pcclean-cli`: the console exe.
- `app/`: the window (Svelte 5 + TypeScript in `src/`, the Tauri shell in `src-tauri/`).
