<script lang="ts">
  import Icon from './Icon.svelte';
  import ImportForm from './ImportForm.svelte';
  import { formatBytes, plural } from './format';
  import { ed } from './store.svelte';

  const report = $derived(ed.importReport);
  const unsupported = $derived(report ? Object.entries(report.unsupported).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])) : []);
  const unsupportedTotal = $derived(unsupported.reduce((n, [, count]) => n + count, 0));

  const errors = $derived(ed.issues.filter((i) => i.severity === 'error').length);
  const warnings = $derived(ed.issues.filter((i) => i.severity === 'warning').length);
  const notes = $derived(ed.issues.length - errors - warnings);
  const summary = $derived(
    [
      { kind: 'err', text: plural(errors, 'error'), n: errors },
      { kind: 'warn', text: plural(warnings, 'warning'), n: warnings },
      { kind: 'plain', text: plural(notes, 'note'), n: notes },
    ].filter((p) => p.n > 0),
  );
  // Errors first, then warnings, then notes; the dialog only has room for a few.
  const rank = { error: 0, warning: 1, info: 2 } as const;
  const topIssues = $derived([...ed.issues].sort((a, b) => rank[a.severity] - rank[b.severity]).slice(0, 5));
  const label = { error: 'Error', warning: 'Warning', info: 'Note' } as const;

  // The report's main button takes focus, so Enter dismisses it.
  let openButton = $state<HTMLButtonElement>();
  $effect(() => {
    if (report) openButton?.focus();
  });

  let seconds = $state(0);
  $effect(() => {
    if (ed.importing === null) return;
    seconds = 0;
    const timer = setInterval(() => seconds++, 1000);
    return () => clearInterval(timer);
  });

  function closeReport() {
    ed.importReport = null;
  }

  function showCheck() {
    ed.issuesOpen = true;
    closeReport();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Escape' || ed.importing !== null) return;
    if (ed.importReport) closeReport();
    else if (ed.importOpen) ed.importOpen = false;
  }
</script>

<svelte:window onkeydown={onKey} />

