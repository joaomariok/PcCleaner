import { describe, expect, it } from "vitest";

import type { Outcome, Presets, Request, Row, StepInfo } from "./api";
import {
  ageDays,
  applyPreset,
  cleanBlocker,
  cleanSummary,
  displayNote,
  driveChanges,
  formatSize,
  groupRows,
  label,
  matchPreset,
  pickedDownloads,
  presetFreeSteps,
  relativeTo,
  replaceStepRows,
  reportRows,
  requestError,
  scanIsStale,
  selectedBytes,
  stepHint,
  toggleStep,
} from "./model";

function info(name: string, label: string, extra: Partial<StepInfo> = {}): StepInfo {
  return {
    name, label, hint: "", admin: false, optIn: false, onDemand: false, reportOnly: false, presetFree: false,
    asksFirst: false, cliFlag: null, ...extra,
  };
}

// A few steps shaped like the engine's (the engine's own list is checked by its Rust tests).
const STEPS: StepInfo[] = [
  info("Temp", "Temporary files"),
  info("WindowsUpdate", "Windows Update cache", { admin: true }),
  info("Npm", "npm cache"),
  info("Pip", "pip cache"),
  info("BrowserCache", "Browser caches", { optIn: true, cliFlag: "--browser-cache" }),
  info("CustomFolders", "Custom folders", { optIn: true, presetFree: true, cliFlag: "--custom-folders" }),
  info("Downloads", "Old Downloads", { optIn: true, cliFlag: "--downloads" }),
  info("ShaderCache", "GPU shader caches", { optIn: true, cliFlag: "--shader-cache", hint: "Games rebuild these." }),
  info("Wsl", "WSL disk compaction", { optIn: true, admin: true, asksFirst: true, cliFlag: "--compact-wsl" }),
  info("Dism", "Windows component store (DISM)", { admin: true, onDemand: true }),
  info("RecycleBin", "Recycle Bin"),
  info("Report", "Not cleaned: manage these yourself", { reportOnly: true }),
];
const NAMES = STEPS.map((s) => s.name);
const FREE = ["CustomFolders"];

function row(step: string, category: string, found: number | null, extra: Partial<Row> = {}): Row {
  return {
    category, step, mode: "default", foundBytes: found, freedBytes: null, skipped: null, note: "",
    noTotal: false, needsAdmin: false, folders: [], status: null, ...extra,
  };
}

function req(steps: string[], extra: Partial<Request> = {}): Request {
  return { steps, deepClean: false, olderThanDays: 90, recycleOlderThanDays: 0, ...extra };
}

const standard = STEPS.filter((s) => !s.reportOnly && !s.optIn);
const PRESETS: Presets = {
  quick: req(standard.filter((s) => !s.admin).map((s) => s.name)),
  standard: req(standard.map((s) => s.name)),
  deep: req([...standard.map((s) => s.name), "BrowserCache", "ShaderCache"], { deepClean: true }),
};

describe("labels and hints", () => {
  it("come from the engine's step list, except the hints the ages decide", () => {
    expect(label(STEPS, "Wsl")).toBe("WSL disk compaction");
    expect(label(STEPS, "Unknown")).toBe("Unknown");
    expect(stepHint(STEPS[7], req([]))).toBe("Games rebuild these.");
    expect(stepHint(STEPS[0], req([]))).toBe("");
    expect(stepHint(info("Downloads", "Old Downloads"), req([], { olderThanDays: 30 }))).toBe(
      "Moves files older than 30 days to the Recycle Bin.",
    );
    const bin = info("RecycleBin", "Recycle Bin");
    expect(stepHint(bin, req([]))).toBe("Empties it completely.");
    expect(stepHint(bin, req([], { recycleOlderThanDays: 7 }))).toBe("Empties items deleted more than 7 days ago.");
  });
});

describe("formatSize", () => {
  it("formats like Explorer and keeps the sign of negative freed sizes", () => {
    expect(formatSize(null)).toBe("—");
    expect(formatSize(0)).toBe("0 B");
    expect(formatSize(10)).toBe("1 KB");
    expect(formatSize(512 * 1024)).toBe("512 KB");
    expect(formatSize(1.5 * 1024 * 1024)).toBe("1.5 MB");
    expect(formatSize(2.25 * 1024 ** 3)).toBe("2.25 GB");
    expect(formatSize(-3 * 1024 * 1024)).toBe("-3.0 MB");
  });
});

