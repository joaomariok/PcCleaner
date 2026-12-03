// Pure view logic (no Tauri calls), so it can be tested with vitest.

import type { ListedFile, Outcome, Presets, Request, Row, StepInfo } from "./api";

export const STEP_LABELS: Record<string, string> = {
  Temp: "Temporary files",
  Dumps: "Crash dumps and error reports",
  WindowsUpdate: "Windows Update cache",
  DeliveryOptimization: "Delivery Optimization cache",
  Npm: "npm cache",
  Pnpm: "pnpm store",
  Pip: "pip cache",
  Yarn: "Yarn cache",
  Bun: "Bun cache",
  Go: "Go build cache",
  Conda: "Conda packages",
  Cargo: "Cargo registry",
  NuGet: "NuGet caches",
  VSCode: "VS Code caches",
  Ipch: "C++ IntelliSense cache",
  Scoop: "Scoop cache and old versions",
  Uv: "uv cache",
  CapCut: "CapCut old versions",
  BrowserCache: "Browser caches",
  AppCache: "App caches",
  Thumbnails: "Thumbnail cache",
  CustomFolders: "Custom folders",
  Downloads: "Old Downloads",
  ShaderCache: "GPU shader caches",
  PreviousWindows: "Previous Windows installation",
  Wsl: "WSL disk compaction",
  Dism: "Windows component store (DISM)",
  RecycleBin: "Recycle Bin",
  Report: "Not cleaned: manage these yourself",
};

/** One-line explanation shown under opt-in and slow steps. */
export function stepHint(step: string, request: Request): string {
  switch (step) {
    case "BrowserCache":
      return "Chrome, Edge, Brave and Firefox: cached pages and scripts only, never cookies or logins. A browser that is open is skipped.";
    case "AppCache":
      return "Discord, Slack and Teams caches. An app that is open is skipped.";
    case "Thumbnails":
      return "Explorer rebuilds thumbnails as you browse; files it has open are skipped.";
    case "CustomFolders":
      return "Your own folders, deleted permanently (not to the Recycle Bin). Edit them with Custom folders.";
    case "Downloads":
      return `Moves files older than ${request.olderThanDays} days to the Recycle Bin.`;
    case "ShaderCache":
      return "Games and apps rebuild these; the first start after cleaning is slower.";
    case "PreviousWindows":
      return "Removes the option to roll back to the previous Windows version.";
    case "Wsl":
      return "Shuts down WSL and every distro, then compacts their virtual disks.";
    case "Dism":
      return "Analysis takes several minutes; the cleanup itself 10-30 minutes.";
    case "RecycleBin":
      return request.recycleOlderThanDays > 0
        ? `Empties items deleted more than ${request.recycleOlderThanDays} days ago.`
        : "Empties it completely.";
    default:
      return "";
  }
}

export const label = (step: string): string => STEP_LABELS[step] ?? step;

const KB = 1024;
const MB = KB * 1024;
const GB = MB * 1024;

/** `—` when not measured; KB / MB / GB otherwise (binary units, like Explorer). */
export function formatSize(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined) return "—";
  const sign = bytes < 0 ? "-" : "";
  const b = Math.abs(bytes);
  if (b === 0) return "0 B";
  if (b < MB) return `${sign}${Math.max(1, Math.round(b / KB))} KB`;
  if (b < GB) return `${sign}${(b / MB).toFixed(1)} MB`;
  return `${sign}${(b / GB).toFixed(2)} GB`;
}

// The engine's notes name the CLI flags; in the window the checkbox is the flag.
const FLAG_NAMES: Record<string, string> = {
  "--downloads": "Old Downloads",
  "--shader-cache": "GPU shader caches",
  "--remove-previous-windows": "Previous Windows installation",
  "--compact-wsl": "WSL disk compaction",
  "--deep-clean": "Deep clean",
};

export function displayNote(note: string): string {
  const parts = note
    .split("; ")
    .map((p) => p.trim())
    .filter((p) => p !== "" && !(p in FLAG_NAMES));
  return parts
    .join("; ")
    .replace(/--[a-z][a-z-]*/g, (flag) => FLAG_NAMES[flag] ?? flag);
}

