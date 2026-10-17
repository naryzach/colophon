<script lang="ts">
  import Icon from '../Icon.svelte';
  import { assetUrl } from '../api';
  import { ed } from '../store.svelte';
  import type { GalleryBox, Obj } from '../types';
  import ColorField from './ColorField.svelte';
  import RichInput from './RichInput.svelte';

  let { obj }: { obj: Obj } = $props();
  const g = $derived(obj.kind as GalleryBox);

  function change(label: string, fn: (g: GalleryBox) => void) {
    return ed.updateObjects(label, [obj.id], (o) => {
      if (o.kind.type === 'gallery') fn(o.kind);
    });
  }

  async function add() {
    const files = await ed.chooseAssets('images', true);
    if (files.length) await change('Add images', (x) => x.items.push(...files.map((src) => ({ src }))));
  }

  const toggles: [keyof GalleryBox, string][] = [
    ['arrows', 'Previous / next arrows'],
    ['thumbnails', 'Thumbnail strip'],
    ['captions', 'Captions'],
    ['fullscreen', 'Tap an image to enlarge'],
  ];
</script>

<label class="field"><span>Title</span><input type="text" value={g.title ?? ''} onchange={(e) => change('Gallery title', (x) => (x.title = e.currentTarget.value || undefined))} /></label>
<div style="height:6px"></div>
{#each toggles as [key, text]}
  <label class="check"><input type="checkbox" checked={g[key] !== false} onchange={(e) => change('Gallery option', (x) => ((x as unknown as Record<string, boolean>)[key as string] = e.currentTarget.checked))} /> {text}</label>
{/each}
<ColorField label="Accent colour" value={g.accent} alpha={false} onchange={(v) => change('Gallery colour', (x) => (x.accent = v))} />

<div class="items">
  {#each g.items as it, i (i + it.src)}
    <div class="item">
      <img src={assetUrl(it.src)} alt="" loading="lazy" />
      <div class="grow body">
        <RichInput value={it.caption ?? ''} onchange={(h) => change('Edit caption', (x) => (x.items[i].caption = h || undefined))} placeholder="Caption" />
        <input type="text" value={it.alt ?? ''} placeholder="Alt text (for screen readers)" onchange={(e) => change('Edit alt text', (x) => (x.items[i].alt = e.currentTarget.value || undefined))} />
      </div>
      <div class="side">
        <button class="icon-btn tiny" disabled={i === 0} onclick={() => change('Move image', (x) => x.items.splice(i - 1, 0, x.items.splice(i, 1)[0]))} title="Move up"><Icon name="up" size={13} /></button>
        <button class="icon-btn tiny" disabled={i === g.items.length - 1} onclick={() => change('Move image', (x) => x.items.splice(i + 1, 0, x.items.splice(i, 1)[0]))} title="Move down"><Icon name="down" size={13} /></button>
        <button class="icon-btn tiny" onclick={() => change('Remove image', (x) => x.items.splice(i, 1))} title="Remove"><Icon name="trash" size={13} /></button>
      </div>
    </div>
  {/each}
</div>
<button class="btn small" onclick={add}><Icon name="plus" size={13} /> Add images…</button>

<style>
  .items { display: flex; flex-direction: column; gap: 8px; margin: 10px 0; }
  .item { display: flex; gap: 8px; padding: 6px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel-2); }
  .item img { width: 56px; height: 56px; object-fit: cover; border-radius: 4px; flex: none; background: var(--panel); }
  .body { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .side { display: flex; flex-direction: column; gap: 2px; }
</style>