describe("displayNote", () => {
  it("drops CLI flag hints and names flags mentioned in sentences", () => {
    expect(displayNote("--shader-cache", STEPS)).toBe("");
    expect(displayNote("--downloads; 3 cloud/link items skipped", STEPS)).toBe("3 cloud/link items skipped");
    expect(displayNote("2 disks; found = file size, not reclaimable; --compact-wsl", STEPS)).toBe(
      "2 disks; found = file size, not reclaimable",
    );
    expect(displayNote("docker builder prune, then --compact-wsl", STEPS)).toBe(
      "docker builder prune, then WSL disk compaction",
    );
    expect(displayNote("needs admin", STEPS)).toBe("needs admin");
    expect(displayNote("", STEPS)).toBe("");
  });
});

describe("grouping", () => {
  const rows = [
    row("Temp", "User temp (>2 days)", 100),
    row("Temp", "Windows temp (>2 days)", null, { needsAdmin: true, note: "needs admin" }),
    row("Npm", "npm cache", 50),
    row("Report", "Gradle", 900, { mode: "report", folders: ["C:\\g"] }),
  ];

  it("groups rows by step in run order without the report step", () => {
    const g = groupRows(STEPS, rows);
    expect(g.map((x) => x.info.name)).toEqual(NAMES.filter((n) => n !== "Report"));
    expect(g[0].rows).toHaveLength(2);
    expect(g[0].found).toBe(100);
    expect(g.find((x) => x.info.name === "Pip")!.found).toBeNull();
    expect(reportRows(rows).map((r) => r.category)).toEqual(["Gradle"]);
  });

  it("replaces one step's rows and keeps run order", () => {
    const fresh = [row("Dism", "Component store (DISM)", null, { note: "recommended: Yes" })];
    const merged = replaceStepRows(rows, "Dism", fresh, NAMES);
    expect(merged.map((r) => r.step)).toEqual(["Temp", "Temp", "Npm", "Dism", "Report"]);
    const again = replaceStepRows(merged, "Temp", [row("Temp", "User temp (>2 days)", 5)], NAMES);
    expect(again.map((r) => r.category)).toEqual([
      "User temp (>2 days)", "npm cache", "Component store (DISM)", "Gradle",
    ]);
  });

  it("counts only ticked, cleanable rows like the engine's total", () => {
    const more = [
      ...rows,
      row("Downloads", "Downloads (>90 days)", 1000, { mode: "opt-in (off)", noTotal: true }),
      row("ShaderCache", "GPU shader caches", 30, { mode: "opt-in (off)" }),
    ];
    expect(selectedBytes(more, new Set(["Temp", "Npm"]))).toBe(150);
    expect(selectedBytes(more, new Set(["Temp", "Report", "Downloads"]))).toBe(100);
    // A ticked opt-in counts even if it was scanned while off.
    expect(selectedBytes(more, new Set(["ShaderCache"]))).toBe(30);
  });
});

describe("presets", () => {
  it("recognises presets by ticks and deep clean, whatever the order or ages", () => {
    expect(matchPreset(PRESETS.standard, PRESETS, FREE)).toBe("standard");
    expect(matchPreset(req([...PRESETS.quick.steps].reverse(), { olderThanDays: 30 }), PRESETS, FREE)).toBe("quick");
    expect(matchPreset(PRESETS.deep, PRESETS, FREE)).toBe("deep");
    expect(matchPreset({ ...PRESETS.deep, deepClean: false }, PRESETS, FREE)).toBe("custom");
    expect(matchPreset(toggleStep(PRESETS.standard, "Downloads", true), PRESETS, FREE)).toBe("custom");
  });

  it("applying a preset keeps the ages", () => {
    const r = applyPreset(req(["Temp"], { olderThanDays: 30, recycleOlderThanDays: 7 }), PRESETS.deep, FREE);
    expect(r.steps).toEqual(PRESETS.deep.steps);
    expect(r.steps).not.toBe(PRESETS.deep.steps);
    expect([r.deepClean, r.olderThanDays, r.recycleOlderThanDays]).toEqual([true, 30, 7]);
  });

  it("leaves the custom folders tick alone, both ways", () => {
    expect(presetFreeSteps(STEPS)).toEqual(["CustomFolders"]);
    const mine = toggleStep(PRESETS.quick, "CustomFolders", true);
    expect(matchPreset(mine, PRESETS, FREE)).toBe("quick");
    const deep = applyPreset(mine, PRESETS.deep, FREE);
    expect(deep.steps).toContain("CustomFolders");
    expect(matchPreset(deep, PRESETS, FREE)).toBe("deep");
    const standard = applyPreset(PRESETS.deep, PRESETS.standard, FREE);
    expect(standard.steps).not.toContain("CustomFolders");
    expect(standard.steps).not.toContain("BrowserCache");
  });

  it("toggles one step", () => {
    expect(toggleStep(req(["Temp"]), "Npm", true).steps).toEqual(["Temp", "Npm"]);
    expect(toggleStep(req(["Temp", "Npm"]), "Temp", false).steps).toEqual(["Npm"]);
    expect(toggleStep(req(["Temp"]), "Temp", true).steps).toEqual(["Temp"]);
  });
});

