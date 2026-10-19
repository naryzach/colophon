<script lang="ts">
  import Icon from './Icon.svelte';
  import PageThumb from './PageThumb.svelte';
  import { ed } from './store.svelte';

  let dragId = $state<string | null>(null);
  let overIndex = $state<number | null>(null);

  function onDragStart(e: DragEvent, id: string) {
    dragId = id;
    e.dataTransfer?.setData('text/plain', id);
    if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
  }

  function onDragOver(e: DragEvent, i: number) {
    if (!dragId) return;
    e.preventDefault();
    const b = (e.currentTarget as HTMLElement).getBoundingClientRect();
    overIndex = e.clientY > b.top + b.height / 2 ? i + 1 : i;
  }

  async function onDrop(e: DragEvent) {
    e.preventDefault();
    const id = dragId;
    const slot = overIndex;
    dragId = null;
    overIndex = null;
    if (id === null || slot === null) return;
    const from = ed.status.pages.findIndex((p) => p.id === id);
    // Removing the page first shifts later slots down by one.
    const to = slot > from ? slot - 1 : slot;
    if (to !== from) await ed.movePage(id, to);
  }

  async function rename(id: string, title: string) {
    const page = ed.book?.pages.find((p) => p.id === id);
    if (!page || page.title === title) return;
    const copy = $state.snapshot(page);
    copy.title = title;
    await ed.edit('Rename page', [{ op: 'set_page', page: copy }]);
  }
</script>

<aside>
  <div class="head">
    <strong>Pages</strong>
    <span class="muted">{ed.status.pages.length}</span>
    <div class="spacer"></div>
    <button class="icon-btn tiny" onclick={() => ed.addPage()} title="Add a page after this one"><Icon name="plus" size={16} /></button>
  </div>

  <div class="list" role="list" ondragover={(e) => e.preventDefault()} ondrop={onDrop}>
    {#each ed.status.pages as p, i (p.id)}
      {#if overIndex === i && dragId}<div class="drop"></div>{/if}
      <!-- svelte-ignore a11y_no_static_element_interactions, a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
      <div
        class="item"
        class:current={p.id === ed.pageId}
        class:dragging={dragId === p.id}
        role="listitem"
        draggable="true"
        ondragstart={(e) => onDragStart(e, p.id)}
        ondragend={() => ((dragId = null), (overIndex = null))}
        ondragover={(e) => onDragOver(e, i)}
        onclick={() => ed.selectPage(p.id)}
        onkeydown={(e) => e.key === 'Enter' && ed.selectPage(p.id)}
        tabindex="0"
      >
        <span class="num">{i + 1}</span>
        <div class="frame"><PageThumb id={p.id} /></div>
        <div class="meta">
          {#if p.chapter}<span class="chapter" title="Starts a chapter in the table of contents">{p.chapter}</span>{/if}
          <input
            class="title"
            type="text"
            value={p.title}
            placeholder="Untitled page"
            onclick={(e) => e.stopPropagation()}
            onchange={(e) => rename(p.id, e.currentTarget.value)}
            onkeydown={(e) => e.stopPropagation()}
          />
        </div>
        <div class="tools">
          <button class="icon-btn tiny" onclick={(e) => (e.stopPropagation(), ed.duplicatePage(p.id))} title="Duplicate page"><Icon name="copy" size={14} /></button>
          <button class="icon-btn tiny" onclick={(e) => (e.stopPropagation(), confirm('Delete this page?') && ed.deletePage(p.id))} title="Delete page"><Icon name="trash" size={14} /></button>
        </div>
      </div>
    {/each}
    {#if overIndex === ed.status.pages.length && dragId}<div class="drop"></div>{/if}
  </div>
</aside>

<style>
  aside { width: 236px; flex: none; display: flex; flex-direction: column; border-right: 1px solid var(--line); background: var(--panel); }
  .head { display: flex; align-items: center; gap: 6px; height: 40px; padding: 0 10px 0 14px; border-bottom: 1px solid var(--line); }
  .list { flex: 1; overflow-y: auto; padding: 10px; display: flex; flex-direction: column; gap: 8px; }
  .item { position: relative; display: grid; grid-template-columns: 18px 1fr; gap: 2px 6px; padding: 6px; border: 1px solid transparent; border-radius: 8px; cursor: pointer; }
  .item:hover { background: var(--panel-2); }
  .item.current { border-color: var(--accent); background: var(--accent-soft); }
  .item.dragging { opacity: 0.4; }
  .num { padding-top: 2px; text-align: right; color: var(--muted); font-size: 11px; }
  .frame { border: 1px solid var(--line-strong); border-radius: 3px; overflow: hidden; line-height: 0; background: #fff; }
  .meta { grid-column: 2; display: flex; flex-direction: column; min-width: 0; }
  .chapter { font-size: 10px; font-weight: 700; letter-spacing: 0.05em; text-transform: uppercase; color: var(--accent); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .title { height: 22px; padding: 0 2px; border-color: transparent; background: transparent; font-size: 12px; }
  .title:hover { border-color: var(--line); }
  .tools { position: absolute; right: 8px; top: 8px; display: none; gap: 2px; padding: 2px; border-radius: 6px; background: var(--panel); border: 1px solid var(--line); }
  .item:hover .tools { display: flex; }
  .drop { height: 3px; margin: -5px 0; border-radius: 2px; background: var(--accent); }
</style>
