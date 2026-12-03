<script lang="ts">
  import type { Outcome, StepInfo } from "./api";
  import { displayNote, driveChanges, formatSize } from "./model";

  let {
    outcome,
    steps,
    logDir,
    onOpen,
    onRescan,
  }: {
    outcome: Outcome;
    steps: StepInfo[];
    logDir: string;
    onOpen: (path: string) => void;
    onRescan: () => void;
  } = $props();

  const changes = $derived(driveChanges(outcome.report.freeBefore, outcome.report.freeAfter));
</script>

<section class="results">
  <h2>{outcome.report.cancelled ? "Clean cancelled" : "Clean finished"}</h2>
  <p class="freed">Freed <b>{formatSize(outcome.totals.freedBytes)}</b></p>
  {#if outcome.report.cancelled}
    <div class="banner warn">Cancelled: the remaining steps did not run.</div>
  {/if}

  <table>
    <thead>
      <tr><th>Category</th><th class="num">Found</th><th class="num">Freed</th><th>Note</th></tr>
    </thead>
    <tbody>
      {#each outcome.report.rows as r, i (i)}
        <tr>
          <td>{r.category}</td>
          <td class="num">{formatSize(r.foundBytes)}</td>
          <td class="num">{formatSize(r.freedBytes)}</td>
          <td class="note">
            {displayNote(r.note, steps)}{#if r.skipped}<span class="muted"> · {r.skipped} skipped (in use)</span>{/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>

  <h3>Free space</h3>
  <ul class="drive-changes">
    {#each changes as c (c.drive)}
      <li>
        <b>{c.drive}</b>
        {formatSize(c.before)} → {formatSize(c.after)}
        {#if c.before !== null && c.after !== null}
          <span class="muted">({c.after >= c.before ? "+" : ""}{formatSize(c.after - c.before)})</span>
        {/if}
      </li>
    {/each}
  </ul>

  <div class="row-actions">
    <button onclick={() => onOpen(outcome.logPath)}>Open log</button>
    <button onclick={() => onOpen(logDir)}>Open log folder</button>
    <button class="primary" onclick={onRescan}>Scan again</button>
  </div>
  <p class="muted small">{outcome.logPath}</p>
</section>
