<script lang="ts">
  import Icon from '../Icon.svelte';
  import { assetUrl } from '../api';
  import { ed } from '../store.svelte';
  import type { Border, Kind, Obj, Shadow } from '../types';
  import ActionsEditor from './ActionsEditor.svelte';
  import ColorField from './ColorField.svelte';
  import GalleryEditor from './GalleryEditor.svelte';
  import NumField from './NumField.svelte';
  import QuizEditor from './QuizEditor.svelte';
  import Section from './Section.svelte';

  const sel = $derived(ed.selected);
  const o = $derived(sel.length === 1 ? sel[0] : null);
  const ids = $derived(sel.map((s) => s.id));

  const upd = (label: string, fn: (o: Obj) => void) => ed.updateObjects(label, ids, fn);

  /** Updates the kind-specific settings of the (single) selected object. */
  function updKind<T extends Kind['type']>(type: T, label: string, fn: (k: Extract<Kind, { type: T }>) => void) {
    return upd(label, (obj) => {
      if (obj.kind.type === type) fn(obj.kind as Extract<Kind, { type: T }>);
    });
  }

  const setFrame = (key: 'x' | 'y' | 'w' | 'h', v: number) => upd('Resize', (obj) => (obj.frame[key] = v));
  const border = (b: Border | undefined): Border => b ?? { color: '#000000', width: 1, style: 'solid' };
  const shadow = (s: Shadow | undefined): Shadow => s ?? { color: '#00000066', dx: 0, dy: 4, blur: 12, spread: 0 };

  async function replaceAsset(label: string, filter: 'images' | 'media', apply: (o: Obj, path: string) => void) {
    const [path] = await ed.chooseAssets(filter, false);
    if (path) await upd(label, (obj) => apply(obj, path));
  }

  const family = (v: string) => (v.trim() ? v.trim() : undefined);
  const fontNames = $derived([...new Set((ed.book?.fonts ?? []).map((f) => f.family))]);
  const fileName = (p: string) => p.split('/').pop() ?? p;
  const effectiveTags = $derived((o?.tags ?? []).join(', '));
  const textNeighbors = $derived(o ? (ed.page?.objects.filter((other) => other.id !== o.id && other.kind.type === 'text') ?? []) : []);
</script>

