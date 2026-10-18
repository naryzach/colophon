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
  const incomingThread = $derived(o ? ed.findIncomingThread(o.id) : null);
  const outgoingTarget = $derived(o && o.kind.type === 'text' && o.kind.next_box ? ed.findObject(o.kind.next_box) : null);
  let textInputEl: HTMLTextAreaElement | undefined = $state();

  function wrapSelection(before: string, after: string) {
    if (!textInputEl || !o || o.kind.type !== 'text') return;
    const el = textInputEl;
    const start = el.selectionStart;
    const end = el.selectionEnd;
    const val = el.value;
    const selected = val.substring(start, end);
    const rep = selected ? `${before}${selected}${after}` : `${before}Text${after}`;
    const next = val.substring(0, start) + rep + val.substring(end);
    el.value = next;
    updKind('text', 'Format text', (t) => (t.html = next));
    el.focus();
    el.setSelectionRange(start + before.length, start + before.length + (selected ? selected.length : 4));
  }

  const tapScript = $derived(o?.bindings?.find((b) => b.on === 'tap')?.actions?.find((a) => a.do === 'script')?.code ?? '');
  const loadScript = $derived(o?.bindings?.find((b) => b.on === 'load')?.actions?.find((a) => a.do === 'script')?.code ?? '');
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
    <Section title="Text Content">
      <div class="row" style="margin-bottom:8px">
        <button class="btn small primary grow" onclick={() => (ed.editingText = o.id)} title="Enter canvas editing mode">
          <Icon name="edit" size={14} /> Edit directly on page
        </button>
      </div>

      <div class="text-source-box">
        <div class="text-toolbar">
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<strong>', '</strong>')} title="Bold"><strong>B</strong></button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<em>', '</em>')} title="Italic"><em>I</em></button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<u>', '</u>')} title="Underline"><u>U</u></button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<s>', '</s>')} title="Strikethrough"><s>S</s></button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<h1>', '</h1>')} title="Heading 1">H1</button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<h2>', '</h2>')} title="Heading 2">H2</button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<p>', '</p>')} title="Paragraph">P</button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<blockquote><p>', '</p></blockquote>')} title="Blockquote">“”</button>
          <button type="button" class="tb-btn" onclick={() => wrapSelection('<ul><li>', '</li></ul>')} title="Bullet list">• List</button>
          <div class="spacer"></div>
          <span class="muted" style="font-size:11px">HTML / Text</span>
        </div>
        <textarea
          bind:this={textInputEl}
          rows="6"
          class="text-area-input"
          value={k.html}
          placeholder="Type or paste text here..."
          oninput={(e) => updKind('text', 'Edit text', (t) => (t.html = e.currentTarget.value))}
        ></textarea>
      </div>
    </Section>

    <Section title="Typography & Layout">
      <div class="row"><label for="ha">Align</label>
        <div class="seg">
          {#each [['left', 'Left'], ['center', 'Centre'], ['right', 'Right'], ['justify', 'Justify']] as [v, l]}
            <button class:on={(k.text_align ?? 'left') === v} onclick={() => updKind('text', 'Text align', (t) => (t.text_align = v as any))}>{l}</button>
          {/each}
        </div>
      </div>
      <div class="row"><label for="va">V-Align</label>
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
        <NumField label="Indent px" value={k.text_indent ?? 0} min={0} step={1} onchange={(v) => updKind('text', 'First line indent', (t) => (t.text_indent = v || undefined))} />
      </div>
      {#if (k.columns ?? 1) > 1}
        <div class="row" style="margin-top:8px">
          <label for="crule">Col Divider</label>
          <select id="crule" class="grow" value={k.column_rule ?? ''} onchange={(e) => updKind('text', 'Column divider', (t) => (t.column_rule = e.currentTarget.value || undefined))}>
            <option value="">None</option>
            <option value="1px solid #d0d0d0">Thin solid (1px)</option>
            <option value="2px solid #a0a0a0">Medium solid (2px)</option>
            <option value="1px dashed #a0a0a0">Dashed (1px)</option>
            <option value="1px dotted #a0a0a0">Dotted (1px)</option>
          </select>
        </div>
      {/if}
      <div class="row" style="margin-top:8px"><label for="ff">Font</label>
        <input id="ff" class="grow" type="text" list="fonts" value={k.font_family ?? ''} placeholder="inherit" onchange={(e) => updKind('text', 'Font', (t) => (t.font_family = family(e.currentTarget.value)))} />
      </div>
      <ColorField label="Text colour" value={k.color} alpha={false} onchange={(v) => updKind('text', 'Text colour', (t) => (t.color = v))} />
      <label class="check" style="margin-top:8px"><input type="checkbox" checked={!!k.hyphens} onchange={(e) => updKind('text', 'Hyphenation', (t) => (t.hyphens = e.currentTarget.checked))} /> Auto-hyphenation (hyphens: auto)</label>
      <label class="check"><input type="checkbox" checked={!!k.scrollable} onchange={(e) => updKind('text', 'Scrolling', (t) => (t.scrollable = e.currentTarget.checked))} /> Scrolls when the text is longer than the box</label>
    </Section>

    <Section title="Text Flow (Threading)">
      <p class="hint">Thread text across boxes or pages. Overflow text will flow into the linked box.</p>

      {#if incomingThread}
        <div class="thread-card incoming">
          <div class="thread-info">
            <span class="thread-label">🔗 Linked from:</span>
            <span class="thread-name" title={incomingThread.obj.name}>{incomingThread.pageTitle}: {incomingThread.obj.name || 'Text ' + incomingThread.obj.id}</span>
          </div>
          <div class="thread-btns">
            <button class="btn tiny" onclick={() => ed.jumpToObject(incomingThread.obj.id)} title="Jump to source box">Jump</button>
            <button class="btn tiny danger" onclick={() => ed.linkTextBox(incomingThread.obj.id, null)} title="Unlink incoming text flow">Unlink</button>
          </div>
        </div>
      {/if}

      <div class="row" style="margin-top:8px">
        <label for="next-box">Flows to</label>
        <select id="next-box" class="grow" value={k.next_box ?? ''} onchange={(e) => updKind('text', 'Flow text to box', (t) => (t.next_box = e.currentTarget.value || undefined))}>
          <option value="">(None - text stops here)</option>
          {#each (ed.book?.pages ?? []) as pg, pIdx}
            {@const pageBoxes = pg.objects.filter((other) => other.kind.type === 'text' && other.id !== o.id)}
            {#if pageBoxes.length > 0}
              <optgroup label="{pg.id === ed.pageId ? '★ This Page' : `Page ${pIdx + 1}`}: {pg.title || 'Untitled'}">
                {#each pageBoxes as other}
                  <option value={other.id}>{other.name || 'Text ' + other.id}</option>
                {/each}
              </optgroup>
            {/if}
          {/each}
        </select>
      </div>

      <div class="thread-actions">
        <button class="btn small grow" onclick={() => ed.createLinkedBox(o.id, 'next_page')} title="Create a linked text box on the next page (creating the page if needed)">
          + Link to next page
        </button>
        <button class="btn small grow" onclick={() => ed.createLinkedBox(o.id, 'this_page')} title="Create a linked column / box on this page">
          + Link on this page
        </button>
      </div>

      {#if k.next_box}
        <div class="thread-card outgoing">
          <div class="thread-info">
            <span class="thread-label">➔ Flows into:</span>
            <span class="thread-name">
              {outgoingTarget ? `${outgoingTarget.page.title}: ${outgoingTarget.obj.name || outgoingTarget.obj.id}` : k.next_box}
            </span>
          </div>
          <div class="thread-btns">
            <button class="btn tiny" onclick={() => ed.jumpToObject(k.next_box!)} title="Jump to linked target box">Jump</button>
            <button class="btn tiny" onclick={() => ed.pushOverflow(o.id)} title="Push overflowing paragraphs into linked box">⚡ Split overflow</button>
            <button class="btn tiny danger" onclick={() => updKind('text', 'Unlink', (t) => delete t.next_box)} title="Remove link">Unlink</button>
          </div>
        </div>
      {/if}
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

  <Section title="Advanced & Scripting" open={false}>
    <div class="field"><span>CSS classes</span><input type="text" value={o.class ?? ''} onchange={(e) => upd('CSS classes', (obj) => (obj.class = e.currentTarget.value.trim() || undefined))} /></div>
    <div class="field" style="margin-top:6px"><span>Extra CSS (declarations)</span><textarea rows="3" spellcheck="false" value={o.css ?? ''} placeholder="mix-blend-mode: multiply;" onchange={(e) => upd('CSS', (obj) => (obj.css = e.currentTarget.value.trim() || undefined))}></textarea></div>

    {#if k.type === 'text'}
      <div class="field" style="margin-top:8px">
        <span>Raw HTML (source view)</span>
        <textarea rows="4" spellcheck="false" value={k.html} onchange={(e) => updKind('text', 'Edit HTML source', (t) => (t.html = e.currentTarget.value))} placeholder="<p>Formatted HTML...</p>"></textarea>
        <p class="hint">Direct HTML editing for rich text: spans, inline styles, tables, or custom classes.</p>
      </div>
    {:else if k.type === 'html'}
      <div class="field" style="margin-top:8px">
        <span>HTML Content</span>
        <textarea rows="6" spellcheck="false" value={k.html} onchange={(e) => updKind('html', 'Edit HTML', (h) => (h.html = e.currentTarget.value))}></textarea>
        <p class="hint">Custom HTML widget markup (supports <code>&lt;script&gt;</code>, <code>&lt;svg&gt;</code>, or <code>&lt;canvas&gt;</code>).</p>
      </div>
    {/if}

    <div class="field" style="margin-top:10px">
      <span>JavaScript (On Tap / Click)</span>
      <textarea rows="4" spellcheck="false" value={tapScript} placeholder="// Run JS on tap&#10;// `this` is the DOM element, `event` is the click event" onchange={(e) => {
        const code = e.currentTarget.value.trim();
        upd('Edit Tap Script', (obj) => {
          obj.bindings ??= [];
          let tapBinding = obj.bindings.find((b) => b.on === 'tap');
          if (!code) {
            if (tapBinding) {
              tapBinding.actions = tapBinding.actions.filter((a) => a.do !== 'script');
              if (!tapBinding.actions.length) {
                obj.bindings = obj.bindings.filter((b) => b.on !== 'tap');
              }
            }
          } else {
            if (!tapBinding) {
              tapBinding = { on: 'tap', actions: [] };
              obj.bindings.push(tapBinding);
            }
            const act = tapBinding.actions.find((a) => a.do === 'script');
            if (act && act.do === 'script') {
              act.code = code;
            } else {
              tapBinding.actions.push({ do: 'script', code });
            }
          }
          if (!obj.bindings.length) delete obj.bindings;
        });
      }}></textarea>
      <div class="row" style="margin-top:4px;gap:4px">
        <button class="btn tiny" onclick={() => {
          upd('Insert Tap Snippet', (obj) => {
            obj.bindings ??= [];
            let b = obj.bindings.find((x) => x.on === 'tap');
            if (!b) { b = { on: 'tap', actions: [] }; obj.bindings.push(b); }
            const act = b.actions.find((x) => x.do === 'script');
            const snippet = "this.classList.toggle('cl-hide');";
            if (act && act.do === 'script') { act.code = (act.code ? act.code + '\n' : '') + snippet; }
            else { b.actions.push({ do: 'script', code: snippet }); }
          });
        }}>+ Toggle hide</button>
        <button class="btn tiny" onclick={() => {
          upd('Insert Tap Snippet', (obj) => {
            obj.bindings ??= [];
            let b = obj.bindings.find((x) => x.on === 'tap');
            if (!b) { b = { on: 'tap', actions: [] }; obj.bindings.push(b); }
            const act = b.actions.find((x) => x.do === 'script');
            const snippet = "this.style.transform = 'scale(1.1)'; setTimeout(() => this.style.transform = '', 200);";
            if (act && act.do === 'script') { act.code = (act.code ? act.code + '\n' : '') + snippet; }
            else { b.actions.push({ do: 'script', code: snippet }); }
          });
        }}>+ Pulse anim</button>
      </div>
    </div>

    <div class="field" style="margin-top:8px">
      <span>JavaScript (On Page Load)</span>
      <textarea rows="4" spellcheck="false" value={loadScript} placeholder="// Run JS when page loads&#10;// `this` is the DOM element" onchange={(e) => {
        const code = e.currentTarget.value.trim();
        upd('Edit Load Script', (obj) => {
          obj.bindings ??= [];
          let loadBinding = obj.bindings.find((b) => b.on === 'load');
          if (!code) {
            if (loadBinding) {
              loadBinding.actions = loadBinding.actions.filter((a) => a.do !== 'script');
              if (!loadBinding.actions.length) {
                obj.bindings = obj.bindings.filter((b) => b.on !== 'load');
              }
            }
          } else {
            if (!loadBinding) {
              loadBinding = { on: 'load', actions: [] };
              obj.bindings.push(loadBinding);
            }
            const act = loadBinding.actions.find((a) => a.do === 'script');
            if (act && act.do === 'script') {
              act.code = code;
            } else {
              loadBinding.actions.push({ do: 'script', code });
            }
          }
          if (!obj.bindings.length) delete obj.bindings;
        });
      }}></textarea>
    </div>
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

  .text-source-box { border: 1px solid var(--line); border-radius: 6px; overflow: hidden; background: var(--panel-2); }
  .text-toolbar { display: flex; align-items: center; gap: 3px; padding: 4px 6px; background: var(--panel); border-bottom: 1px solid var(--line); }
  .tb-btn {
    display: inline-flex; align-items: center; justify-content: center; min-width: 24px; height: 22px; padding: 0 4px;
    border: 1px solid transparent; border-radius: 4px; background: transparent; cursor: pointer; font-size: 11px; font-weight: 600;
  }
  .tb-btn:hover { background: var(--panel-2); border-color: var(--line); }
  .text-area-input {
    width: 100%; border: 0; background: transparent; padding: 8px; font-family: inherit; font-size: 12px; line-height: 1.4; resize: vertical; outline: none;
  }
  .text-area-input:focus { background: var(--panel); }

  .thread-card {
    display: flex; flex-direction: column; gap: 6px; padding: 8px 10px; border-radius: 6px; border: 1px solid var(--line);
    background: var(--panel-2); font-size: 12px;
  }
  .thread-card.incoming { border-left: 3px solid var(--accent); }
  .thread-card.outgoing { border-left: 3px solid #2b9cd1; }
  .thread-info { display: flex; flex-direction: column; gap: 2px; }
  .thread-label { font-size: 11px; font-weight: 700; color: var(--muted); }
  .thread-name { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .thread-btns { display: flex; align-items: center; gap: 6px; }
  .thread-actions { display: flex; gap: 6px; margin-top: 4px; }
  .btn.tiny { height: 20px; padding: 0 6px; font-size: 11px; }
</style>
