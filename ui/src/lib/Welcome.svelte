<script lang="ts">
  import { call } from './api';
  import { ed } from './store.svelte';
  import Icon from './Icon.svelte';
  import ImportForm from './ImportForm.svelte';

  let title = $state('My Book');
  let folder = $state('');
  let openPath = $state('');

  const safe = (s: string) => s.replace(/[^\w\- ]+/g, '').trim() || 'Book';

  async function pickFolder(): Promise<string | null> {
    try {
      return await call<string | null>('pick_folder', { title: 'Choose a folder' });
    } catch (e) {
      ed.fail(e);
      return null;
    }
  }

  async function createBook() {
    const base = folder.trim() || (await pickFolder());
    if (!base) return;
    folder = base;
    await ed.newProject(`${base}/${safe(title)}.colophon`, title.trim() || 'Untitled Book');
  }

  async function openBook() {
    const p = openPath.trim() || (await pickFolder());
    if (p) await ed.openProject(p);
  }

  async function openInPlaceFile() {
    try {
      const files = await call<string[] | null>('pick_files', { title: 'Edit Book In Place', filter: 'in_place', multiple: false });
      if (files && files.length > 0) {
        await ed.openProject(files[0]);
      }
    } catch (e) {
      ed.fail(e);
    }
  }

  async function showcase() {
    const base = folder.trim() || (await pickFolder());
    if (!base) return;
    folder = base;
    await ed.newDemo(`${base}/Colophon Showcase.colophon`);
  }
</script>

<div class="welcome">
  <div class="hero">
    <div class="mark"><Icon name="book" size={30} /></div>
    <h1>Colophon</h1>
    <p>Author interactive books and publish them as EPUB.</p>
  </div>

  <div class="cards">
    <section>
      <h2>New book</h2>
      <label class="field"><span>Title</span><input type="text" bind:value={title} onkeydown={(e) => e.key === 'Enter' && createBook()} /></label>
      <label class="field"><span>Folder (the book is created inside it)</span><input type="text" bind:value={folder} placeholder="Choose with the button, or paste a path" /></label>
      <div class="actions">
        <button class="btn primary" onclick={createBook}>Create book</button>
        <button class="btn" onclick={showcase} title="A small book that uses every object type">Create the showcase</button>
      </div>
    </section>

    <section>
      <h2>Open</h2>
      <label class="field"><span>A book folder or editable file</span><input type="text" bind:value={openPath} placeholder="Choose with the button, or paste a path" onkeydown={(e) => e.key === 'Enter' && openBook()} /></label>
      <div class="actions">
        <button class="btn primary" onclick={openBook}><Icon name="folder" size={16} /> Open folder…</button>
        <button class="btn" onclick={openInPlaceFile} title="Edit a .pubcoder, .epub, .iba, or .ibooks file directly in place without importing"><Icon name="book" size={16} /> Edit in place…</button>
      </div>
      <p class="inplace-note">Supported in-place formats: <code>.pubcoder</code>, <code>.epub</code>, <code>.iba</code>, <code>.ibooks</code></p>

      {#if ed.recent.length}
        <h3>Recent</h3>
        <ul>
          {#each ed.recent as r}
            <li><button class="recent" onclick={() => ed.openProject(r.path)}><strong>{r.title || 'Untitled'}</strong><small>{r.path}</small></button></li>
          {/each}
        </ul>
      {/if}
    </section>

    <section class="import">
      <h2>Import a book</h2>
      <ImportForm />
    </section>
  </div>
</div>

<style>
  .welcome { height: 100%; overflow: auto; display: flex; flex-direction: column; align-items: center; gap: 28px; padding: 56px 24px; }
  .hero { text-align: center; }
  .mark { display: inline-grid; place-items: center; width: 56px; height: 56px; border-radius: 16px; background: var(--accent); color: var(--accent-fg); }
  h1 { margin: 12px 0 2px; font-size: 30px; letter-spacing: -0.02em; }
  .hero p { margin: 0; color: var(--muted); font-size: 15px; }
  .cards { display: grid; grid-template-columns: repeat(auto-fit, minmax(320px, 1fr)); gap: 20px; width: min(860px, 100%); }
  section { padding: 20px; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); box-shadow: var(--shadow); display: flex; flex-direction: column; gap: 12px; }
  section.import { grid-column: 1 / -1; }
  h2 { margin: 0; font-size: 16px; }
  h3 { margin: 8px 0 0; font-size: 11px; text-transform: uppercase; letter-spacing: 0.06em; color: var(--muted); }
  .actions { display: flex; gap: 8px; flex-wrap: wrap; }
  ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .recent { display: flex; flex-direction: column; align-items: flex-start; width: 100%; padding: 8px 10px; border: 1px solid transparent; border-radius: 8px; background: transparent; cursor: pointer; text-align: left; }
  .recent:hover { background: var(--panel-2); border-color: var(--line); }
  .recent small { color: var(--muted); max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .inplace-note { margin: 4px 0 0; font-size: 12px; color: var(--muted); line-height: 1.4; }
  .inplace-note code { font-size: 11px; padding: 2px 4px; border-radius: 4px; background: var(--panel-2); font-family: monospace; }
</style>
