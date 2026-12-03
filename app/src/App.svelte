<script lang="ts">
  import { onMount } from "svelte";
  import { SvelteSet } from "svelte/reactivity";

  import {
    api,
    type CustomFolder,
    type Kind,
    type Outcome,
    type Picks,
    type Request,
    type Row,
    type RulesView,
    type RunEvent,
    type Startup,
  } from "./lib/api";
  import CustomFolders from "./lib/CustomFolders.svelte";
  import DownloadsList from "./lib/DownloadsList.svelte";
  import Modal from "./lib/Modal.svelte";
  import Results from "./lib/Results.svelte";
  import {
    applyPreset,
    cleanBlocker,
    cleanSummary,
    displayNote,
    formatSize,
    groupRows,
    label,
    matchPreset,
    pickedDownloads,
    presetFreeSteps,
    replaceStepRows,
    reportRows,
    requestError,
    scanIsStale,
    selectedBytes,
    stepHint,
    toggleStep,
    type CleanSummary,
    type PresetName,
  } from "./lib/model";

  interface Busy {
    kind: Kind;
    step: string | null;
    done: number;
    total: number;
    text: string;
    notice: string | null;
    cancelling: boolean;
  }

  const PRESET_NAMES = ["quick", "standard", "deep"] as const;
  const PRESET_TEXT: Record<(typeof PRESET_NAMES)[number], [string, string]> = {
    quick: ["Quick", "Default categories without admin steps or DISM: no UAC prompt"],
    standard: ["Standard", "The default categories (like the original script)"],
    deep: [
      "Deep",
      "Standard plus GPU shader caches, browser, app and thumbnail caches, and the deep uv / Cargo clean",
    ],
  };

  let boot = $state<Startup | null>(null);
  let request = $state<Request>({ steps: [], deepClean: false, olderThanDays: 90, recycleOlderThanDays: 0 });
  let rows = $state<Row[]>([]);
  let scan = $state<Outcome | null>(null);
  let scannedWith = $state<Request | null>(null);
  let cleaned = $state<Outcome | null>(null);
  let busy = $state<Busy | null>(null);
  let ask = $state<{ title: string; details: string[] } | null>(null);
  let summary = $state<CleanSummary | null>(null);
  let drives = $state<Record<string, number>>({});
  let error = $state<string | null>(null);
  let info = $state<string | null>(null);
  let closing = $state(false);
  let rulesView = $state<RulesView | null>(null);
  /** The custom folders were saved after the last scan. */
  let rulesEdited = $state(false);
  let editing = $state(false);
  let showFiles = $state(false);
  /** Downloads files the user unticked since the last scan (everything else is recycled). */
  const unticked = new SvelteSet<string>();

  const steps = $derived(boot?.steps ?? []);
  const order = $derived(steps.map((s) => s.name));
  const admin = $derived(boot?.admin ?? false);
  const blocked = $derived(boot?.blocked ?? null);
  const ticked = $derived(new Set(request.steps));
  const groups = $derived(boot ? groupRows(boot.steps, rows) : []);
  const reportOnly = $derived(reportRows(rows));
  const free = $derived(boot ? presetFreeSteps(boot.steps) : []);
  const preset = $derived<PresetName>(boot ? matchPreset(request, boot.presets, free) : "custom");
  const optionError = $derived(requestError(request));
  const stale = $derived(scanIsStale(scannedWith, request));
  const blocker = $derived(cleanBlocker(scan, scannedWith, request, rulesEdited));
  const downloadsDir = $derived(rows.find((r) => r.step === "Downloads")?.folders[0] ?? null);
  const selected = $derived(selectedBytes(rows, ticked));
  const tickedCount = $derived(
    boot ? boot.steps.filter((s) => !s.reportOnly && ticked.has(s.name)).length : 0,
  );
  const locked = $derived(busy !== null || blocked !== null || closing);

  onMount(() => {
    let unlisten: (() => void) | undefined;
    api
      .startup()
      .then((s) => {
        boot = s;
        rulesView = s.rules;
        request = s.settings.selection;
        lastSaved = JSON.stringify(s.settings.selection);
        drives = s.drives;
      })
      .catch((e) => (error = String(e)));
    api.onClosing(() => (closing = true)).then((u) => (unlisten = u));
    return () => unlisten?.();
  });

  // Remember the selection (debounced) whenever it changes.
  let lastSaved = "";
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const selection = $state.snapshot(request);
    const json = JSON.stringify(selection);
    if (!boot || json === lastSaved || requestError(selection)) return;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      lastSaved = json;
      api.saveSettings({ selection }).catch((e) => (error = String(e)));
    }, 400);
  });

  function onEvent(e: RunEvent) {
    if (!busy) return;
    switch (e.type) {
      case "begin":
        busy.step = e.step;
        busy.done = e.index;
        busy.total = e.total;
        busy.text = label(steps, e.step);
        break;
      case "step":
        busy.text = e.text;
        break;
      case "notice":
        busy.notice = e.text;
        break;
      case "finished":
        busy.done += 1;
        if (busy.kind !== "clean") rows = replaceStepRows(rows, e.step, e.rows, order);
        break;
      case "confirm":
        ask = { title: e.title, details: e.details };
        break;
    }
  }

  async function start(kind: Kind) {
    if (!boot || locked || optionError) return;
    error = null;
    info = null;
    const req = $state.snapshot(request);
    busy = { kind, step: null, done: 0, total: 0, text: "Starting…", notice: null, cancelling: false };
    const dism = () => rows.filter((r) => r.step === "Dism");
    // A clean recycles only the Downloads files still ticked, and only with the rules its scan saw.
    const picks: Picks | null =
      kind === "clean" && scan
        ? {
            downloads: pickedDownloads(scan.report.downloads, unticked).map((f) => f.path),
            rulesDigest: scan.rulesDigest,
          }
        : null;
    if (kind === "scan") rows = dism();
    try {
      const out = await api.run(kind, req, picks, onEvent);
      if (kind === "scan") {
        scan = out;
        scannedWith = req;
        rulesEdited = false;
        unticked.clear();
        rows = replaceStepRows(out.report.rows, "Dism", dism(), order);
        rulesView = await api.rulesView();
      } else if (kind === "analyze") {
        rows = replaceStepRows(rows, "Dism", out.report.rows, order);
      } else {
        cleaned = out;
        drives = await api.drives();
      }
      if (out.report.cancelled && kind !== "clean") info = "Cancelled: the remaining steps did not run.";
    } catch (e) {
      error = String(e);
    } finally {
      busy = null;
      ask = null;
    }
  }

  function reviewClean() {
    if (!boot || blocker) return;
    summary = cleanSummary($state.snapshot(request), boot.steps, rows, scan, admin, unticked);
  }

  async function openEditor() {
    error = null;
    try {
      rulesView = await api.rulesView();
      editing = true;
    } catch (e) {
      error = String(e);
    }
  }

  async function saveFolders(folders: CustomFolder[]) {
    rulesView = await api.saveCustomFolders(folders);
    // The sizes on screen were measured with the old folders.
    if (scan) rulesEdited = true;
    editing = false;
  }

  function openRulesFile() {
    api.openRulesFile().catch((e) => (error = String(e)));
  }

  function toggleFile(path: string, on: boolean) {
    if (on) unticked.delete(path);
    else unticked.add(path);
  }

  function setAllFiles(on: boolean) {
    if (on) unticked.clear();
    else for (const f of scan?.report.downloads ?? []) unticked.add(f.path);
  }

  function confirmClean() {
    summary = null;
    start("clean");
  }

  function cancelRun() {
    if (busy) busy.cancelling = true;
    ask = null;
    api.cancel();
  }

  function answerAsk(yes: boolean) {
    ask = null;
    api.answer(yes);
  }

  async function restartAdmin() {
    error = null;
    info = null;
    try {
      const restarted = await api.restartAsAdmin({ selection: $state.snapshot(request) });
      if (!restarted) info = "Administrator rights were declined; admin-only steps will be skipped.";
    } catch (e) {
      error = String(e);
    }
  }

  function openPath(path: string) {
    api.open(path).catch((e) => (error = String(e)));
  }

  function rescan() {
    cleaned = null;
    start("scan");
  }

  function onKey(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    if (ask) answerAsk(false);
    else if (summary) summary = null;
    else if (editing) editing = false;
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="app">
  <header>
    <div class="brand">
      <h1>PcClean</h1>
      {#if admin}
        <span class="badge admin">Administrator</span>
      {:else if boot}
        <button class="link" onclick={restartAdmin} disabled={locked}>Restart as admin</button>
      {/if}
      {#if boot}
        <button class="link" onclick={openEditor} disabled={locked}>Custom folders…</button>
      {/if}
    </div>
    <div class="drives">
      {#each Object.entries(drives) as [drive, free] (drive)}
        <span class="drive"><b>{drive}</b> {formatSize(free)} free</span>
      {/each}
    </div>
  </header>

  {#if blocked}<div class="banner error">{blocked}</div>{/if}
  {#if closing}<div class="banner warn">Stopping… PcClean closes when the current step finishes.</div>{/if}
  {#if error}<div class="banner error">{error}</div>{/if}
  {#if info}<div class="banner info">{info}</div>{/if}
  {#if rulesView?.errors.length}
    <div class="banner warn rules-errors">
      <div>
        {#each rulesView.errors as e, i (i)}<div>{e}</div>{/each}
      </div>
      <button class="link" onclick={openRulesFile}>Open rules.json</button>
    </div>
  {/if}

  {#if cleaned && boot}
    <main>
      <Results outcome={cleaned} {steps} logDir={boot.logDir} onOpen={openPath} onRescan={rescan} />
    </main>
  {:else if boot}
    <section class="toolbar">
      <div class="segmented" role="group" aria-label="Preset">
        {#each PRESET_NAMES as name (name)}
          <button
            class:active={preset === name}
            title={PRESET_TEXT[name][1]}
            disabled={locked}
            onclick={() => (request = applyPreset(request, boot!.presets[name], free))}>{PRESET_TEXT[name][0]}</button
          >
        {/each}
        <span class="custom" class:active={preset === "custom"}>Custom</span>
      </div>
      <label class="opt" title="uv: clean instead of prune; Cargo: the registry cache too">
        <input type="checkbox" bind:checked={request.deepClean} disabled={locked} /> Deep clean
      </label>
      <label class="opt">
        Downloads older than
        <input type="number" min="1" max="3650" bind:value={request.olderThanDays} disabled={locked} /> days
      </label>
      <label class="opt">
        Recycle Bin older than
        <input type="number" min="0" max="3650" bind:value={request.recycleOlderThanDays} disabled={locked} /> days
      </label>
      <span class="spacer"></span>
      <button class="primary" onclick={() => start("scan")} disabled={locked || optionError !== null}>
        {scan ? "Scan again" : "Scan"}
      </button>
    </section>
    {#if optionError}<div class="banner error">{optionError}</div>{/if}
    {#if stale}<div class="banner warn">Options changed since the last scan: scan again before cleaning.</div>{/if}

    <main>
      <ul class="steps">
        {#each groups as g (g.info.name)}
          {@const name = g.info.name}
          {@const hint = stepHint(g.info, request)}
          <li class="step" class:running={busy?.step === name} class:off={!ticked.has(name)}>
            <input
              type="checkbox"
              aria-label={label(steps, name)}
              checked={ticked.has(name)}
              disabled={locked}
              onchange={(e) => (request = toggleStep(request, name, e.currentTarget.checked))}
            />
            <div class="what">
              <div class="title">
                <span>{label(steps, name)}</span>
                {#if g.info.optIn}<span class="badge">opt-in</span>{/if}
                {#if g.info.admin && !admin}<span class="badge admin">admin</span>{/if}
                {#if busy?.step === name}<span class="spinner" aria-label="running"></span>{/if}
              </div>
              {#if hint}<div class="hint">{hint}</div>{/if}
              {#each g.rows as r, i (i)}
                {@const note = displayNote(r.note, steps)}
                <div class="row">
                  <span class="cat">{r.category}</span>
                  {#if note}<span class="note" class:warn={r.needsAdmin}>{note}</span>{/if}
                  {#if g.rows.length > 1}<span class="row-size">{formatSize(r.foundBytes)}</span>{/if}
                </div>
              {/each}
              {#if name === "Downloads" && scan && scan.report.downloads.length}
                {@const files = scan.report.downloads}
                <div class="row">
                  <button class="link small" onclick={() => (showFiles = !showFiles)}>
                    {showFiles ? "Hide files" : `Show ${files.length} files`}
                  </button>
                  {#if unticked.size}<span class="note">{unticked.size} unticked: kept</span>{/if}
                </div>
                {#if showFiles}
                  <DownloadsList
                    {files}
                    {unticked}
                    dir={downloadsDir}
                    disabled={locked}
                    onToggle={toggleFile}
                    onAll={setAllFiles}
                  />
                {/if}
              {/if}
              {#if name === "CustomFolders" && scan && g.rows.length === 0}
                <div class="row"><span class="note">No custom folders yet.</span></div>
              {/if}
              {#if g.info.onDemand && g.rows.length === 0}
                <div class="row"><span class="note">Not analyzed yet</span></div>
              {/if}
            </div>
            <div class="size">{formatSize(g.found)}</div>
            <div class="act">
              {#if name === "CustomFolders"}
                <button onclick={openEditor} disabled={locked}>Edit…</button>
              {/if}
              {#if name === "Downloads" && downloadsDir}
                <button onclick={() => openPath(downloadsDir)} title={downloadsDir}>Open folder</button>
              {/if}
              {#if g.info.onDemand}
                <button
                  onclick={() => start("analyze")}
                  disabled={locked || !admin}
                  title={admin ? "Run the DISM analysis now" : "Needs administrator rights"}>Analyze</button
                >
              {/if}
            </div>
          </li>
        {/each}
      </ul>

      {#if reportOnly.length}
        <h2 class="section">{label(steps, "Report")}</h2>
        <ul class="steps">
          {#each reportOnly as r, i (i)}
            <li class="step report">
              <span></span>
              <div class="what">
                <div class="title">{r.category}</div>
                <div class="hint">{displayNote(r.note, steps)}</div>
              </div>
              <div class="size">{formatSize(r.foundBytes)}</div>
              <div class="act">
                {#each r.folders as f, j (f)}
                  <button onclick={() => openPath(f)} title={f}>
                    {r.folders.length > 1 ? `Open folder ${j + 1}` : "Open folder"}
                  </button>
                {/each}
              </div>
            </li>
          {/each}
        </ul>
      {/if}
    </main>
  {:else if !error}
    <main><p class="muted">Loading…</p></main>
  {/if}

  <footer>
    {#if busy}
      <progress max={busy.total || 1} value={busy.done}></progress>
      <div class="progress-text">
        <span>{busy.cancelling ? "Stopping after the current step…" : busy.text}</span>
        {#if busy.notice}<span class="muted">{busy.notice}</span>{/if}
      </div>
      <button onclick={cancelRun} disabled={busy.cancelling}>Cancel</button>
    {:else if boot && !cleaned}
      <div class="progress-text">
        {#if blocker}
          <span class="muted">{blocker}</span>
        {:else}
          <span>Selected: <b>{formatSize(selected)}</b> in {tickedCount} categories</span>
        {/if}
      </div>
      <button
        class="primary danger"
        onclick={reviewClean}
        disabled={locked || blocker !== null || tickedCount === 0 || optionError !== null}>Clean selected…</button
      >
    {/if}
  </footer>
</div>

{#if summary}
  {@const s = summary}
  <Modal title="Clean the selected categories?">
    {#snippet children()}
      <p>
        {s.labels.length} categories, about <b>{formatSize(s.bytes)}</b> to free (sizes from the last scan).
      </p>
      <ul class="labels">
        {#each s.labels as l (l)}<li>{l}</li>{/each}
      </ul>
      {#if s.downloads}
        <div class="banner warn">
          <b>Old Downloads:</b>
          {s.downloads.count} files ({formatSize(s.downloads.bytes)}) older than {request.olderThanDays} days will be
          moved to the Recycle Bin.
          {#if s.downloads.unticked}{s.downloads.unticked} unticked files are kept.{/if}
          {#if s.downloads.largest.length}<pre class="details">{s.downloads.largest.join("\n")}</pre>{/if}
        </div>
      {/if}
      {#if s.customFolders.length}
        <div class="banner warn">
          <b>Deleted for good</b> (not to the Recycle Bin): the files in {s.customFolders.join(", ")}.
        </div>
      {/if}
      {#if s.running.length}
        <div class="banner warn">
          Open when scanned, so skipped unless you close them first: {s.running.join(", ")}.
        </div>
      {/if}
      {#if s.adminSkipped.length}
        <div class="banner warn">
          Need administrator rights and will be skipped: {s.adminSkipped.join(", ")}. Use “Restart as admin” to
          include them.
        </div>
      {/if}
      {#if s.asks.length}<p class="muted">{s.asks.join(" and ")} will ask again before acting.</p>{/if}
    {/snippet}
    {#snippet actions()}
      <button onclick={() => (summary = null)}>Cancel</button>
      <button class="primary danger" onclick={confirmClean}>Clean</button>
    {/snippet}
  </Modal>
{/if}

{#if editing && rulesView}
  <CustomFolders view={rulesView} onSave={saveFolders} onClose={() => (editing = false)} onOpenFile={openRulesFile} />
{/if}

{#if ask}
  {@const a = ask}
  <Modal title={a.title} tone="warning">
    {#snippet children()}
      {#if a.details.length}<pre class="details">{a.details.join("\n")}</pre>{/if}
      <p class="muted">Continue only if that is fine now. “Skip this” leaves this category alone.</p>
    {/snippet}
    {#snippet actions()}
      <button onclick={() => answerAsk(false)}>Skip this</button>
      <button class="primary danger" onclick={() => answerAsk(true)}>Continue</button>
    {/snippet}
  </Modal>
{/if}
