// Typed wrappers around the app's Tauri commands (see src-tauri/src/main.rs).

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Mode = "default" | "opt-in" | "opt-in (off)" | "report";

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
  admin: boolean;
  optIn: boolean;
  onDemand: boolean;
  reportOnly: boolean;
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
  run(kind: Kind, request: Request, onEvent: (e: RunEvent) => void): Promise<Outcome> {
    const channel = new Channel<RunEvent>();
    channel.onmessage = onEvent;
    return invoke<Outcome>("run", { kind, request, onEvent: channel });
  },
  cancel: () => invoke<void>("cancel"),
  answer: (yes: boolean) => invoke<boolean>("answer", { yes }),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  open: (path: string) => invoke<void>("open", { path }),
  restartAsAdmin: (settings: Settings) => invoke<boolean>("restart_as_admin", { settings }),
  onClosing: (f: () => void): Promise<UnlistenFn> => listen("closing", f),
};
