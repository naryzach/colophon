<script lang="ts">
  // A small rich-text field (bold / italic / underline) for quiz text, feedback and captions.
  import { onMount } from 'svelte';
  import { Editor } from '@tiptap/core';
  import StarterKit from '@tiptap/starter-kit';
  import Icon from '../Icon.svelte';

  let { value, onchange, placeholder = '' }: { value: string; onchange: (html: string) => void; placeholder?: string } = $props();

  let el: HTMLDivElement;
  let editor: Editor | undefined;
  let last = '';
  let focused = $state(false);
  let tick = $state(0);

  const clean = (h: string) => (h === '<p></p>' ? '' : h);

  onMount(() => {
    last = value;
    editor = new Editor({
      element: el,
      content: value,
      extensions: [StarterKit.configure({ heading: false, blockquote: false, codeBlock: false, horizontalRule: false, code: false, strike: false })],
      editorProps: { attributes: { class: 'ri', 'data-placeholder': placeholder } },
      onFocus: () => (focused = true),
      onTransaction: () => tick++,
      onBlur: () => {
        focused = false;
        const h = clean(editor!.getHTML());
        if (h !== last) {
          last = h;
          onchange(h);
        }
      },
    });
    return () => editor?.destroy();
  });

  // Reflect external changes (undo/redo) when the user is not typing here.
  $effect(() => {
    const v = value;
    if (editor && !focused && v !== last) {
      editor.commands.setContent(v, { emitUpdate: false });
      last = v;
    }
  });

  const on = (n: string) => (void tick, !!editor?.isActive(n));
  const run = (f: (c: ReturnType<Editor['chain']>) => ReturnType<Editor['chain']>) => f(editor!.chain().focus()).run();
</script>

<div class="rich" class:focused>
  <div class="bar" class:show={focused}>
    <button class:on={on('bold')} onmousedown={(e) => (e.preventDefault(), run((c) => c.toggleBold()))} title="Bold"><Icon name="bold" size={13} /></button>
    <button class:on={on('italic')} onmousedown={(e) => (e.preventDefault(), run((c) => c.toggleItalic()))} title="Italic"><Icon name="italic" size={13} /></button>
    <button class:on={on('underline')} onmousedown={(e) => (e.preventDefault(), run((c) => c.toggleUnderline()))} title="Underline"><Icon name="underline" size={13} /></button>
  </div>
  <div bind:this={el}></div>
</div>

<style>
  .rich { border: 1px solid var(--line-strong); border-radius: 6px; background: var(--panel); }
  .rich.focused { border-color: var(--accent); box-shadow: 0 0 0 2px var(--accent-soft); }
  .bar { display: none; gap: 2px; padding: 2px 3px; border-bottom: 1px solid var(--line); }
  .bar.show { display: flex; }
  .bar button { display: inline-flex; align-items: center; justify-content: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 4px; background: transparent; cursor: pointer; color: var(--text); }
  .bar button:hover { background: var(--panel-2); }
  .bar button.on { background: var(--accent-soft); color: var(--accent); }
  :global(.ri) { min-height: 26px; padding: 4px 8px; outline: none; font-size: 13px; line-height: 1.4; }
  :global(.ri p) { margin: 0 0 4px; }
  :global(.ri p:last-child) { margin-bottom: 0; }
  :global(.ri p.is-editor-empty:first-child::before) { content: attr(data-placeholder); color: var(--muted); float: left; height: 0; pointer-events: none; }
</style>
