<script lang="ts">
  import { onMount } from 'svelte';
  import { ed } from './lib/store.svelte';
  import Welcome from './lib/Welcome.svelte';
  import Toolbar from './lib/Toolbar.svelte';
  import PagesPanel from './lib/PagesPanel.svelte';
  import Canvas from './lib/Canvas.svelte';
  import Inspector from './lib/Inspector.svelte';
  import StatusBar from './lib/StatusBar.svelte';
  import ImportDialogs from './lib/ImportDialogs.svelte';

  onMount(() => void ed.init());

  // The book's fonts and CSS apply only inside `.cl-stage`, so they can never restyle the editor itself.
  let styleEl: HTMLStyleElement | undefined;
  $effect(() => {
    const s = ed.styles;
    if (!styleEl) {
      styleEl = document.createElement('style');
      styleEl.id = 'colophon-book-css';
      document.head.appendChild(styleEl);
    }
    styleEl.textContent = s ? `${s.fonts}\n.cl-stage {\n${s.widgets}\n${s.book}\n}` : '';
  });

  function typing(t: EventTarget | null) {
    const el = t as HTMLElement | null;
    return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable);
  }

  function onKey(e: KeyboardEvent) {
    if (!ed.status.open || typing(e.target) || ed.editingText || ed.modalOpen) return;
    const mod = e.ctrlKey || e.metaKey;
    const k = e.key.toLowerCase();
    if (mod && k === 's') return void (e.preventDefault(), ed.save());
    if (mod && k === 'z') return void (e.preventDefault(), e.shiftKey ? ed.redo() : ed.undo());
    if (mod && k === 'y') return void (e.preventDefault(), ed.redo());
    if (mod && k === 'c') return void (e.preventDefault(), ed.copy());
    if (mod && k === 'x') return void (e.preventDefault(), ed.copy(true));
    if (mod && k === 'v') return void (e.preventDefault(), ed.paste());
    if (mod && k === 'd') return void (e.preventDefault(), ed.duplicateSelected());
    if (mod && k === 'a') {
      e.preventDefault();
      return ed.setSelection((ed.page?.objects ?? []).filter((o) => !o.locked).map((o) => o.id));
    }
    if (ed.preview) return;
    if (e.key === 'Delete' || e.key === 'Backspace') return void (e.preventDefault(), ed.deleteSelected());
    if (e.key === 'Escape') return void (ed.selection = []);
    if (e.key === 'Enter' && ed.selected.length === 1 && ed.selected[0].kind.type === 'text') return void (e.preventDefault(), (ed.editingText = ed.selected[0].id));
    if (e.key === ']') return void ed.reorder(mod ? 'front' : 'forward');
    if (e.key === '[') return void ed.reorder(mod ? 'back' : 'backward');
    const step = e.shiftKey ? 10 : 1;
    const arrows: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
    if (arrows[e.key] && ed.selection.length) return void (e.preventDefault(), ed.nudge(...arrows[e.key]));
    if (e.key === 'PageDown' || e.key === 'PageUp') {
      const pages = ed.book?.pages ?? [];
      const next = pages[ed.pageIndex + (e.key === 'PageDown' ? 1 : -1)];
      if (next) return void (e.preventDefault(), ed.selectPage(next.id));
    }
  }

  function beforeUnload(e: BeforeUnloadEvent) {
    if (ed.status.dirty) e.preventDefault();
  }
</script>

<svelte:window onkeydown={onKey} onbeforeunload={beforeUnload} />

<!-- `inert` keeps keyboard focus inside an open dialog. -->
<div class="shell" inert={ed.modalOpen}>
  {#if !ed.status.open}
    <Welcome />
  {:else}
    <div class="app">
      <Toolbar />
      <div class="main">
        <PagesPanel />
        <Canvas />
        <Inspector />
      </div>
      <StatusBar />
    </div>
  {/if}
</div>

<ImportDialogs />

{#if ed.toast}
  <div class="toast" class:error={ed.toast.kind === 'error'} role="status">{ed.toast.text}</div>
{/if}
{#if ed.busy}<div class="busy" aria-hidden="true"></div>{/if}

{#if ed.opening}
  <div class="opening-overlay" role="status" aria-live="polite">
    <div class="opening-card">
      <div class="opening-spinner"></div>
      <div class="opening-title">Opening {ed.opening}…</div>
      <div class="opening-sub">Unpacking pages and media files, please wait</div>
    </div>
  </div>
{/if}

<style>
  .shell { height: 100%; }
  .app { display: flex; flex-direction: column; height: 100%; }
  .main { flex: 1; min-height: 0; display: flex; }
  .toast {
    position: fixed; left: 50%; bottom: 44px; z-index: 300; max-width: min(640px, 90vw); transform: translateX(-50%); padding: 9px 16px;
    border-radius: 8px; background: var(--text); color: var(--bg); box-shadow: var(--shadow); font-weight: 500;
  }
  .toast.error { background: var(--danger); color: #fff; }
  .busy { position: fixed; left: 0; right: 0; top: 0; height: 2px; z-index: 200; background: linear-gradient(90deg, transparent, var(--accent), transparent); background-size: 40% 100%; background-repeat: no-repeat; animation: slide 1s linear infinite; }
  @keyframes slide { from { background-position: -40% 0; } to { background-position: 140% 0; } }

  .opening-overlay {
    position: fixed; inset: 0; z-index: 1000;
    background: rgba(0, 0, 0, 0.45);
    backdrop-filter: blur(4px);
    display: flex; align-items: center; justify-content: center;
  }
  .opening-card {
    background: var(--bg); color: var(--text);
    border: 1px solid var(--border);
    border-radius: 12px; padding: 28px 36px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.28);
    display: flex; flex-direction: column; align-items: center; gap: 12px;
    max-width: 440px; text-align: center;
  }
  .opening-spinner {
    width: 36px; height: 36px;
    border: 3px solid var(--border);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
  .opening-title { font-size: 16px; font-weight: 600; }
  .opening-sub { font-size: 13px; color: var(--muted); }
</style>
