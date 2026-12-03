import { describe, expect, it } from "vitest";

import type { Outcome, Presets, Request, Row, StepInfo } from "./api";
import {
  STEP_LABELS,
  applyPreset,
  cleanBlocker,
  cleanSummary,
  displayNote,
  driveChanges,
  formatSize,
  groupRows,
  matchPreset,
  replaceStepRows,
  reportRows,
  requestError,
  scanIsStale,
  selectedBytes,
  toggleStep,
} from "./model";

const NAMES = [
  "Temp", "Dumps", "WindowsUpdate", "DeliveryOptimization", "Npm", "Pnpm", "Pip", "Yarn", "Bun",
  "Go", "Conda", "Cargo", "NuGet", "VSCode", "Ipch", "Scoop", "Uv", "CapCut", "Downloads",
  "ShaderCache", "PreviousWindows", "Wsl", "Dism", "RecycleBin", "Report",
];
const ADMIN = ["WindowsUpdate", "DeliveryOptimization", "PreviousWindows", "Wsl", "Dism"];
const OPT_IN = ["Downloads", "ShaderCache", "PreviousWindows", "Wsl"];
const STEPS: StepInfo[] = NAMES.map((name) => ({
  name,
  admin: ADMIN.includes(name),
  optIn: OPT_IN.includes(name),
  onDemand: name === "Dism",
  reportOnly: name === "Report",
}));

function row(step: string, category: string, found: number | null, extra: Partial<Row> = {}): Row {
  return {
    category, step, mode: "default", foundBytes: found, freedBytes: null, skipped: null, note: "",
    noTotal: false, needsAdmin: false, folders: [], ...extra,
  };
}

function req(steps: string[], extra: Partial<Request> = {}): Request {
  return { steps, deepClean: false, olderThanDays: 90, recycleOlderThanDays: 0, ...extra };
}

const standard = NAMES.filter((n) => n !== "Report" && !OPT_IN.includes(n));
const PRESETS: Presets = {
  quick: req(standard.filter((n) => !ADMIN.includes(n))),
  standard: req(standard),
  deep: req([...standard, "ShaderCache"], { deepClean: true }),
};

describe("labels", () => {
  it("has a label for every engine step", () => {
    for (const n of NAMES) expect(STEP_LABELS[n], n).toBeTruthy();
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
    expect(displayNote("--shader-cache")).toBe("");
    expect(displayNote("--downloads; 3 cloud/link items skipped")).toBe("3 cloud/link items skipped");
    expect(displayNote("2 disks; found = file size, not reclaimable; --compact-wsl")).toBe(
      "2 disks; found = file size, not reclaimable",
    );
    expect(displayNote("docker builder prune, then --compact-wsl")).toBe(
      "docker builder prune, then WSL disk compaction",
    );
    expect(displayNote("needs admin")).toBe("needs admin");
    expect(displayNote("")).toBe("");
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
    expect(matchPreset(PRESETS.standard, PRESETS)).toBe("standard");
    expect(matchPreset(req([...PRESETS.quick.steps].reverse(), { olderThanDays: 30 }), PRESETS)).toBe("quick");
    expect(matchPreset(PRESETS.deep, PRESETS)).toBe("deep");
    expect(matchPreset({ ...PRESETS.deep, deepClean: false }, PRESETS)).toBe("custom");
    expect(matchPreset(toggleStep(PRESETS.standard, "Downloads", true), PRESETS)).toBe("custom");
  });

  it("applying a preset keeps the ages", () => {
    const r = applyPreset(req(["Temp"], { olderThanDays: 30, recycleOlderThanDays: 7 }), PRESETS.deep);
    expect(r.steps).toEqual(PRESETS.deep.steps);
    expect(r.steps).not.toBe(PRESETS.deep.steps);
    expect([r.deepClean, r.olderThanDays, r.recycleOlderThanDays]).toEqual([true, 30, 7]);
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

  it("offers Clean only after a complete scan made with the current options", () => {
    const a = req(["Temp", "Downloads"]);
    const scanned = (cancelled: boolean): Outcome => ({
      kind: "scan", admin: false, logPath: "x.log", totals: { foundBytes: 0, freedBytes: 0 },
      report: { apply: false, rows: [], downloads: [], freeBefore: {}, freeAfter: {}, notRun: [], cancelled },
    });
    expect(cleanBlocker(null, null, a)).toMatch(/Scan first/);
    expect(cleanBlocker(scanned(true), a, a)).toMatch(/cancelled/);
    expect(cleanBlocker(scanned(false), a, { ...a, olderThanDays: 7 })).toMatch(/Options changed/);
    expect(cleanBlocker(scanned(false), a, { ...a, deepClean: true })).toMatch(/Options changed/);
    expect(cleanBlocker(scanned(false), a, toggleStep(a, "Npm", true))).toBeNull();
    expect(cleanBlocker(scanned(false), a, a)).toBeNull();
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
    row("Downloads", "Downloads (>90 days)", 3000, { mode: "opt-in", noTotal: true }),
    row("Wsl", "WSL disk compaction", 5000, { mode: "opt-in", noTotal: true }),
  ];
  const scan: Outcome = {
    kind: "scan", admin: false, logPath: "x.log", totals: { foundBytes: 0, freedBytes: 0 },
    report: {
      apply: false, rows, freeBefore: {}, freeAfter: {}, notRun: [], cancelled: false,
      downloads: [
        { path: "C:\\d\\big.iso", bytes: 2000, ageUnix: 0 },
        { path: "C:\\d\\small.zip", bytes: 1000, ageUnix: 0 },
      ],
    },
  };

  it("lists what will happen, the Downloads files, admin skips and later questions", () => {
    const r = req(["Temp", "Downloads", "Wsl", "Report"]);
    const user = cleanSummary(r, STEPS, rows, scan, false);
    expect(user.labels).toEqual(["Temporary files", "Old Downloads", "WSL disk compaction"]);
    expect(user.bytes).toBe(100);
    expect(user.downloads).toEqual({
      count: 2, bytes: 3000, largest: ["2 KB  C:\\d\\big.iso", "1 KB  C:\\d\\small.zip"],
    });
    expect(user.adminSkipped).toEqual(["WSL disk compaction"]);
    expect(user.asks).toEqual([]);
    const admin = cleanSummary(r, STEPS, rows, scan, true);
    expect(admin.adminSkipped).toEqual([]);
    expect(admin.asks).toEqual(["WSL disk compaction"]);
    expect(cleanSummary(req(["Temp"]), STEPS, rows, scan, true).downloads).toBeNull();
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
