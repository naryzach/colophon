<script lang="ts">
  import Icon from './Icon.svelte';
  import { ed } from './store.svelte';
  import type { Issue } from './types';

  const label = { error: 'Error', warning: 'Warning', info: 'Note' } as const;

  async function go(i: Issue) {
    if (i.page) await ed.selectPage(i.page);
    if (i.object) ed.setSelection([i.object]);
  }

  const sorted = $derived(ed.issues);
</script>

{#if ed.issuesOpen}
  <section class="issues">
    <div class="bar">
      <strong>Book check</strong>
      <span class="muted">{ed.issues.length ? `${ed.issues.length} finding${ed.issues.length > 1 ? 's' : ''}` : 'Nothing to fix'}</span>
      <div class="spacer"></div>
      <button class="btn small" onclick={() => ed.validate()}>Check again</button>
      <button class="icon-btn tiny" onclick={() => (ed.issuesOpen = false)} title="Close"><Icon name="close" size={14} /></button>
    </div>
    <ul>
      {#each sorted as i}
        <li>
          <button onclick={() => go(i)}>
            <span class="tag {i.severity}">{label[i.severity]}</span>
            <span class="msg">{i.message}</span>
            {#if i.page}<span class="where muted">{ed.book?.pages.find((p) => p.id === i.page)?.title || 'page ' + ((ed.book?.pages.findIndex((p) => p.id === i.page) ?? 0) + 1)}</span>{/if}
          </button>
        </li>
      {:else}
        <li class="ok"><Icon name="check" size={16} /> No problems found.</li>
      {/each}
    </ul>
  </section>
{/if}

<footer>
  <span>Page {ed.pageIndex + 1} of {ed.status.pages.length}</span>
  <span class="muted">·</span>
  <span class="muted">{ed.status.page_size.w} × {ed.status.page_size.h}</span>
  <div class="spacer"></div>
  {#if ed.selected.length}
    <span class="muted">{ed.selected.length === 1 ? ed.selected[0].name || ed.selected[0].kind.type : `${ed.selected.length} objects selected`}</span>
  {:else}
    <span class="muted">Drag to select · double-click text to edit · <kbd>Shift</kbd> keeps proportions · <kbd>Alt</kbd> turns snapping off</span>
  {/if}
</footer>

<style>
  footer { display: flex; align-items: center; gap: 8px; height: 28px; padding: 0 14px; border-top: 1px solid var(--line); background: var(--panel); font-size: 12px; }
  .issues { max-height: 220px; display: flex; flex-direction: column; border-top: 1px solid var(--line); background: var(--panel); }
  .bar { display: flex; align-items: center; gap: 8px; height: 34px; padding: 0 10px 0 14px; border-bottom: 1px solid var(--line); }
  ul { list-style: none; margin: 0; padding: 0; overflow-y: auto; }
  li button { display: flex; align-items: center; gap: 10px; width: 100%; padding: 6px 14px; border: 0; border-bottom: 1px solid var(--line); background: transparent; cursor: pointer; text-align: left; }
  li button:hover { background: var(--panel-2); }
  li.ok { display: flex; align-items: center; gap: 8px; padding: 12px 14px; color: var(--ok); }
  .tag { flex: none; width: 62px; padding: 1px 0; border-radius: 4px; text-align: center; font-size: 11px; font-weight: 700; color: #fff; }
  .tag.error { background: var(--danger); }
  .tag.warning { background: var(--warn); }
  .tag.info { background: var(--muted); }
  .msg { flex: 1; min-width: 0; }
  .where { flex: none; max-width: 160px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
