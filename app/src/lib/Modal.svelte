<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    title,
    tone = "normal",
    children,
    actions,
  }: { title: string; tone?: "normal" | "warning"; children: Snippet; actions: Snippet } = $props();
</script>

<div class="backdrop">
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="modal-title">
    <h2 id="modal-title" class:warning={tone === "warning"}>{title}</h2>
    <div class="modal-body">{@render children()}</div>
    <div class="modal-actions">{@render actions()}</div>
  </div>
</div>