describe("options", () => {
  it("validates the ages like the engine", () => {
    expect(requestError(req([]))).toBeNull();
    expect(requestError(req([], { olderThanDays: 0 }))).toMatch(/Downloads/);
    expect(requestError(req([], { olderThanDays: 3651 }))).toMatch(/Downloads/);
    expect(requestError(req([], { olderThanDays: 1.5 }))).toMatch(/Downloads/);
    expect(requestError(req([], { olderThanDays: Number.NaN }))).toMatch(/Downloads/);
    expect(requestError(req([], { recycleOlderThanDays: -1 }))).toMatch(/Recycle/);
    expect(requestError(req([], { recycleOlderThanDays: 0 }))).toBeNull();
  });

  it("offers Clean only after a complete scan made with the current options and rules", () => {
    const a = req(["Temp", "Downloads"]);
    const scanned = (cancelled: boolean): Outcome => ({
      kind: "scan", admin: false, logPath: "x.log", totals: { foundBytes: 0, freedBytes: 0 },
      report: { apply: false, rows: [], downloads: [], freeBefore: {}, freeAfter: {}, notRun: [], cancelled },
      rulesDigest: "d", ruleErrors: [],
    });
    expect(cleanBlocker(null, null, a, false)).toMatch(/Scan first/);
    expect(cleanBlocker(scanned(true), a, a, false)).toMatch(/cancelled/);
    expect(cleanBlocker(scanned(false), a, { ...a, olderThanDays: 7 }, false)).toMatch(/Options changed/);
    expect(cleanBlocker(scanned(false), a, { ...a, deepClean: true }, false)).toMatch(/Options changed/);
    expect(cleanBlocker(scanned(false), a, a, true)).toMatch(/Custom folders changed/);
    expect(cleanBlocker(scanned(false), a, toggleStep(a, "Npm", true), false)).toBeNull();
    expect(cleanBlocker(scanned(false), a, a, false)).toBeNull();
  });

  it("marks a scan stale when an option that changes sizes changed", () => {
    const a = req(["Temp"]);
    expect(scanIsStale(null, a)).toBe(false);
    expect(scanIsStale(a, toggleStep(a, "Npm", true))).toBe(false);
    expect(scanIsStale(a, { ...a, deepClean: true })).toBe(true);
    expect(scanIsStale(a, { ...a, olderThanDays: 30 })).toBe(true);
    expect(scanIsStale(a, { ...a, recycleOlderThanDays: 5 })).toBe(true);
  });
});

