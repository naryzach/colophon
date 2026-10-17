<script lang="ts">
  import Icon from './Icon.svelte';
  import { ed } from './store.svelte';

  /** Shown in the toolbar's dialog, where the author can back out. */
  let { oncancel }: { oncancel?: () => void } = $props();

  const formats = $derived((ed.importDefaults?.extensions ?? ['pubcoder']).map((e) => '.' + e).join(', '));
  const placeholder = $derived(`${ed.importDefaults?.dest_dir ?? 'Documents/Colophon'} (default)`);

  $effect(() => {
    void ed.loadImportDefaults();
  });

  const ready = $derived(ed.importFile.trim() !== '' && ed.importing === null);
</script>

<div class="field">
  <span id="import-file-label">Book to import ({formats})</span>
  <div class="pick">
    <input type="text" aria-labelledby="import-file-label" bind:value={ed.importFile} placeholder="Choose with the button, or paste the full path" onkeydown={(e) => e.key === 'Enter' && ready && ed.importBook()} />
    <button class="btn" onclick={() => ed.chooseBookFile()}><Icon name="folder" size={16} /> Choose…</button>
  </div>
</div>

<div class="field">
  <span id="import-dest-label">Save the new book in (optional)</span>
  <div class="pick">
    <input type="text" aria-labelledby="import-dest-label" bind:value={ed.importDest} {placeholder} onkeydown={(e) => e.key === 'Enter' && ready && ed.importBook()} />
    <button class="btn" onclick={() => ed.chooseImportFolder()}><Icon name="folder" size={16} /> Choose…</button>
  </div>
</div>

<p class="hint">The book becomes a new folder named after its title, so your original file is never changed. Large books can take several seconds.</p>

<div class="actions">
  <button class="btn primary" disabled={!ready} onclick={() => ed.importBook()}><Icon name="import" size={16} /> Import</button>
  {#if oncancel}<button class="btn" onclick={oncancel}>Cancel</button>{/if}
</div>

<style>
  .pick { display: flex; gap: 8px; }
  .pick input { flex: 1; min-width: 0; height: 30px; }
  .hint { margin: 0; color: var(--muted); font-size: 12px; }
  .actions { display: flex; gap: 8px; }
</style>
