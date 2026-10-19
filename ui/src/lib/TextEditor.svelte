<script lang="ts">
  import { onMount } from 'svelte';
  import { Editor, Extension, Node as TipNode, mergeAttributes } from '@tiptap/core';
  import StarterKit from '@tiptap/starter-kit';
  import { TextStyleKit } from '@tiptap/extension-text-style';
  import TextAlign from '@tiptap/extension-text-align';
  import Icon from './Icon.svelte';
  import { domId, ed } from './store.svelte';
  import type { Obj, Page } from './types';

  let { host, obj, onDone }: { host: HTMLElement; obj: Obj; onDone: (html: string | null) => void } = $props();

  let editor: Editor | undefined;
  let bar: HTMLDivElement | undefined = $state();
  let pos = $state({ left: 0, top: 0 });
  let tick = $state(0);
  let changed = false;
  let done = false;

  // `<span data-field="page">` renders the page number; keep it as one atomic token.
  const Field = TipNode.create({
    name: 'field',
    group: 'inline',
    inline: true,
    atom: true,
    addAttributes: () => ({ name: { default: 'page', parseHTML: (el) => el.getAttribute('data-field') } }),
    parseHTML: () => [{ tag: 'span[data-field]' }],
    renderHTML: ({ HTMLAttributes }) => ['span', mergeAttributes({ 'data-field': HTMLAttributes.name }), '#'],
  });

  // Keep inline styles and classes on block elements (imported and hand-styled text survives editing).
  const KeepBlockStyle = Extension.create({
    name: 'keepBlockStyle',
    addGlobalAttributes: () => [
      {
        types: ['paragraph', 'heading', 'bulletList', 'orderedList', 'listItem', 'blockquote'],
        attributes: {
          style: { default: null, parseHTML: (el) => el.getAttribute('style'), renderHTML: (a) => (a.style ? { style: a.style } : {}) },
          class: { default: null, parseHTML: (el) => el.getAttribute('class'), renderHTML: (a) => (a.class ? { class: a.class } : {}) },
        },
      },
    ],
  });

  onMount(() => {
    const el = host.querySelector<HTMLElement>('[data-obj-id="' + CSS.escape(obj.id) + '"] .cl-text-in') ||
               host.querySelector<HTMLElement>('#' + CSS.escape(domId(obj.id)) + ' .cl-text-in') ||
               host.querySelector<HTMLElement>('#' + CSS.escape(obj.id) + ' .cl-text-in');
    if (!el || obj.kind.type !== 'text') {
      onDone(null);
      return;
    }
    const original = el.innerHTML;
    const savedColumnCount = el.style.columnCount;
    const savedColumnGap = el.style.columnGap;
    const savedColumnRule = el.style.columnRule;
    const savedHeight = el.style.height;

    // Multi-column styling on the parent container must be temporarily suspended
    // so Tiptap's root ProseMirror (.cl-edit) does not get squashed into column 1.
    if (obj.kind.columns && obj.kind.columns > 1) {
      el.style.columnCount = 'auto';
      el.style.columnGap = 'normal';
      el.style.columnRule = 'none';
      el.style.height = '100%';
    }
    el.innerHTML = '';
    const box = el.closest<HTMLElement>('.cl-obj');

    let flowTimer: ReturnType<typeof setTimeout> | undefined;
    function checkFlow() {
      if (obj.kind.type !== 'text' || !obj.kind.next_box || !editor) return;
      const maxH = box?.clientHeight ?? obj.frame.h;
      const edEl = editor.view.dom;
      const isOverflowing = () => {
        if (obj.kind.type === 'text' && (obj.kind.columns ?? 1) > 1) {
          return edEl.scrollWidth > edEl.clientWidth + 5 || edEl.scrollHeight > maxH + 5;
        }
        return edEl.scrollHeight > maxH;
      };
      if (isOverflowing() && edEl.children.length > 1) {
        const nextId = obj.kind.next_box;
        const target = ed.findObject(nextId);
        if (target && target.obj.kind.type === 'text') {
          const overflowParts: string[] = [];
          while (isOverflowing() && edEl.children.length > 1) {
            const lastChild = edEl.lastElementChild;
            if (!lastChild) break;
            overflowParts.unshift(lastChild.outerHTML);
            lastChild.remove();
            changed = true;
          }
          if (overflowParts.length) {
            const addedHtml = overflowParts.join('');
            const currentTargetHtml = target.obj.kind.html || '';
            const combinedNext = currentTargetHtml ? (addedHtml + currentTargetHtml) : addedHtml;
            if (target.page.id === ed.pageId) {
              void ed.updateObjects('Text flow', [nextId], (t) => {
                if (t.kind.type === 'text') t.kind.html = combinedNext;
              });
            } else {
              const updatedPage = $state.snapshot(target.page) as Page;
              const targetObj = updatedPage.objects.find((o) => o.id === nextId);
              if (targetObj && targetObj.kind.type === 'text') {
                targetObj.kind.html = combinedNext;
                void ed.edit('Text flow to next page', [{ op: 'set_page', page: updatedPage }]);
              }
            }
          }
        }
      }
    }

    editor = new Editor({
      element: el,
      content: obj.kind.html,
      extensions: [StarterKit.configure({ link: { openOnClick: false } }), TextStyleKit, TextAlign.configure({ types: ['heading', 'paragraph'] }), Field, KeepBlockStyle],
      editorProps: { attributes: { class: 'cl-edit', spellcheck: 'true' } },
      onUpdate: () => {
        changed = true;
        clearTimeout(flowTimer);
        flowTimer = setTimeout(checkFlow, 200);
      },
      onTransaction: () => tick++,
    });

    const edEl = editor.view.dom;
    if (obj.kind.columns && obj.kind.columns > 1) {
      edEl.style.columnCount = String(obj.kind.columns);
      edEl.style.columnGap = `${obj.kind.column_gap ?? 20}px`;
      if (obj.kind.column_rule) {
        edEl.style.columnRule = obj.kind.column_rule;
      }
    }
    edEl.style.height = '100%';
    edEl.style.boxSizing = 'border-box';
    if (obj.kind.text_align) {
      edEl.style.textAlign = obj.kind.text_align;
    }
    if (obj.kind.text_indent) {
      edEl.style.textIndent = `${obj.kind.text_indent}px`;
    }
    if (obj.kind.hyphens) {
      edEl.style.hyphens = 'auto';
      (edEl.style as any).webkitHyphens = 'auto';
    }

    editor.commands.focus('end');

    const place = () => {
      const r = el.getBoundingClientRect();
      const w = bar?.offsetWidth ?? 520;
      const left = Math.max(8, Math.min(r.left, window.innerWidth - w - 8));
      const top = r.top > 54 ? r.top - 46 : r.bottom + 8;
      if (left !== pos.left || top !== pos.top) pos = { left, top };
    };
    let raf = requestAnimationFrame(function loop() {
      place();
      raf = requestAnimationFrame(loop);
    });

    const outside = (e: PointerEvent) => {
      const t = e.target as Node | null;
      if (t && ((box && box.contains(t)) || el.contains(t) || bar?.contains(t))) return;
      finish();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        finish();
      }
    };
    window.addEventListener('pointerdown', outside, true);
    window.addEventListener('keydown', key, true);

    function finish() {
      if (done) return;
      done = true;
      clearTimeout(flowTimer);
      checkFlow();
      const html = changed ? editor!.getHTML() : null;
      el!.style.columnCount = savedColumnCount;
      el!.style.columnGap = savedColumnGap;
      el!.style.columnRule = savedColumnRule;
      el!.style.height = savedHeight;
      if (!changed) el!.innerHTML = original;
      onDone(html);
    }

    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('keydown', key, true);
      el.style.columnCount = savedColumnCount;
      el.style.columnGap = savedColumnGap;
      el.style.columnRule = savedColumnRule;
      el.style.height = savedHeight;
      if (!done) {
        done = true;
        if (!changed) el.innerHTML = original;
      }
      editor?.destroy();
    };
  });

  const on = (name: string, attrs?: Record<string, unknown>) => (void tick, !!editor?.isActive(name, attrs));
  const run = (fn: (c: ReturnType<Editor['chain']>) => ReturnType<Editor['chain']>) => fn(editor!.chain().focus()).run();
  const sizes = [10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 44, 56, 72];
  const curSize = () => (void tick, String(editor?.getAttributes('textStyle').fontSize ?? ''));
  const curColor = () => (void tick, String(editor?.getAttributes('textStyle').color ?? '#000000'));
  const curFamily = () => (void tick, String(editor?.getAttributes('textStyle').fontFamily ?? ''));
  // The toolbar must live outside the scaled stage: `position: fixed` inside a transformed element is scaled with it.
  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return { destroy: () => node.remove() };
  }
  const fonts = $derived((ed.book?.fonts ?? []).map((f) => f.family).filter((f, i, a) => a.indexOf(f) === i));
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="bar" use:portal bind:this={bar} style="left:{pos.left}px;top:{pos.top}px" onpointerdown={(e) => { if ((e.target as HTMLElement).tagName !== 'SELECT' && (e.target as HTMLElement).tagName !== 'INPUT') e.preventDefault(); }}>
  <button class:on={on('bold')} onclick={() => run((c) => c.toggleBold())} title="Bold (Ctrl+B)"><Icon name="bold" size={15} /></button>
  <button class:on={on('italic')} onclick={() => run((c) => c.toggleItalic())} title="Italic (Ctrl+I)"><Icon name="italic" size={15} /></button>
  <button class:on={on('underline')} onclick={() => run((c) => c.toggleUnderline())} title="Underline (Ctrl+U)"><Icon name="underline" size={15} /></button>
  <button class:on={on('strike')} onclick={() => run((c) => c.toggleStrike())} title="Strikethrough (Ctrl+Shift+X)"><Icon name="strike" size={15} /></button>
  <i></i>
  <select title="Paragraph style" value={on('heading', { level: 1 }) ? '1' : on('heading', { level: 2 }) ? '2' : on('heading', { level: 3 }) ? '3' : '0'} onchange={(e) => { const v = +e.currentTarget.value; run((c) => (v ? c.setHeading({ level: v as 1 | 2 | 3 }) : c.setParagraph())); }}>
    <option value="0">Paragraph</option><option value="1">Heading 1</option><option value="2">Heading 2</option><option value="3">Heading 3</option>
  </select>
  <button class:on={on('blockquote')} onclick={() => run((c) => c.toggleBlockquote())} title="Blockquote"><Icon name="quote" size={15} /></button>
  <select title="Font size" value={curSize().replace('px', '')} onchange={(e) => { const v = e.currentTarget.value; run((c) => (v ? c.setFontSize(v + 'px') : c.unsetFontSize())); }}>
    <option value="">Size</option>
    {#each sizes as s}<option value={s}>{s}</option>{/each}
  </select>
  <select title="Font" value={curFamily()} onchange={(e) => { const v = e.currentTarget.value; run((c) => (v ? c.setFontFamily(v) : c.unsetFontFamily())); }}>
    <option value="">Font</option>
    {#each fonts as f}<option value={f}>{f}</option>{/each}
    <option value="Georgia, serif">Georgia</option><option value="Arial, sans-serif">Arial</option><option value="'Courier New', monospace">Courier</option>
  </select>
  <input type="color" title="Text colour" value={curColor().startsWith('#') ? curColor() : '#000000'} oninput={(e) => run((c) => c.setColor(e.currentTarget.value))} />
  <i></i>
  <button class:on={on('bulletList')} onclick={() => run((c) => c.toggleBulletList())} title="Bulleted list"><Icon name="ul" size={15} /></button>
  <button class:on={on('orderedList')} onclick={() => run((c) => c.toggleOrderedList())} title="Numbered list"><Icon name="ol" size={15} /></button>
  <button class:on={on('paragraph', { textAlign: 'left' })} onclick={() => run((c) => c.setTextAlign('left'))} title="Align left"><Icon name="alignleft" size={15} /></button>
  <button class:on={on('paragraph', { textAlign: 'center' })} onclick={() => run((c) => c.setTextAlign('center'))} title="Centre"><Icon name="aligncenter" size={15} /></button>
  <button class:on={on('paragraph', { textAlign: 'right' })} onclick={() => run((c) => c.setTextAlign('right'))} title="Align right"><Icon name="alignright" size={15} /></button>
  <button class:on={on('paragraph', { textAlign: 'justify' })} onclick={() => run((c) => c.setTextAlign('justify'))} title="Justify"><Icon name="alignjustify" size={15} /></button>
  <i></i>
  <button onclick={() => run((c) => c.insertContent({ type: 'field', attrs: { name: 'page' } }))} title="Insert page number">#</button>
  <button onclick={() => run((c) => c.unsetAllMarks())} title="Clear formatting">Tx</button>
  <span class="hint">Esc to finish</span>
</div>

<style>
  .bar {
    position: fixed; z-index: 50; display: flex; align-items: center; gap: 2px; padding: 4px; max-width: calc(100vw - 16px); flex-wrap: wrap;
    border: 1px solid var(--line-strong); border-radius: 8px; background: var(--panel); box-shadow: var(--shadow);
  }
  button { display: inline-flex; align-items: center; justify-content: center; min-width: 26px; height: 26px; padding: 0 5px; border: 0; border-radius: 5px; background: transparent; cursor: pointer; color: var(--text); font-size: 12px; font-weight: 600; }
  button:hover { background: var(--panel-2); }
  button.on { background: var(--accent-soft); color: var(--accent); }
  select { width: auto; height: 26px; padding: 0 4px; font-size: 12px; }
  input[type='color'] { width: 26px; height: 26px; }
  i { width: 1px; height: 18px; margin: 0 3px; background: var(--line); }
  .hint { margin-left: 4px; padding: 0 4px; color: var(--muted); font-size: 11px; white-space: nowrap; }
  :global(.cl-edit) { outline: none; min-height: 1em; cursor: text; }
  :global(.cl-edit p.is-empty:first-child::before) { content: attr(data-placeholder); color: #999; float: left; height: 0; pointer-events: none; }
  :global(.cl-edit blockquote) { margin: 0 0 .6em; padding-left: 1em; border-left: 3px solid #ccc; font-style: italic; }
  :global(.cl-edit s, .cl-edit del) { text-decoration: line-through; }
</style>
