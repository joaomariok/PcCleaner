<script lang="ts">
  import type { CustomFolder, RulesView } from "./api";
  import Modal from "./Modal.svelte";

  let {
    view,
    onSave,
    onClose,
    onOpenFile,
  }: {
    view: RulesView;
    /** Resolves when saved; rejects with the problems (a list) or an error. */
    onSave: (folders: CustomFolder[]) => Promise<void>;
    onClose: () => void;
    onOpenFile: () => void;
  } = $props();

  interface Draft {
    key: number;
    id: string;
    name: string;
    paths: string;
    olderThanDays: number;
    enabled: boolean;
  }

  let next = 0;
  const toDraft = (f: CustomFolder): Draft => ({
    key: next++,
    id: f.id,
    name: f.name,
    paths: f.paths.join("\n"),
    olderThanDays: f.olderThanDays,
    enabled: f.enabled,
  });

  // The editor starts from the file as it was when opened.
  // svelte-ignore state_referenced_locally
  let drafts = $state<Draft[]>(view.custom.map(toDraft));
  let problems = $state<string[]>([]);
  let saving = $state(false);

  function add() {
    drafts.push(toDraft({ id: "", name: "", paths: [], olderThanDays: 0, enabled: true }));
  }

  function remove(key: number) {
    drafts = drafts.filter((d) => d.key !== key);
  }

  async function save() {
    problems = [];
    saving = true;
    const folders: CustomFolder[] = drafts.map((d) => ({
      id: d.id,
      name: d.name,
      paths: d.paths.split(/\r?\n/),
      olderThanDays: Number(d.olderThanDays),
      enabled: d.enabled,
    }));
    try {
      await onSave(folders);
    } catch (e) {
      problems = Array.isArray(e) ? e.map(String) : [String(e)];
    } finally {
      saving = false;
    }
  }
</script>

<Modal title="Custom folders">
  {#snippet children()}
    <p class="muted">
      PcClean empties these folders for good (not to the Recycle Bin) when “Custom folders” is ticked: their files are
      deleted and emptied subfolders removed; the folder itself stays. Paste a full path such as <code>D:\Builds\obj</code>; <code>%LOCALAPPDATA%</code> and <code>*</code> for one
      folder level work too. System, profile and linked folders are refused.
    </p>
    {#if !view.editable}
      <div class="banner error">
        rules.json is not valid, so it can not be saved from here. Open it, fix or delete it, then reopen this window.
      </div>
    {/if}
    {#each problems as p, i (i)}<div class="banner error">{p}</div>{/each}
    {#if drafts.length === 0}
      <p class="muted">No custom folders yet.</p>
    {/if}
    {#each drafts as d (d.key)}
      <fieldset class="folder" disabled={saving || !view.editable}>
        <div class="line">
          <label class="grow">Name <input type="text" bind:value={d.name} placeholder="Old build output" /></label>
          <label class="on"><input type="checkbox" bind:checked={d.enabled} /> On</label>
          <button onclick={() => remove(d.key)}>Remove</button>
        </div>
        <label
          >Folders, one per line
          <textarea rows="2" bind:value={d.paths} placeholder="D:\Builds\obj" spellcheck="false"></textarea>
        </label>
        <label class="age">
          Only files older than <input type="number" min="0" max="3650" bind:value={d.olderThanDays} /> days (0 = all)
        </label>
      </fieldset>
    {/each}
    <div class="below">
      <button onclick={add} disabled={saving || !view.editable}>Add folder</button>
      <span class="spacer"></span>
      <button class="link" onclick={onOpenFile} title={view.path}>Open rules.json</button>
    </div>
  {/snippet}
  {#snippet actions()}
    <button onclick={onClose} disabled={saving}>Cancel</button>
    <button class="primary" onclick={save} disabled={saving || !view.editable}>Save</button>
  {/snippet}
</Modal>

<style>
  .folder {
    border: 1px solid var(--border);
    border-radius: 6px;
    margin: 8px 0;
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .line,
  .below {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .below {
    margin: 8px 0 4px;
  }
  .spacer,
  .grow {
    flex: 1;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12.5px;
  }
  label.on,
  label.age {
    flex-direction: row;
    align-items: center;
    gap: 6px;
  }
  input[type="text"],
  textarea {
    font: inherit;
    font-size: 13px;
    color: var(--text);
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 4px 6px;
  }
  textarea {
    font-family: "Cascadia Mono", Consolas, monospace;
    font-size: 12px;
    resize: vertical;
  }
  code {
    font-family: "Cascadia Mono", Consolas, monospace;
    font-size: 12px;
  }
</style>
