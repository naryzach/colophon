<script lang="ts">
  import { ed, domId } from './store.svelte';
  import { HANDLES, aabb, center, hitTest, intersects, normRect, resizeRect, rotateAround, round, snapLines, snapMove, snapValue, unionRects, type Handle } from './geometry';
  import type { Obj, Rect } from './types';
  import TextEditor from './TextEditor.svelte';

  let viewport: HTMLDivElement | undefined = $state();
  let stage: HTMLDivElement | undefined = $state();
  let pageEl: HTMLDivElement | undefined = $state();
  let vw = $state(0);
  let vh = $state(0);

  const pw = $derived(ed.book?.page_size.w ?? 1024);
  const ph = $derived(ed.book?.page_size.h ?? 768);
  const fitZoom = $derived(Math.max(0.1, Math.min((vw - 72) / pw, (vh - 72) / ph)));
  const zoom = $derived(ed.zoomMode === 'fit' ? fitZoom : ed.zoomMode);
  const r = $derived(ed.currentRendered);

  type Frame = Rect & { rotation: number };
  let draft = $state<Record<string, Frame>>({});
  let guides = $state<{ x: number[]; y: number[] }>({ x: [], y: [] });
  let marquee = $state<Rect | null>(null);
  let hoverId = $state<string | null>(null);
  /** Re-mounts the rendered page (the text editor rewrites its DOM, which `{@html}` cannot know about). */
  let renderTick = $state(0);

  type Drag =
    | { kind: 'move'; start: { x: number; y: number }; items: { id: string; frame: Rect }[]; moved: boolean }
    | { kind: 'resize'; id: string; handle: Handle; orig: Rect; rotation: number }
    | { kind: 'rotate'; id: string; orig: number; startAngle: number; c: { x: number; y: number } }
    | { kind: 'marquee'; start: { x: number; y: number }; base: string[] };
  let drag: Drag | null = null;

  /** Objects that are drawn (and so selectable): hidden ones only when the author chose to see them. */
  const visible = (list: Obj[]) => (ed.showHidden ? list : list.filter((o) => !o.hidden));

  const view = (o: Obj): Frame => draft[o.id] ?? { ...o.frame, rotation: o.rotation ?? 0 };

  function toPage(e: PointerEvent | MouseEvent) {
    const b = stage!.getBoundingClientRect();
    return { x: (e.clientX - b.left) / zoom, y: (e.clientY - b.top) / zoom };
  }

  // Apply in-flight frames to the rendered DOM so dragging feels instant (no round trip).
  $effect(() => {
    const el = pageEl;
    if (!el) return;
    for (const [id, d] of Object.entries(draft)) {
      const node = el.querySelector<HTMLElement>('#' + CSS.escape(domId(id)));
      if (!node) continue;
      node.style.left = d.x + 'px';
      node.style.top = d.y + 'px';
      node.style.width = d.w + 'px';
      node.style.height = d.h + 'px';
      node.style.transform = d.rotation ? `rotate(${d.rotation}deg)` : '';
    }
  });

  // ------------------------------------------------------------------ pointer interaction

  let lastClickTime = 0;
  let lastClickId: string | null = null;
  let lastClickPos = { x: 0, y: 0 };

  function onPointerDown(e: PointerEvent) {
    if (ed.editingText || e.button !== 0) return;
    const page = ed.page;
    if (!page) return;
    const p = toPage(e);
    const hit = hitTest(visible(page.objects), p.x, p.y);
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    if (hit) {
      const now = Date.now();
      const dist = Math.hypot(p.x - lastClickPos.x, p.y - lastClickPos.y);
      const isSecondClickOnText = hit.kind.type === 'text' && lastClickId === hit.id && now - lastClickTime < 450 && dist < 8;
      lastClickTime = now;
      lastClickId = hit.id;
      lastClickPos = p;

      if (isSecondClickOnText) {
        ed.setSelection([hit.id]);
        ed.editingText = hit.id;
        drag = null;
        return;
      }

      if (e.shiftKey) {
        ed.setSelection(ed.selection.includes(hit.id) ? ed.selection.filter((id) => id !== hit.id) : [...ed.selection, hit.id]);
        if (!ed.selection.includes(hit.id)) return;
      } else if (!ed.selection.includes(hit.id)) {
        ed.setSelection([hit.id]);
      }
      drag = { kind: 'move', start: p, items: ed.selected.map((o) => ({ id: o.id, frame: { ...o.frame } })), moved: false };
    } else {
      lastClickId = null;
      const base = e.shiftKey ? [...ed.selection] : [];
      if (!e.shiftKey) ed.selection = [];
      drag = { kind: 'marquee', start: p, base };
      marquee = { x: p.x, y: p.y, w: 0, h: 0 };
    }
  }

  function startHandle(e: PointerEvent, handle: Handle, o: Obj) {
    e.stopPropagation();
    (e.currentTarget as HTMLElement).closest<HTMLElement>('.overlay')!.setPointerCapture(e.pointerId);
    drag = { kind: 'resize', id: o.id, handle, orig: { ...o.frame }, rotation: o.rotation ?? 0 };
  }

  function startRotate(e: PointerEvent, o: Obj) {
    e.stopPropagation();
    (e.currentTarget as HTMLElement).closest<HTMLElement>('.overlay')!.setPointerCapture(e.pointerId);
    const c = center(o.frame);
    const p = toPage(e);
    drag = { kind: 'rotate', id: o.id, orig: o.rotation ?? 0, startAngle: Math.atan2(p.y - c.y, p.x - c.x), c };
  }

  function othersLines(excluding: string[]) {
    const others = (ed.page?.objects ?? []).filter((o) => !excluding.includes(o.id) && !o.hidden).map((o) => aabb(o));
    return snapLines({ w: pw, h: ph }, others);
  }

  function onPointerMove(e: PointerEvent) {
    const p = toPage(e);
    if (!drag) {
      const hit = ed.page && !ed.editingText ? hitTest(visible(ed.page.objects), p.x, p.y) : null;
      if ((hit?.id ?? null) !== hoverId) hoverId = hit?.id ?? null;
      return;
    }
    const th = 6 / zoom;
    if (drag.kind === 'move') {
      let dx = p.x - drag.start.x;
      let dy = p.y - drag.start.y;
      if (!drag.moved && Math.hypot(dx, dy) * zoom < 3) return;
      drag.moved = true;
      if (e.shiftKey) (Math.abs(dx) > Math.abs(dy) ? (dy = 0) : (dx = 0));
      const ids = drag.items.map((i) => i.id);
      const union = unionRects(drag.items.map((i) => i.frame))!;
      if (!e.altKey) {
        const s = snapMove({ ...union, x: union.x + dx, y: union.y + dy }, othersLines(ids), th);
        dx += s.dx;
        dy += s.dy;
        guides = { x: s.guidesX, y: s.guidesY };
      } else guides = { x: [], y: [] };
      const next: Record<string, Frame> = {};
      for (const it of drag.items) {
        const o = ed.page!.objects.find((q) => q.id === it.id)!;
        next[it.id] = { x: it.frame.x + dx, y: it.frame.y + dy, w: it.frame.w, h: it.frame.h, rotation: o.rotation ?? 0 };
      }
      draft = next;
    } else if (drag.kind === 'resize') {
      let { x, y } = p;
      guides = { x: [], y: [] };
      if (!drag.rotation && !e.altKey) {
        const lines = othersLines([drag.id]);
        const moveX = drag.handle.includes('e') || drag.handle.includes('w');
        const moveY = drag.handle.includes('n') || drag.handle.includes('s');
        if (moveX) {
          const s = snapValue(x, lines.xs, th);
          x += s.d;
          if (s.line !== null) guides.x = [s.line];
        }
        if (moveY) {
          const s = snapValue(y, lines.ys, th);
          y += s.d;
          if (s.line !== null) guides.y = [s.line];
        }
      }
      const f = resizeRect(drag.orig, drag.rotation, drag.handle, x, y, { keepAspect: e.shiftKey, fromCenter: e.altKey });
      draft = { [drag.id]: { ...f, rotation: drag.rotation } };
    } else if (drag.kind === 'rotate') {
      const rid = drag.id;
      const a = Math.atan2(p.y - drag.c.y, p.x - drag.c.x);
      let deg = drag.orig + ((a - drag.startAngle) * 180) / Math.PI;
      if (e.shiftKey) deg = Math.round(deg / 15) * 15;
      deg = ((deg % 360) + 540) % 360 - 180;
      const o = ed.page!.objects.find((q) => q.id === rid)!;
      draft = { [rid]: { ...o.frame, rotation: round(deg, 1) } };
    } else if (drag.kind === 'marquee') {
      const m = normRect(drag.start.x, drag.start.y, p.x, p.y);
      marquee = m;
      const inside = (ed.page?.objects ?? []).filter((o) => !o.locked && intersects(aabb(o), m)).map((o) => o.id);
      ed.selection = [...new Set([...drag.base, ...inside])];
    }
  }

  async function onPointerUp() {
    const d = drag;
    drag = null;
    marquee = null;
    guides = { x: [], y: [] };
    if (!d) return;
    const frames = draft;
    const ids = Object.keys(frames);
    const changed = (d.kind === 'move' && d.moved) || d.kind === 'resize' || d.kind === 'rotate';
    if (changed && ids.length) {
      const label = d.kind === 'move' ? 'Move' : d.kind === 'resize' ? 'Resize' : 'Rotate';
      await ed.updateObjects(label, ids, (o) => {
        const f = frames[o.id];
        o.frame = { x: round(f.x), y: round(f.y), w: round(f.w), h: round(f.h) };
        if (f.rotation) o.rotation = f.rotation;
        else delete o.rotation;
      });
    }
    draft = {};
  }

  function onDblClick(e: MouseEvent) {
    const page = ed.page;
    if (!page) return;
    const p = toPage(e);
    const hit = hitTest(visible(page.objects), p.x, p.y);
    if (!hit) return;
    ed.setSelection([hit.id]);
    if (hit.kind.type === 'text') ed.editingText = hit.id;
  }

  async function finishEdit(id: string, html: string | null) {
    ed.editingText = null;
    if (html !== null) {
      await ed.updateObjects('Edit text', [id], (o) => {
        if (o.kind.type === 'text') o.kind.html = html;
      });
    }
    renderTick++;
  }

  // ------------------------------------------------------------------ drop files onto the page

  function onDragOver(e: DragEvent) {
    if (e.dataTransfer?.types.includes('Files')) e.preventDefault();
  }

  async function onDrop(e: DragEvent) {
    const files = Array.from(e.dataTransfer?.files ?? []);
    if (!files.length || !ed.page) return;
    e.preventDefault();
    const at = toPage(e);
    await ed.run(async () => {
      const images = files.filter((f) => f.type.startsWith('image/'));
      if (!images.length) throw new Error('Only image files can be dropped on a page');
      const assets = await ed.importFiles(images);
      await ed.insert(images.length > 1 ? 'gallery' : 'image', assets);
      const id = ed.selection[0];
      if (id) await ed.updateObjects('Place', [id], (o) => {
        o.frame.x = round(at.x - o.frame.w / 2);
        o.frame.y = round(at.y - o.frame.h / 2);
      });
    });
  }

  const selBoxes = $derived(ed.selected.map((o) => ({ o, f: view(o) })));
  const single = $derived(ed.selected.length === 1 && !ed.editingText ? ed.selected[0] : null);
  const hover = $derived(hoverId && !ed.selection.includes(hoverId) ? ed.page?.objects.find((o) => o.id === hoverId) : undefined);
  const editingObj = $derived(ed.editingText ? ed.page?.objects.find((o) => o.id === ed.editingText) : undefined);
  const multiBounds = $derived(ed.selected.length > 1 ? unionRects(ed.selected.map((o) => aabb({ ...o, frame: view(o), rotation: view(o).rotation }))) : null);

  const handlePos: Record<Handle, [number, number]> = { nw: [0, 0], n: [50, 0], ne: [100, 0], e: [100, 50], se: [100, 100], s: [50, 100], sw: [0, 100], w: [0, 50] };
  const handleCursor: Record<Handle, string> = { nw: 'nwse-resize', se: 'nwse-resize', ne: 'nesw-resize', sw: 'nesw-resize', n: 'ns-resize', s: 'ns-resize', e: 'ew-resize', w: 'ew-resize' };
