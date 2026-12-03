// Typed wrappers around the app's Tauri commands (see src-tauri/src/main.rs).

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Mode = "default" | "opt-in" | "opt-in (off)" | "report";

/** Why a row was left alone; the note says the same in words. */
export type Status = { kind: "running"; app: string };

export interface Row {
  category: string;
  step: string;
  mode: Mode;
  foundBytes: number | null;
  freedBytes: number | null;
  skipped: number | null;
  note: string;
  noTotal: boolean;
  needsAdmin: boolean;
  folders: string[];
  status: Status | null;
}

export interface ListedFile {
  path: string;
  bytes: number;
  ageUnix: number;
}

export interface Report {
  apply: boolean;
  rows: Row[];
  downloads: ListedFile[];
  freeBefore: Record<string, number>;
  freeAfter: Record<string, number>;
  notRun: string[];
  cancelled: boolean;
}

export interface Totals {
  foundBytes: number;
  freedBytes: number;
}

export type Kind = "scan" | "analyze" | "clean";

export interface Outcome {
  kind: Kind;
  report: Report;
  totals: Totals;
  admin: boolean;
  logPath: string;
  /** Fingerprint of the folder rules the run used; a clean sends the scan's back. */
  rulesDigest: string;
  ruleErrors: string[];
}

export interface Request {
  steps: string[];
  deepClean: boolean;
  olderThanDays: number;
  recycleOlderThanDays: number;
}

export interface Settings {
  selection: Request;
}

export interface StepInfo {
  name: string;
  label: string;
  /** One line under the step; empty for the steps whose hint the window builds from its options. */
  hint: string;
  admin: boolean;
  optIn: boolean;
  onDemand: boolean;
  reportOnly: boolean;
  /** Presets leave this step's tick alone (custom folders). */
  presetFree: boolean;
  /** Asks again just before it acts. */
  asksFirst: boolean;
  /** The console switch of an opt-in step (engine notes mention it). */
  cliFlag: string | null;
}

export interface Presets {
  quick: Request;
  standard: Request;
  deep: Request;
}

export interface Startup {
  admin: boolean;
  blocked: string | null;
  settings: Settings;
  presets: Presets;
  steps: StepInfo[];
  drives: Record<string, number>;
  logDir: string;
  rules: RulesView;
}

/** What a clean takes from its scan; never saved. */
export interface Picks {
  /** Downloads files left ticked; null = every listed file. */
  downloads: string[] | null;
  rulesDigest: string | null;
}

export interface CustomFolder {
  /** Empty for a new folder; made from the name when saved. */
  id: string;
  name: string;
  paths: string[];
  olderThanDays: number;
  enabled: boolean;
}

export interface RulesView {
  path: string;
  /** False when rules.json is not valid JSON: fix it by hand first. */
  editable: boolean;
  custom: CustomFolder[];
  errors: string[];
}

export type RunEvent =
  | { type: "begin"; step: string; index: number; total: number }
  | { type: "step"; text: string }
  | { type: "notice"; text: string }
  | { type: "finished"; step: string; rows: Row[] }
  | { type: "confirm"; title: string; details: string[] };

export const api = {
  startup: () => invoke<Startup>("startup"),
  drives: () => invoke<Record<string, number>>("drives"),
  run(kind: Kind, request: Request, picks: Picks | null, onEvent: (e: RunEvent) => void): Promise<Outcome> {
    const channel = new Channel<RunEvent>();
    channel.onmessage = onEvent;
    return invoke<Outcome>("run", { kind, request, picks, onEvent: channel });
  },
  cancel: () => invoke<void>("cancel"),
  answer: (yes: boolean) => invoke<boolean>("answer", { yes }),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  open: (path: string) => invoke<void>("open", { path }),
  rulesView: () => invoke<RulesView>("rules_view"),
  /** Rejects with the list of problems; nothing is saved then. */
  saveCustomFolders: (folders: CustomFolder[]) => invoke<RulesView>("save_custom_folders", { folders }),
  openRulesFile: () => invoke<void>("open_rules_file"),
  restartAsAdmin: (settings: Settings) => invoke<boolean>("restart_as_admin", { settings }),
  onClosing: (f: () => void): Promise<UnlistenFn> => listen("closing", f),
};