{#if ed.importing !== null}
  <div class="backdrop">
    <div class="modal progress" role="status" aria-live="polite">
      <div class="spinner" aria-hidden="true"></div>
      <div>
        <strong>Importing {ed.importing}…</strong>
        <p class="muted">{seconds} s. Large books take a while: the pictures, videos and fonts are copied into the new book. Please keep this window open.</p>
      </div>
    </div>
  </div>
{:else if ed.importOpen}
  <div class="backdrop">
    <div class="modal" role="dialog" aria-modal="true" aria-labelledby="import-title">
      <div class="head">
        <h2 id="import-title">Import a book</h2>
        <div class="spacer"></div>
        <button class="icon-btn tiny" onclick={() => (ed.importOpen = false)} title="Close"><Icon name="close" size={14} /></button>
      </div>
      <div class="body form"><ImportForm oncancel={() => (ed.importOpen = false)} /></div>
    </div>
  </div>
{:else if report}
  <div class="backdrop">
    <div class="modal report" role="dialog" aria-modal="true" aria-labelledby="report-title">
      <div class="head">
        <div class="badge ok"><Icon name="check" size={16} /></div>
        <div class="titles">
          <h2 id="report-title">Import report</h2>
          <span class="muted name">{report.title || 'Untitled'}</span>
        </div>
        <div class="spacer"></div>
        <button class="icon-btn tiny" onclick={closeReport} title="Close"><Icon name="close" size={14} /></button>
      </div>

      <div class="body">
        <div class="stats">
          <div><b>{report.pages.toLocaleString('en-US')}</b><span>{report.pages === 1 ? 'page' : 'pages'}</span></div>
          <div><b>{report.objects.toLocaleString('en-US')}</b><span>{report.objects === 1 ? 'object' : 'objects'}</span></div>
          <div><b>{report.assets.toLocaleString('en-US')}</b><span>{report.assets === 1 ? 'file' : 'files'} ({formatBytes(report.asset_bytes)})</span></div>
        </div>

        <p class="where">Saved as <code>{report.path}</code></p>

        <h3>Could not be converted</h3>
        {#if unsupported.length}
          <p class="note">{plural(unsupportedTotal, 'item')} had no equivalent in Colophon. Where one was a whole object, a visible placeholder marks its place.</p>
          <ul class="kinds">
            {#each unsupported as [kind, count]}
              <li><code>{kind}</code><span class="count">× {count}</span></li>
            {/each}
          </ul>
        {:else}
          <p class="good"><Icon name="check" size={15} /> Everything was converted.</p>
        {/if}

        <h3>Warnings{report.warnings.length ? ` (${report.warnings.length})` : ''}</h3>
        {#if report.warnings.length}
          <ul class="warnings">
            {#each report.warnings as w}<li>{w}</li>{/each}
          </ul>
        {:else}
          <p class="good"><Icon name="check" size={15} /> No warnings.</p>
        {/if}

        <h3>Book check</h3>
        {#if ed.issues.length === 0}
          <p class="good"><Icon name="check" size={15} /> No problems found.</p>
        {:else}
          <p class="note">
            {#each summary as part, i}{i ? ', ' : ''}<strong class={part.kind}>{part.text}</strong>{/each}
          </p>
          <ul class="issues">
            {#each topIssues as i}
              <li><span class="tag {i.severity}">{label[i.severity]}</span><span>{i.message}</span></li>
            {/each}
          </ul>
          {#if ed.issues.length > topIssues.length}<p class="note">…and {ed.issues.length - topIssues.length} more.</p>{/if}
        {/if}
      </div>

      <div class="foot">
        {#if ed.issues.length}<button class="btn" onclick={showCheck}>Show book check</button>{/if}
        <button class="btn primary" onclick={closeReport} bind:this={openButton}>Open book</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .backdrop { position: fixed; inset: 0; z-index: 150; display: grid; place-items: center; padding: 24px; background: rgba(10, 16, 24, 0.5); }
  .modal { display: flex; flex-direction: column; width: min(560px, 100%); max-height: calc(100dvh - 48px); border: 1px solid var(--line); border-radius: 12px; background: var(--panel); box-shadow: var(--shadow); }
  .head { display: flex; align-items: center; gap: 10px; padding: 14px 14px 10px 18px; }
  h2 { margin: 0; font-size: 16px; }
  h3 { margin: 16px 0 6px; font-size: 11px; font-weight: 700; letter-spacing: 0.06em; text-transform: uppercase; color: var(--muted); }
  .titles { display: flex; flex-direction: column; min-width: 0; }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .badge { flex: none; display: grid; place-items: center; width: 28px; height: 28px; border-radius: 50%; }
  .badge.ok { background: var(--accent-soft); color: var(--ok); }
  .body { padding: 4px 18px 16px; overflow-y: auto; min-height: 0; }
  .form { display: flex; flex-direction: column; gap: 12px; padding-top: 8px; }
  .foot { display: flex; justify-content: flex-end; gap: 8px; padding: 12px 18px; border-top: 1px solid var(--line); }

  .progress { flex-direction: row; align-items: center; gap: 16px; padding: 20px 24px; }
  .progress p { margin: 4px 0 0; }
  .spinner { flex: none; width: 28px; height: 28px; border: 3px solid var(--accent-soft); border-top-color: var(--accent); border-radius: 50%; animation: spin 0.9s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spinner { animation-duration: 3s; } }

  .stats { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; margin-top: 4px; }
  .stats div { display: flex; flex-direction: column; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel-2); }
  .stats b { font-size: 20px; letter-spacing: -0.01em; }
  .stats span { color: var(--muted); font-size: 12px; }
  .where { margin: 12px 0 0; color: var(--muted); font-size: 12px; overflow-wrap: anywhere; }
  code { font: 12px ui-monospace, 'Cascadia Mono', Consolas, monospace; }
  .note { margin: 0 0 6px; color: var(--muted); }
  .good { display: flex; align-items: center; gap: 6px; margin: 0; color: var(--ok); }
  .err { color: var(--danger); }
  .warn { color: var(--warn); }
  .plain { font-weight: 600; }
  ul { list-style: none; margin: 0; padding: 0; }
  .kinds li { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; padding: 4px 0; border-bottom: 1px solid var(--line); }
  .count { color: var(--muted); font-variant-numeric: tabular-nums; }
  .warnings { max-height: 150px; overflow-y: auto; border: 1px solid var(--line); border-radius: 8px; }
  .warnings li { padding: 6px 10px; border-bottom: 1px solid var(--line); font-size: 12px; overflow-wrap: anywhere; }
  .warnings li:last-child { border-bottom: 0; }
  .issues li { display: flex; align-items: baseline; gap: 8px; padding: 4px 0; }
  .tag { flex: none; width: 62px; padding: 1px 0; border-radius: 4px; text-align: center; font-size: 11px; font-weight: 700; color: #fff; }
  .tag.error { background: var(--danger); }
  .tag.warning { background: var(--warn); }
  .tag.info { background: var(--muted); }
</style>
