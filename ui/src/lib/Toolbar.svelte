<script lang="ts">
  import Icon from './Icon.svelte';
  import { ed, type InsertKind } from './store.svelte';

  const tools: { kind: InsertKind; icon: string; label: string; files?: 'image' | 'gallery' | 'media' | 'panzoom' }[] = [
    { kind: 'text', icon: 'text', label: 'Text box' },
    { kind: 'rect', icon: 'rect', label: 'Rectangle' },
    { kind: 'ellipse', icon: 'ellipse', label: 'Ellipse' },
    { kind: 'image', icon: 'image', label: 'Image…', files: 'image' },
    { kind: 'button', icon: 'button', label: 'Button' },
    { kind: 'gallery', icon: 'gallery', label: 'Image gallery…', files: 'gallery' },
    { kind: 'quiz', icon: 'quiz', label: 'Quiz' },
    { kind: 'media', icon: 'media', label: 'Video or audio…', files: 'media' },
    { kind: 'panzoom', icon: 'panzoom', label: 'Pan & zoom image…', files: 'panzoom' },
    { kind: 'html', icon: 'html', label: 'HTML' },
  ];

  const steps = [0.25, 0.33, 0.5, 0.67, 0.75, 1, 1.25, 1.5, 2];
  function zoomBy(dir: 1 | -1) {
    const z = ed.zoomMode === 'fit' ? lastFit() : ed.zoomMode;
    const next = dir > 0 ? steps.find((s) => s > z + 0.01) : [...steps].reverse().find((s) => s < z - 0.01);
    if (next) ed.zoomMode = next;
  }
  const lastFit = () => {
    const vp = document.querySelector('.viewport') as HTMLElement | null;
    if (!vp || !ed.book) return 1;
    return Math.max(0.1, Math.min((vp.clientWidth - 72) / ed.book.page_size.w, (vp.clientHeight - 72) / ed.book.page_size.h));
  };

  const errors = $derived(ed.issues.filter((i) => i.severity === 'error').length);
  const warnings = $derived(ed.issues.filter((i) => i.severity === 'warning').length);
  let exportMenuOpen = $state(false);
</script>

<svelte:window onclick={(e) => {
  const t = e.target as HTMLElement;
  if (!t.closest('.export-dropdown')) exportMenuOpen = false;
}} />