export interface Group {
  info: StepInfo;
  rows: Row[];
  /** Sum of the rows' found sizes; null while nothing was measured. */
  found: number | null;
}

/** Steps in run order with their rows; the report-only step is left out (see reportRows). */
export function groupRows(steps: StepInfo[], rows: Row[]): Group[] {
  return steps
    .filter((s) => !s.reportOnly)
    .map((info) => {
      const mine = rows.filter((r) => r.step === info.name);
      const measured = mine.filter((r) => r.foundBytes !== null);
      return {
        info,
        rows: mine,
        found: measured.length ? measured.reduce((a, r) => a + (r.foundBytes ?? 0), 0) : null,
      };
    });
}

export const reportRows = (rows: Row[]): Row[] => rows.filter((r) => r.mode === "report");

/** Replaces one step's rows (live progress, or a DISM analysis after the scan), keeping run order. */
export function replaceStepRows(rows: Row[], step: string, fresh: Row[], order: string[]): Row[] {
  const rest = rows.filter((r) => r.step !== step);
  const all = [...rest, ...fresh];
  const pos = (s: string) => {
    const i = order.indexOf(s);
    return i < 0 ? order.length : i;
  };
  return all
    .map((r, i) => ({ r, i }))
    .sort((a, b) => pos(a.r.step) - pos(b.r.step) || a.i - b.i)
    .map((x) => x.r);
}

/** What a clean of the ticked steps would free, by the engine's total rules. */
export function selectedBytes(rows: Row[], ticked: Set<string>): number {
  return rows
    .filter((r) => ticked.has(r.step) && r.mode !== "report" && !r.noTotal)
    .reduce((a, r) => a + (r.foundBytes ?? 0), 0);
}

export type PresetName = keyof Presets | "custom";

const sameSteps = (a: string[], b: string[]) =>
  a.length === b.length && a.every((s) => b.includes(s));

/** Steps whose tick presets leave alone (the user's custom folders). */
export const presetFreeSteps = (steps: StepInfo[]): string[] =>
  steps.filter((s) => s.presetFree).map((s) => s.name);

/** The preset whose ticks and deep-clean match; ages and preset-free ticks are separate options. */
export function matchPreset(request: Request, presets: Presets, free: string[]): PresetName {
  const own = (steps: string[]) => steps.filter((s) => !free.includes(s));
  for (const name of ["quick", "standard", "deep"] as const) {
    const p = presets[name];
    if (p.deepClean === request.deepClean && sameSteps(own(p.steps), own(request.steps))) return name;
  }
  return "custom";
}

export function applyPreset(request: Request, preset: Request, free: string[]): Request {
  const steps = [
    ...preset.steps.filter((s) => !free.includes(s)),
    ...request.steps.filter((s) => free.includes(s)),
  ];
  return { ...request, steps, deepClean: preset.deepClean };
}

export function toggleStep(request: Request, step: string, on: boolean): Request {
  const steps = request.steps.filter((s) => s !== step);
  if (on) steps.push(step);
  return { ...request, steps };
}

/** Error text for invalid options, or null. */
export function requestError(request: Request): string | null {
  const ok = (n: number, min: number) => Number.isInteger(n) && n >= min && n <= 3650;
  if (!ok(request.olderThanDays, 1)) return "Downloads age must be a whole number from 1 to 3650 days.";
  if (!ok(request.recycleOlderThanDays, 0))
    return "Recycle Bin age must be a whole number from 0 to 3650 days.";
  return null;
}

/** A scan measured with other options than the current ones shows stale sizes. */
export function scanIsStale(scannedWith: Request | null, current: Request): boolean {
  if (!scannedWith) return false;
  return (
    scannedWith.deepClean !== current.deepClean ||
    scannedWith.olderThanDays !== current.olderThanDays ||
    scannedWith.recycleOlderThanDays !== current.recycleOlderThanDays
  );
}

