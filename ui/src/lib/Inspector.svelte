<script lang="ts">
  import { ed } from './store.svelte';
  import BookInspector from './inspector/BookInspector.svelte';
  import ObjectInspector from './inspector/ObjectInspector.svelte';
  import PageInspector from './inspector/PageInspector.svelte';

  const tabs = [
    ['object', 'Object'],
    ['page', 'Page'],
    ['book', 'Book'],
  ] as const;
</script>

<aside>
  <div class="tabs" role="tablist">
    {#each tabs as [id, label]}
      <button role="tab" aria-selected={ed.tab === id} class:on={ed.tab === id} onclick={() => (ed.tab = id)}>{label}</button>
    {/each}
  </div>
  <div class="body">
    {#if ed.tab === 'object'}<ObjectInspector />{:else if ed.tab === 'page'}<PageInspector />{:else}<BookInspector />{/if}
  </div>
</aside>

<style>
  aside { width: 320px; flex: none; display: flex; flex-direction: column; border-left: 1px solid var(--line); background: var(--panel); }
  .tabs { display: flex; height: 40px; border-bottom: 1px solid var(--line); }
  .tabs button { flex: 1; border: 0; border-bottom: 2px solid transparent; background: transparent; cursor: pointer; color: var(--muted); font-weight: 600; }
  .tabs button:hover { color: var(--text); }
  .tabs button.on { color: var(--accent); border-bottom-color: var(--accent); }
  .body { flex: 1; overflow-y: auto; overflow-x: hidden; }
</style>