<header>
  <div class="title">
    <button class="icon-btn" onclick={() => ed.closeProject()} title="Close book"><Icon name="book" /></button>
    <strong>{ed.status.title || 'Untitled'}</strong>
    {#if ed.status.backing_file}
      {@const ext = ed.status.backing_file.toLowerCase().split('.').pop() ?? ''}
      {@const badgeLabel = ext === 'epub' ? 'EPUB' : ext === 'iba' ? 'IBA' : ext === 'ibooks' ? 'iBooks' : 'PubCoder'}
      <span class="badge badge-{ext}" title={`Editing in-place: ${ed.status.backing_file}`}>
        {badgeLabel}
      </span>
    {/if}
    {#if ed.status.dirty}<span class="dot" title="Unsaved changes"></span>{/if}
  </div>

  <div class="group">
    <button class="icon-btn" onclick={() => ed.save()} disabled={!ed.status.dirty} title="Save (Ctrl+S)"><Icon name="save" /></button>
    <button class="icon-btn" onclick={() => ed.undo()} disabled={!ed.status.can_undo} title={ed.status.undo_label ? `Undo ${ed.status.undo_label} (Ctrl+Z)` : 'Undo'}><Icon name="undo" /></button>
    <button class="icon-btn" onclick={() => ed.redo()} disabled={!ed.status.can_redo} title={ed.status.redo_label ? `Redo ${ed.status.redo_label} (Ctrl+Y)` : 'Redo'}><Icon name="redo" /></button>
  </div>

  <div class="sep"></div>

  <div class="group" class:off={ed.preview}>
    {#each tools as t}
      <button class="icon-btn" disabled={ed.preview} title={`Insert ${t.label}`} onclick={() => (t.files ? ed.insertWithFiles(t.files) : ed.insert(t.kind))}><Icon name={t.icon} /></button>
    {/each}
  </div>

  <div class="spacer"></div>

  <div class="group">
    <button class="icon-btn" class:active={ed.showHidden} onclick={() => ed.setShowHidden(!ed.showHidden)} disabled={ed.preview} title={ed.showHidden ? 'Hidden objects are shown faded. Click to hide them while editing.' : 'Hidden objects are not drawn. Click to show them faded.'}><Icon name={ed.showHidden ? 'eye' : 'eyeoff'} /></button>
    <button class="icon-btn" onclick={() => zoomBy(-1)} title="Zoom out"><Icon name="minus" size={16} /></button>
    <button class="btn small" class:primary={ed.zoomMode === 'fit'} onclick={() => (ed.zoomMode = 'fit')} title="Fit page to window"><Icon name="fit" size={14} /> {ed.zoomMode === 'fit' ? 'Fit' : Math.round((ed.zoomMode as number) * 100) + '%'}</button>
    <button class="icon-btn" onclick={() => zoomBy(1)} title="Zoom in"><Icon name="plus" size={16} /></button>
  </div>

  <div class="sep"></div>

  <button class="btn" class:primary={ed.preview} disabled={!!ed.masterMode} onclick={() => (ed.preview ? (ed.preview = false) : ed.startPreview())} title="Try the page as a reader would">
    <Icon name="play" size={14} /> {ed.preview ? 'Back to editing' : 'Preview'}
  </button>
  <button class="btn" onclick={() => { ed.issuesOpen = true; ed.validate(); }} title="Check the book for problems">
    <Icon name="warn" size={15} />
    {#if errors}<span class="badge err">{errors}</span>{/if}{#if warnings}<span class="badge warn">{warnings}</span>{/if}
    Check
  </button>
  <button class="btn imp" onclick={() => ed.openImport()} title="Import a book made in another tool" aria-label="Import a book"><Icon name="import" size={15} /><span class="lbl">Import…</span></button>

  <div class="export-dropdown">
    <button class="btn primary" onclick={(e) => { e.stopPropagation(); exportMenuOpen = !exportMenuOpen; }} title="Export options">
      <Icon name="export" size={15} /> Export ▾
    </button>
    {#if exportMenuOpen}
      <div class="export-menu">
        <button class="menu-item" onclick={() => { exportMenuOpen = false; ed.exportEpub(); }}><Icon name="export" size={14} /> EPUB 3 (.epub)</button>
        <button class="menu-item" onclick={() => { exportMenuOpen = false; ed.exportIbooks(); }}><Icon name="book" size={14} /> Apple Books (.ibooks)</button>
        <button class="menu-item" onclick={() => { exportMenuOpen = false; ed.exportIba(); }}><Icon name="book" size={14} /> iBooks Author (.iba)</button>
        <button class="menu-item" onclick={() => { exportMenuOpen = false; ed.exportPubcoder(); }}><Icon name="book" size={14} /> PubCoder (.pubcoder)</button>
        <button class="menu-item" onclick={() => { exportMenuOpen = false; ed.exportWeb(); }}><Icon name="play" size={14} /> Web Publication (HTML)</button>
        <button class="menu-item" onclick={() => { exportMenuOpen = false; ed.exportPdf(); }}><Icon name="rect" size={14} /> PDF Document (.pdf)</button>
      </div>
    {/if}
  </div>
</header>

<style>
  header { display: flex; align-items: center; gap: 6px; height: 48px; padding: 0 12px; border-bottom: 1px solid var(--line); background: var(--panel); position: relative; }
  .title { display: flex; align-items: center; gap: 6px; min-width: 0; max-width: 260px; margin-right: 8px; }
  .title strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--warn); flex: none; }
  .group { display: flex; align-items: center; gap: 2px; }
  .group.off { opacity: 0.4; }
  .imp { padding: 0 8px; }
  .imp .lbl { display: none; }
  @media (min-width: 1400px) {
    .imp { padding: 0 12px; }
    .imp .lbl { display: inline; }
  }
  .badge { min-width: 16px; padding: 0 4px; border-radius: 8px; color: #fff; font-size: 11px; font-weight: 700; text-align: center; }
  .badge.err { background: var(--danger); }
  .badge.warn { background: var(--warn); }
  .badge-pubcoder { background: #6366f1; padding: 2px 6px; border-radius: 6px; font-size: 10px; font-weight: 600; text-transform: uppercase; }
  .badge-epub { background: #10b981; padding: 2px 6px; border-radius: 6px; font-size: 10px; font-weight: 600; text-transform: uppercase; }
  .badge-iba { background: #0284c7; padding: 2px 6px; border-radius: 6px; font-size: 10px; font-weight: 600; text-transform: uppercase; }
  .badge-ibooks { background: #d97706; padding: 2px 6px; border-radius: 6px; font-size: 10px; font-weight: 600; text-transform: uppercase; }
  .export-dropdown { position: relative; display: inline-flex; }
  .export-menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    min-width: 200px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.25);
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    z-index: 1000;
  }
  .menu-item {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border: none;
    background: transparent;
    border-radius: 6px;
    color: var(--fg);
    font-size: 13px;
    cursor: pointer;
    text-align: left;
    width: 100%;
    transition: background 0.15s ease;
  }
  .menu-item:hover {
    background: var(--panel-2);
    color: var(--accent);
  }
</style>