</script>

<div class="col">
  {#if ed.masterMode && ed.master}
    <div class="master-banner">
      <strong>Editing master “{ed.master.name}”</strong>
      <span>Changes here appear on every page that uses it.</span>
      <div class="spacer"></div>
      <button class="btn small primary" onclick={() => ed.leaveMaster()}>Done</button>
    </div>
  {/if}
<div class="viewport" bind:this={viewport} bind:clientWidth={vw} bind:clientHeight={vh} ondragover={onDragOver} ondrop={onDrop} role="presentation">
  {#if ed.preview && ed.page}
    <div class="sizer" style="width:{pw * zoom}px;height:{ph * zoom}px">
      <iframe
        title="Preview"
        class="preview"
        src={ed.previewBase + ed.page.id + '.xhtml'}
        style="width:{pw}px;height:{ph}px;transform:scale({zoom})"
      ></iframe>
    </div>
  {:else if ed.page}
    <div class="sizer" style="width:{pw * zoom}px;height:{ph * zoom}px">
      <div class="stage" bind:this={stage} style="width:{pw}px;height:{ph}px;transform:scale({zoom});--inv:{1 / zoom}">
        <div class="cl-stage">
          {#key renderTick}
            <div class="cl-page" bind:this={pageEl} style={r?.style ?? `width:${pw}px;height:${ph}px;`}>{@html r?.html ?? ''}</div>
          {/key}
        </div>

        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="overlay"
          class:passive={!!ed.editingText}
          onpointerdown={onPointerDown}
          onpointermove={onPointerMove}
          onpointerup={onPointerUp}
          onpointercancel={onPointerUp}
          ondblclick={onDblClick}
        >
          {#each guides.x as gx}<div class="guide v" style="left:{gx}px"></div>{/each}
          {#each guides.y as gy}<div class="guide h" style="top:{gy}px"></div>{/each}

          {#if hover}
            {@const f = view(hover)}
            <div class="hover" style="left:{f.x}px;top:{f.y}px;width:{f.w}px;height:{f.h}px;transform:rotate({f.rotation}deg)"></div>
          {/if}

          {#each selBoxes as { o, f } (o.id)}
            <div class="sel" class:locked={o.locked} style="left:{f.x}px;top:{f.y}px;width:{f.w}px;height:{f.h}px;transform:rotate({f.rotation}deg)"></div>
          {/each}
          {#if multiBounds}
            <div class="sel multi" style="left:{multiBounds.x}px;top:{multiBounds.y}px;width:{multiBounds.w}px;height:{multiBounds.h}px"></div>
          {/if}

          {#if single && !single.locked}
            {@const f = view(single)}
            <div class="handles" style="left:{f.x}px;top:{f.y}px;width:{f.w}px;height:{f.h}px;transform:rotate({f.rotation}deg)">
              {#each HANDLES as h}
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div class="handle" style="left:{handlePos[h][0]}%;top:{handlePos[h][1]}%;cursor:{handleCursor[h]}" onpointerdown={(e) => startHandle(e, h, single)}></div>
              {/each}
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="rot-stem"></div>
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="rot-handle" onpointerdown={(e) => startRotate(e, single)} title="Rotate (Shift snaps to 15°)"></div>
            </div>
            <div class="dims" style="left:{f.x + f.w / 2}px;top:{f.y + f.h + 12 * (1 / zoom)}px">{Math.round(f.w)} × {Math.round(f.h)}</div>
          {/if}

          {#if marquee}
            <div class="marquee" style="left:{marquee.x}px;top:{marquee.y}px;width:{marquee.w}px;height:{marquee.h}px"></div>
          {/if}
        </div>

        {#if editingObj && pageEl}
          <TextEditor host={pageEl} obj={editingObj} onDone={(html) => finishEdit(editingObj.id, html)} />
        {/if}
      </div>
    </div>
  {:else}
    <div class="empty">No page selected</div>
  {/if}
</div>
</div>

<style>
  .viewport {
    position: relative; flex: 1; min-height: 0; min-width: 0; display: flex; overflow: auto; padding: 36px; background: var(--canvas-bg);
    background-image: radial-gradient(var(--line) 1px, transparent 1px); background-size: 18px 18px;
  }
  .col { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .master-banner { display: flex; align-items: center; gap: 12px; padding: 6px 12px; border-bottom: 1px solid var(--accent); background: var(--accent-soft); }
  .master-banner span { color: var(--muted); font-size: 12px; }
  .sizer { position: relative; margin: auto; flex: none; box-shadow: var(--shadow); background: #fff; }
  .stage { position: absolute; left: 0; top: 0; transform-origin: 0 0; }
  .cl-stage, .cl-page { position: relative; }
  .preview { display: block; border: 0; background: #fff; transform-origin: 0 0; }
  .overlay { position: absolute; inset: 0; touch-action: none; user-select: none; }
  .overlay.passive { pointer-events: none; }

  .sel { position: absolute; pointer-events: none; outline: calc(1.5px * var(--inv)) solid var(--accent); }
  .sel.locked { outline-style: dashed; }
  .sel.multi { outline-style: dashed; outline-offset: calc(3px * var(--inv)); }
  .hover { position: absolute; pointer-events: none; outline: calc(1px * var(--inv)) solid var(--accent); opacity: 0.6; }
  .handles { position: absolute; pointer-events: none; }
  .handle {
    position: absolute; pointer-events: auto; width: calc(10px * var(--inv)); height: calc(10px * var(--inv));
    margin: calc(-5px * var(--inv)); background: #fff; border: calc(1.5px * var(--inv)) solid var(--accent); border-radius: calc(2px * var(--inv));
  }
  .rot-stem { position: absolute; left: 50%; top: calc(-26px * var(--inv)); width: calc(1.5px * var(--inv)); height: calc(26px * var(--inv)); background: var(--accent); }
  .rot-handle {
    position: absolute; pointer-events: auto; left: 50%; top: calc(-34px * var(--inv)); width: calc(12px * var(--inv)); height: calc(12px * var(--inv));
    margin-left: calc(-6px * var(--inv)); background: var(--accent); border: calc(1.5px * var(--inv)) solid #fff; border-radius: 50%; cursor: grab;
  }
  .dims {
    position: absolute; pointer-events: none; transform: translateX(-50%) scale(var(--inv)); transform-origin: 50% 0; padding: 2px 7px;
    border-radius: 4px; background: var(--accent); color: var(--accent-fg); font-size: 11px; font-weight: 600; white-space: nowrap;
  }
  .guide { position: absolute; pointer-events: none; background: #e5367f; }
  .guide.v { top: 0; bottom: 0; width: calc(1px * var(--inv)); }
  .guide.h { left: 0; right: 0; height: calc(1px * var(--inv)); }
  .marquee { position: absolute; pointer-events: none; background: var(--accent-soft); border: calc(1px * var(--inv)) solid var(--accent); }
</style>