{#if sel.length === 0}
  <div class="empty">
    <p><strong>Nothing selected</strong></p>
    <p>Click an object on the page, or add one from the toolbar.</p>
    <p class="muted">The <em>Page</em> and <em>Book</em> tabs hold page and book settings.</p>
  </div>
{:else if !o}
  <Section title="{sel.length} objects selected">
    <div class="row"><label for="x">Align</label>
      <div class="seg grow">
        <button onclick={() => ed.align('left')} title="Align left">⇤</button>
        <button onclick={() => ed.align('center')} title="Align centres horizontally">⇹</button>
        <button onclick={() => ed.align('right')} title="Align right">⇥</button>
        <button onclick={() => ed.align('top')} title="Align top">⤒</button>
        <button onclick={() => ed.align('middle')} title="Align centres vertically">↕</button>
        <button onclick={() => ed.align('bottom')} title="Align bottom">⤓</button>
      </div>
    </div>
    <div class="row"><label for="y">Arrange</label>
      <div class="seg grow">
        <button onclick={() => ed.reorder('front')}>Front</button>
        <button onclick={() => ed.reorder('forward')}>Forward</button>
        <button onclick={() => ed.reorder('backward')}>Back</button>
        <button onclick={() => ed.reorder('back')}>Back-most</button>
      </div>
    </div>
    <div class="row">
      <button class="btn small" onclick={() => ed.duplicateSelected()}><Icon name="copy" size={14} /> Duplicate</button>
      <button class="btn small danger" onclick={() => ed.deleteSelected()}><Icon name="trash" size={14} /> Delete</button>
    </div>
  </Section>
{:else}
  {@const k = o.kind}
  <div class="head">
    <input type="text" class="name" value={o.name ?? ''} placeholder={k.type} onchange={(e) => upd('Rename', (obj) => (obj.name = e.currentTarget.value))} title="Name (shown in menus and when wiring actions)" />
    <button class="icon-btn" class:active={o.hidden} onclick={() => upd('Hidden', (obj) => (obj.hidden = !obj.hidden || undefined))} title={o.hidden ? 'Starts hidden (a Show action reveals it)' : 'Visible from the start'}><Icon name={o.hidden ? 'eyeoff' : 'eye'} /></button>
    <button class="icon-btn" class:active={o.locked} onclick={() => upd('Lock', (obj) => (obj.locked = !obj.locked || undefined))} title={o.locked ? 'Locked: cannot be selected on the page' : 'Lock position'}><Icon name="lock" /></button>
  </div>

  <Section title="Arrange">
    <div class="grid4">
      <NumField label="X" value={o.frame.x} onchange={(v) => setFrame('x', v)} />
      <NumField label="Y" value={o.frame.y} onchange={(v) => setFrame('y', v)} />
      <NumField label="W" value={o.frame.w} min={8} onchange={(v) => setFrame('w', v)} />
      <NumField label="H" value={o.frame.h} min={8} onchange={(v) => setFrame('h', v)} />
    </div>
    <div class="grid2" style="margin-top:8px">
      <NumField label="Rotation °" value={o.rotation ?? 0} step={1} onchange={(v) => upd('Rotate', (obj) => (v ? (obj.rotation = v) : delete obj.rotation))} />
      <NumField label="Opacity %" value={Math.round((o.opacity ?? 1) * 100)} min={0} max={100} onchange={(v) => upd('Opacity', (obj) => (v >= 100 ? delete obj.opacity : (obj.opacity = v / 100)))} />
    </div>
    <div class="row" style="margin-top:8px">
      <div class="seg grow">
        <button onclick={() => ed.align('left')} title="Align left to page">⇤</button>
        <button onclick={() => ed.align('center')} title="Centre horizontally on page">⇹</button>
        <button onclick={() => ed.align('right')} title="Align right to page">⇥</button>
        <button onclick={() => ed.align('top')} title="Align top to page">⤒</button>
        <button onclick={() => ed.align('middle')} title="Centre vertically on page">↕</button>
        <button onclick={() => ed.align('bottom')} title="Align bottom to page">⤓</button>
      </div>
    </div>
    <div class="row">
      <div class="seg grow">
        <button onclick={() => ed.reorder('front')} title="Bring to front (Ctrl+])">Front</button>
        <button onclick={() => ed.reorder('forward')} title="Bring forward (])">▲</button>
        <button onclick={() => ed.reorder('backward')} title="Send backward ([)">▼</button>
        <button onclick={() => ed.reorder('back')} title="Send to back (Ctrl+[)">Back</button>
      </div>
      <button class="icon-btn" onclick={() => ed.duplicateSelected()} title="Duplicate (Ctrl+D)"><Icon name="copy" size={16} /></button>
      <button class="icon-btn" onclick={() => ed.deleteSelected()} title="Delete"><Icon name="trash" size={16} /></button>
    </div>
  </Section>

  <!-- ---- what the object IS ---- -->
  {#if k.type === 'text'}
    <Section title="Text">
      <p class="hint">Double-click the text on the page to edit it. <kbd>Enter</kbd> also starts editing.</p>
      <div class="row"><label for="va">Align</label>
        <div class="seg">
          {#each ['top', 'middle', 'bottom'] as v}
            <button class:on={(k.valign ?? 'top') === v} onclick={() => updKind('text', 'Vertical align', (t) => (t.valign = v as 'top'))}>{v}</button>
          {/each}
        </div>
      </div>
      <div class="grid2">
        <NumField label="Padding" value={k.padding ?? 0} min={0} onchange={(v) => updKind('text', 'Padding', (t) => (t.padding = v))} />
        <NumField label="Size px" value={k.font_size} min={4} onchange={(v) => updKind('text', 'Font size', (t) => (t.font_size = v))} />
        <NumField label="Columns" value={k.columns ?? 1} min={1} max={6} onchange={(v) => updKind('text', 'Columns', (t) => (t.columns = v))} />
        <NumField label="Column gap" value={k.column_gap ?? 0} min={0} onchange={(v) => updKind('text', 'Column gap', (t) => (t.column_gap = v))} />
        <NumField label="Line height" value={k.line_height} step={0.1} min={0.5} onchange={(v) => updKind('text', 'Line height', (t) => (t.line_height = v))} />
        <NumField label="Letter space" value={k.letter_spacing} step={0.5} onchange={(v) => updKind('text', 'Letter spacing', (t) => (t.letter_spacing = v))} />
      </div>
      <div class="row" style="margin-top:8px"><label for="ff">Font</label>
        <input id="ff" class="grow" type="text" list="fonts" value={k.font_family ?? ''} placeholder="inherit" onchange={(e) => updKind('text', 'Font', (t) => (t.font_family = family(e.currentTarget.value)))} />
      </div>
      <ColorField label="Text colour" value={k.color} alpha={false} onchange={(v) => updKind('text', 'Text colour', (t) => (t.color = v))} />
      <div class="row" style="margin-top:8px"><label for="next-box">Flow text to</label>
        <select id="next-box" class="grow" value={k.next_box ?? ''} onchange={(e) => updKind('text', 'Flow text to box', (t) => (t.next_box = e.currentTarget.value || undefined))}>
          <option value="">(None)</option>
          {#each textNeighbors as other}
            <option value={other.id}>{other.name || 'Text ' + other.id}</option>
          {/each}
        </select>
      </div>
      <label class="check" style="margin-top:8px"><input type="checkbox" checked={!!k.scrollable} onchange={(e) => updKind('text', 'Scrolling', (t) => (t.scrollable = e.currentTarget.checked))} /> Scrolls when the text is longer than the box</label>
    </Section>
  {:else if k.type === 'image'}
    <Section title="Image">
      <div class="preview"><img src={assetUrl(k.src)} alt="" /></div>
      <div class="row"><span class="muted file" title={k.src}>{fileName(k.src)}</span><button class="btn small" onclick={() => replaceAsset('Replace image', 'images', (obj, p) => obj.kind.type === 'image' && (obj.kind.src = p))}>Replace…</button></div>
      <div class="row"><label for="fit">Fit</label>
        <div class="seg">
          {#each [['contain', 'Whole image'], ['cover', 'Fill & crop'], ['fill', 'Stretch']] as [v, t]}
            <button class:on={(k.fit ?? 'contain') === v} onclick={() => updKind('image', 'Image fit', (i) => (i.fit = v as 'contain'))}>{t}</button>
          {/each}
        </div>
      </div>
      <div class="grid4">
        <NumField label="Zoom" value={k.zoom ?? 1} step={0.1} min={0.1} onchange={(v) => updKind('image', 'Zoom', (i) => (i.zoom = v))} />
        <NumField label="Pan X" value={k.pan_x ?? 0} onchange={(v) => updKind('image', 'Pan', (i) => (i.pan_x = v))} />
        <NumField label="Pan Y" value={k.pan_y ?? 0} onchange={(v) => updKind('image', 'Pan', (i) => (i.pan_y = v))} />
      </div>
      <label class="check" style="margin-top:8px"><input type="checkbox" checked={!!k.magnify} onchange={(e) => updKind('image', 'Magnify', (i) => (i.magnify = e.currentTarget.checked))} /> Tap to enlarge full screen</label>
    </Section>
  {:else if k.type === 'shape'}
    <Section title="Shape">
      <div class="row"><label for="geo">Shape</label>
        <div class="seg">
          {#each [['rect', 'Rectangle'], ['ellipse', 'Ellipse']] as [v, t]}
            <button class:on={(k.geometry ?? 'rect') === v} onclick={() => updKind('shape', 'Shape', (s) => (s.geometry = v as 'rect'))}>{t}</button>
          {/each}
        </div>
      </div>
    </Section>
  {:else if k.type === 'button'}
    <Section title="Button">
      <div class="row"><label for="bt">Label</label><input id="bt" class="grow" type="text" value={k.title} onchange={(e) => updKind('button', 'Button label', (b) => (b.title = e.currentTarget.value))} /></div>
      <div class="grid2">
        <NumField label="Size px" value={k.font_size} min={6} onchange={(v) => updKind('button', 'Font size', (b) => (b.font_size = v))} />
        <ColorField label="Text colour" value={k.color} alpha={false} onchange={(v) => updKind('button', 'Text colour', (b) => (b.color = v))} />
      </div>
      <p class="hint">Make it do something in <em>Behavior</em> below.</p>
    </Section>
  {:else if k.type === 'gallery'}
    <Section title="Gallery"><GalleryEditor obj={o} /></Section>
  {:else if k.type === 'quiz'}
    <Section title="Quiz"><QuizEditor obj={o} /></Section>
  {:else if k.type === 'media'}
    <Section title={k.media === 'audio' ? 'Audio' : 'Video'}>
      <div class="row"><span class="muted file" title={k.src}>{fileName(k.src)}</span><button class="btn small" onclick={() => replaceAsset('Replace media', 'media', (obj, p) => obj.kind.type === 'media' && (obj.kind.src = p))}>Replace…</button></div>
      {#each [['controls', 'Show controls'], ['autoplay', 'Start automatically'], ['loop', 'Loop'], ['muted', 'Muted']] as [key, text]}
        <label class="check"><input type="checkbox" checked={key === 'controls' ? k.controls !== false : !!(k as unknown as Record<string, boolean>)[key]} onchange={(e) => updKind('media', text, (m) => ((m as unknown as Record<string, boolean>)[key] = e.currentTarget.checked))} /> {text}</label>
      {/each}
    </Section>
  {:else if k.type === 'pan_zoom'}
    <Section title="Pan & zoom image">
      <div class="preview"><img src={assetUrl(k.src)} alt="" /></div>
      <div class="row"><span class="muted file" title={k.src}>{fileName(k.src)}</span><button class="btn small" onclick={() => replaceAsset('Replace image', 'images', (obj, p) => obj.kind.type === 'pan_zoom' && (obj.kind.src = p))}>Replace…</button></div>
      <NumField label="Maximum zoom ×" value={k.max_zoom ?? 4} min={1} max={20} step={0.5} onchange={(v) => updKind('pan_zoom', 'Max zoom', (z) => (z.max_zoom = v))} />
      <label class="check" style="margin-top:8px"><input type="checkbox" checked={k.pan !== false} onchange={(e) => updKind('pan_zoom', 'Panning', (z) => (z.pan = e.currentTarget.checked))} /> Allow panning</label>
      <label class="check"><input type="checkbox" checked={k.zoom !== false} onchange={(e) => updKind('pan_zoom', 'Zooming', (z) => (z.zoom = e.currentTarget.checked))} /> Allow zooming</label>
    </Section>
  {:else if k.type === 'html'}
    <Section title="HTML">
      <textarea rows="8" spellcheck="false" value={k.html} onchange={(e) => updKind('html', 'Edit HTML', (h) => (h.html = e.currentTarget.value))}></textarea>
      <p class="hint">Written as XHTML on export: stray <code>&amp;nbsp;</code>, unclosed tags and bare <code>&amp;</code> are fixed for you.</p>
      <label class="check"><input type="checkbox" checked={!!k.scrollable} onchange={(e) => updKind('html', 'Scrolling', (h) => (h.scrollable = e.currentTarget.checked))} /> Scrolls when longer than the box</label>
    </Section>
  {/if}

  <!-- ---- how it looks ---- -->
  <Section title="Appearance" open={k.type === 'shape' || k.type === 'button' || !!o.appearance?.fill}>
    <ColorField label="Fill" value={o.appearance?.fill} onchange={(v) => upd('Fill', (obj) => ((obj.appearance ??= {}), (obj.appearance.fill = v)))} />
    <div style="height:8px"></div>
    <label class="check"><input type="checkbox" checked={!!o.appearance?.border} onchange={(e) => upd('Border', (obj) => ((obj.appearance ??= {}), (obj.appearance.border = e.currentTarget.checked ? border(undefined) : undefined)))} /> Border</label>
    {#if o.appearance?.border}
      {@const b = o.appearance.border}
      <div class="grid2">
        <ColorField value={b.color} alpha={false} clearable={false} onchange={(v) => upd('Border colour', (obj) => obj.appearance?.border && (obj.appearance.border.color = v ?? '#000000'))} />
        <NumField label="Width" value={b.width} min={0} step={0.5} onchange={(v) => upd('Border width', (obj) => obj.appearance?.border && (obj.appearance.border.width = v))} />
      </div>
      <div class="row" style="margin-top:6px"><div class="seg">
        {#each ['solid', 'dashed', 'dotted'] as s}<button class:on={(b.style ?? 'solid') === s} onclick={() => upd('Border style', (obj) => obj.appearance?.border && (obj.appearance.border.style = s as 'solid'))}>{s}</button>{/each}
      </div></div>
    {/if}
    <NumField label="Corner radius" value={o.appearance?.radius ?? 0} min={0} onchange={(v) => upd('Corner radius', (obj) => ((obj.appearance ??= {}), (obj.appearance.radius = v || undefined)))} />
    <label class="check" style="margin-top:8px"><input type="checkbox" checked={!!o.appearance?.shadow} onchange={(e) => upd('Shadow', (obj) => ((obj.appearance ??= {}), (obj.appearance.shadow = e.currentTarget.checked ? shadow(undefined) : undefined)))} /> Shadow</label>
    {#if o.appearance?.shadow}
      {@const s = o.appearance.shadow}
      <div class="grid4">
        <NumField label="X" value={s.dx} onchange={(v) => upd('Shadow', (obj) => obj.appearance?.shadow && (obj.appearance.shadow.dx = v))} />
        <NumField label="Y" value={s.dy} onchange={(v) => upd('Shadow', (obj) => obj.appearance?.shadow && (obj.appearance.shadow.dy = v))} />
        <NumField label="Blur" value={s.blur} min={0} onchange={(v) => upd('Shadow', (obj) => obj.appearance?.shadow && (obj.appearance.shadow.blur = v))} />
        <NumField label="Spread" value={s.spread ?? 0} onchange={(v) => upd('Shadow', (obj) => obj.appearance?.shadow && (obj.appearance.shadow.spread = v))} />
      </div>
      <ColorField value={s.color} clearable={false} onchange={(v) => upd('Shadow colour', (obj) => obj.appearance?.shadow && (obj.appearance.shadow.color = v ?? '#00000066'))} />
    {/if}
  </Section>

  <!-- ---- what it DOES ---- -->
  <Section title="Behavior" open={!!o.bindings?.length}>
    <ActionsEditor obj={o} />
  </Section>

  <Section title="Accessibility & tags" open={false}>
    {#if k.type === 'image' || k.type === 'pan_zoom' || k.type === 'media' || k.type === 'gallery'}
      <div class="field"><span>Alternative text (read aloud by screen readers)</span>
        <textarea rows="2" style="font-family:inherit;font-size:13px" value={o.alt ?? ''} onchange={(e) => upd('Alt text', (obj) => (obj.alt = e.currentTarget.value || undefined))}></textarea>
      </div>
    {/if}
    <label class="check" style="margin-top:6px"><input type="checkbox" checked={!!o.decorative} onchange={(e) => upd('Decorative', (obj) => (obj.decorative = e.currentTarget.checked || undefined))} /> Decorative (hidden from screen readers)</label>
    <div class="field"><span>Tags (comma separated; actions can target a whole tag)</span>
      <input type="text" value={effectiveTags} onchange={(e) => upd('Tags', (obj) => { const t = e.currentTarget.value.split(',').map((s) => s.trim()).filter(Boolean); obj.tags = t.length ? t : undefined; })} />
    </div>
  </Section>

  <Section title="Advanced" open={false}>
    <div class="field"><span>CSS classes</span><input type="text" value={o.class ?? ''} onchange={(e) => upd('CSS classes', (obj) => (obj.class = e.currentTarget.value.trim() || undefined))} /></div>
    <div class="field" style="margin-top:6px"><span>Extra CSS (declarations)</span><textarea rows="3" spellcheck="false" value={o.css ?? ''} placeholder="mix-blend-mode: multiply;" onchange={(e) => upd('CSS', (obj) => (obj.css = e.currentTarget.value.trim() || undefined))}></textarea></div>
  </Section>
{/if}

<datalist id="fonts">
  {#each fontNames as f}<option value={f}></option>{/each}
  <option value="Georgia, serif"></option><option value="Arial, sans-serif"></option><option value="'Courier New', monospace"></option>
</datalist>

<style>
  .head { display: flex; align-items: center; gap: 4px; padding: 10px 12px; border-bottom: 1px solid var(--line); }
  .name { font-weight: 600; }
  .hint { margin: 0 0 8px; color: var(--muted); font-size: 12px; }
  .preview { margin-bottom: 8px; border: 1px solid var(--line); border-radius: 6px; background: var(--panel-2); line-height: 0; text-align: center; }
  .preview img { max-width: 100%; max-height: 110px; }
  .file { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  code { font-size: 11px; }
</style>