/**
 * Why Clean is not offered yet, or null. The confirmation shows what the scan found (the Downloads
 * files above all), so a clean needs a complete scan made with the current options and rules.
 */
export function cleanBlocker(
  scan: Outcome | null,
  scannedWith: Request | null,
  current: Request,
  rulesEdited: boolean,
): string | null {
  if (!scan) return "Scan first to see what each category would free. Nothing is deleted by a scan.";
  if (scan.report.cancelled) return "The last scan was cancelled: scan again before cleaning.";
  if (scanIsStale(scannedWith, current)) return "Options changed since the last scan: scan again before cleaning.";
  if (rulesEdited) return "Custom folders changed since the last scan: scan again before cleaning.";
  return null;
}

/** The Downloads files a clean would recycle: the ticked ones (all when nothing was unticked). */
export function pickedDownloads(files: ListedFile[], unticked: Set<string>): ListedFile[] {
  return files.filter((f) => !unticked.has(f.path));
}

/** Whole days since `ageUnix` (seconds), at `nowMs`. */
export function ageDays(ageUnix: number, nowMs: number): number {
  return Math.max(0, Math.floor((nowMs / 1000 - ageUnix) / 86_400));
}

/** `path` relative to `dir` when it is inside it. */
export function relativeTo(path: string, dir: string | null): string {
  if (!dir) return path;
  const prefix = dir.endsWith("\\") ? dir : `${dir}\\`;
  return path.toLowerCase().startsWith(prefix.toLowerCase()) ? path.slice(prefix.length) : path;
}

export interface CleanSummary {
  labels: string[];
  bytes: number;
  /** Old Downloads that will go to the Recycle Bin (the ticked ones), when Downloads is ticked. */
  downloads: { count: number; bytes: number; largest: string[]; unticked: number } | null;
  /** Custom folders that will be emptied for good (not to the Recycle Bin). */
  customFolders: string[];
  /** Rule rows whose app was open at scan time: skipped unless it is closed first. */
  running: string[];
  /** Ticked steps that need admin and will be skipped. */
  adminSkipped: string[];
  /** Ticked steps that will ask again before acting. */
  asks: string[];
}

export function cleanSummary(
  request: Request,
  steps: StepInfo[],
  rows: Row[],
  scan: Outcome | null,
  admin: boolean,
  unticked: Set<string>,
): CleanSummary {
  const ticked = steps.filter((s) => !s.reportOnly && request.steps.includes(s.name));
  const names = new Set(ticked.map((s) => s.name));
  const all = scan?.report.downloads ?? [];
  const dl = pickedDownloads(all, unticked);
  const mine = (step: string) => rows.filter((r) => r.step === step && names.has(step));
  return {
    labels: ticked.map((s) => label(s.name)),
    bytes: selectedBytes(rows, names),
    downloads: names.has("Downloads")
      ? {
          count: dl.length,
          bytes: dl.reduce((a, f) => a + f.bytes, 0),
          largest: dl.slice(0, 5).map((f) => `${formatSize(f.bytes)}  ${f.path}`),
          unticked: all.length - dl.length,
        }
      : null,
    customFolders: mine("CustomFolders")
      .filter((r) => r.folders.length > 0)
      .map((r) => r.category),
    running: ["BrowserCache", "AppCache", "Thumbnails", "CustomFolders"]
      .flatMap(mine)
      .filter((r) => / is running: close it/.test(r.note))
      .map((r) => r.category),
    adminSkipped: admin ? [] : ticked.filter((s) => s.admin).map((s) => label(s.name)),
    asks: admin
      ? ticked.filter((s) => s.name === "PreviousWindows" || s.name === "Wsl").map((s) => label(s.name))
      : [],
  };
}

export interface DriveChange {
  drive: string;
  before: number | null;
  after: number | null;
}

export function driveChanges(before: Record<string, number>, after: Record<string, number>): DriveChange[] {
  const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])].sort();
  return keys.map((drive) => ({ drive, before: before[drive] ?? null, after: after[drive] ?? null }));
}
