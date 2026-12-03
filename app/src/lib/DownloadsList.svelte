<script lang="ts">
  import type { ListedFile } from "./api";
  import { ageDays, formatSize, pickedDownloads, relativeTo } from "./model";

  let {
    files,
    unticked,
    dir,
    disabled,
    onToggle,
    onAll,
  }: {
    files: ListedFile[];
    unticked: Set<string>;
    /** The Downloads folder, to show shorter paths. */
    dir: string | null;
    disabled: boolean;
    onToggle: (path: string, on: boolean) => void;
    onAll: (on: boolean) => void;
  } = $props();

  const picked = $derived(pickedDownloads(files, unticked));
  const now = Date.now();
</script>

<div class="files">
  <div class="files-head">
    <span>
      {picked.length} of {files.length} files ticked ({formatSize(picked.reduce((a, f) => a + f.bytes, 0))}). Untick
      the ones to keep.
    </span>
    <span class="spacer"></span>
    <button onclick={() => onAll(true)} disabled={disabled || picked.length === files.length}>Tick all</button>
    <button onclick={() => onAll(false)} disabled={disabled || picked.length === 0}>Untick all</button>
  </div>
  <ul>
    {#each files as f (f.path)}
      <li>
        <label title={f.path}>
          <input
            type="checkbox"
            checked={!unticked.has(f.path)}
            {disabled}
            onchange={(e) => onToggle(f.path, e.currentTarget.checked)}
          />
          <span class="path">{relativeTo(f.path, dir)}</span>
        </label>
        <span class="age">{ageDays(f.ageUnix, now)} days</span>
        <span class="fsize">{formatSize(f.bytes)}</span>
      </li>
    {/each}
  </ul>
</div>

<style>
  .files {
    margin-top: 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--surface-2);
    font-size: 12.5px;
  }
  .files-head {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
  }
  .files-head button {
    padding: 2px 8px;
    font-size: 12px;
  }
  .spacer {
    flex: 1;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 4px 0;
    max-height: 260px;
    overflow-y: auto;
  }
  li {
    display: grid;
    grid-template-columns: 1fr 70px 70px;
    gap: 8px;
    padding: 1px 8px;
    align-items: center;
  }
  label {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .age,
  .fsize {
    text-align: right;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
</style>