describe("cleanSummary", () => {
  const rows = [
    row("Temp", "User temp (>2 days)", 100),
    row("BrowserCache", "Chrome cache", 40, {
      mode: "opt-in", note: "chrome is running: close it before cleaning", status: { kind: "running", app: "chrome" },
    }),
    // Says "is running" in words only: the summary goes by the status, not the note.
    row("BrowserCache", "Edge cache (old)", null, { mode: "opt-in", note: "msedge is running: close it before cleaning" }),
    row("BrowserCache", "Edge cache", 20, { mode: "opt-in" }),
    row("CustomFolders", "Old builds", 7, { mode: "opt-in", folders: ["D:\\b"] }),
    row("CustomFolders", "Gone", null, { mode: "opt-in", note: "folder not found" }),
    row("Downloads", "Downloads (>90 days)", 3000, { mode: "opt-in", noTotal: true }),
    row("Wsl", "WSL disk compaction", 5000, { mode: "opt-in", noTotal: true }),
  ];
  const scan: Outcome = {
    kind: "scan", admin: false, logPath: "x.log", totals: { foundBytes: 0, freedBytes: 0 },
    rulesDigest: "d", ruleErrors: [],
    report: {
      apply: false, rows, freeBefore: {}, freeAfter: {}, notRun: [], cancelled: false,
      downloads: [
        { path: "C:\\d\\big.iso", bytes: 2000, ageUnix: 0 },
        { path: "C:\\d\\small.zip", bytes: 1000, ageUnix: 0 },
      ],
    },
  };
  const none = new Set<string>();

  it("lists what will happen, the Downloads files, admin skips and later questions", () => {
    const r = req(["Temp", "Downloads", "Wsl", "Report"]);
    const user = cleanSummary(r, STEPS, rows, scan, false, none);
    expect(user.labels).toEqual(["Temporary files", "Old Downloads", "WSL disk compaction"]);
    expect(user.bytes).toBe(100);
    expect(user.downloads).toEqual({
      count: 2, bytes: 3000, largest: ["2 KB  C:\\d\\big.iso", "1 KB  C:\\d\\small.zip"], unticked: 0,
    });
    expect(user.adminSkipped).toEqual(["WSL disk compaction"]);
    expect(user.asks).toEqual([]);
    expect([user.customFolders, user.running]).toEqual([[], []]);
    const admin = cleanSummary(r, STEPS, rows, scan, true, none);
    expect(admin.adminSkipped).toEqual([]);
    expect(admin.asks).toEqual(["WSL disk compaction"]);
    expect(cleanSummary(req(["Temp"]), STEPS, rows, scan, true, none).downloads).toBeNull();
  });

  it("counts only the ticked Downloads files", () => {
    const s = cleanSummary(req(["Downloads"]), STEPS, rows, scan, false, new Set(["C:\\d\\big.iso"]));
    expect(s.downloads).toEqual({ count: 1, bytes: 1000, largest: ["1 KB  C:\\d\\small.zip"], unticked: 1 });
  });

  it("names the custom folders deleted for good and the apps that are still open", () => {
    const s = cleanSummary(req(["BrowserCache", "CustomFolders"]), STEPS, rows, scan, false, none);
    expect(s.labels).toEqual(["Browser caches", "Custom folders"]);
    expect(s.bytes).toBe(67);
    expect(s.customFolders).toEqual(["Old builds"]);
    expect(s.running).toEqual(["Chrome cache"]);
    expect(cleanSummary(req(["Temp"]), STEPS, rows, scan, false, none).running).toEqual([]);
  });
});

describe("Downloads list", () => {
  const files = [
    { path: "C:\\Users\\me\\Downloads\\a.iso", bytes: 3, ageUnix: 0 },
    { path: "C:\\Users\\me\\Downloads\\sub\\b.zip", bytes: 2, ageUnix: 0 },
  ];

  it("picks every file not unticked", () => {
    expect(pickedDownloads(files, new Set())).toEqual(files);
    expect(pickedDownloads(files, new Set([files[0].path]))).toEqual([files[1]]);
  });

  it("shows paths relative to the Downloads folder and ages in days", () => {
    expect(relativeTo(files[1].path, "C:\\Users\\me\\downloads")).toBe("sub\\b.zip");
    expect(relativeTo(files[1].path, "C:\\Users\\me\\Downloads\\")).toBe("sub\\b.zip");
    expect(relativeTo("D:\\x.txt", "C:\\Users\\me\\Downloads")).toBe("D:\\x.txt");
    expect(relativeTo("D:\\x.txt", null)).toBe("D:\\x.txt");
    expect(ageDays(0, 3 * 86_400_000 + 5)).toBe(3);
    expect(ageDays(100, 0)).toBe(0);
  });
});

describe("driveChanges", () => {
  it("pairs free space before and after per drive", () => {
    expect(driveChanges({ "C:": 10, "D:": 5 }, { "C:": 12, "E:": 1 })).toEqual([
      { drive: "C:", before: 10, after: 12 },
      { drive: "D:", before: 5, after: null },
      { drive: "E:", before: null, after: 1 },
    ]);
  });
});
