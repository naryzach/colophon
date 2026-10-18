<script lang="ts">
  import { assetUrl, call } from '../api';
  import { ed } from '../store.svelte';
  import type { BookProps, Master, Metadata } from '../types';
  import Section from './Section.svelte';

  const book = $derived(ed.book);
  const meta = $derived(book?.meta);

  function setMeta(fn: (m: Metadata) => void) {
    if (!meta) return;
    const m = $state.snapshot(meta) as Metadata;
    fn(m);
    void ed.setMeta(m);
  }

  function props(): BookProps {
    return {
      page_size: { ...book!.page_size },
      fonts: $state.snapshot(book!.fonts ?? []) as BookProps['fonts'],
      css: book!.css ?? '',
      js: book!.js ?? '',
      default_master: book!.default_master ?? null,
      cover: book!.cover ?? null,
    };
  }

  function setProps(fn: (p: BookProps) => void) {
    const p = props();
    fn(p);
    void ed.setProps(p);
  }

  const sizes: [string, number, number][] = [
    ['iPad landscape 1024 × 768', 1024, 768],
    ['iPad portrait 768 × 1024', 768, 1024],
    ['iPad Pro 1366 × 1024', 1366, 1024],
    ['HD 1920 × 1080', 1920, 1080],
    ['Square 1000 × 1000', 1000, 1000],
  ];
  const sizeKey = $derived(`${book?.page_size.w}x${book?.page_size.h}`);

  async function addFont() {
    const [path] = await ed.chooseAssets('fonts', false);
    if (!path) return;
    const guess = (path.split('/').pop() ?? '').replace(/\.[^.]+$/, '').replace(/[-_]/g, ' ');
    const family = prompt('Font family name (used in CSS and the text editor):', guess);
    if (!family) return;
    setProps((p) => p.fonts.push({ family: family.trim(), weight: 400, src: path }));
  }

  const masters = $derived(book?.masters ?? []);
  function setMasters(fn: (m: Master[]) => void) {
    const m = $state.snapshot(masters) as Master[];
    fn(m);
    void ed.edit('Edit masters', [{ op: 'set_masters', masters: m }]);
  }

  async function addMaster() {
    const m = await call<Master>('new_master', { name: `Master ${masters.length + 1}` });
    setMasters((all) => all.push(m));
  }

  async function chooseCover() {
    const [path] = await ed.chooseAssets('images', false);
    if (path) setProps((p) => (p.cover = path));
  }
</script>

{#if book && meta}
  <Section title="Book details">
    <label class="field"><span>Title</span><input type="text" value={meta.title} onchange={(e) => setMeta((m) => (m.title = e.currentTarget.value))} /></label>
    <label class="field" style="margin-top:8px"><span>Authors (comma separated)</span><input type="text" value={(meta.authors ?? []).join(', ')} onchange={(e) => setMeta((m) => (m.authors = e.currentTarget.value.split(',').map((s) => s.trim()).filter(Boolean)))} /></label>
    <div class="grid2" style="margin-top:8px">
      <label class="field"><span>Language</span><input type="text" value={meta.language} onchange={(e) => setMeta((m) => (m.language = e.currentTarget.value.trim() || 'en'))} /></label>
      <label class="field"><span>Publisher</span><input type="text" value={meta.publisher ?? ''} onchange={(e) => setMeta((m) => (m.publisher = e.currentTarget.value || undefined))} /></label>
    </div>
    <label class="field" style="margin-top:8px"><span>Description</span><textarea rows="3" style="font-family:inherit;font-size:13px" value={meta.description ?? ''} onchange={(e) => setMeta((m) => (m.description = e.currentTarget.value || undefined))}></textarea></label>
    <label class="field" style="margin-top:8px"><span>Rights</span><input type="text" value={meta.rights ?? ''} placeholder="© 2026 …" onchange={(e) => setMeta((m) => (m.rights = e.currentTarget.value || undefined))} /></label>
  </Section>

  <Section title="Page size & cover">
    <label class="field"><span>Page size (existing objects are not rescaled)</span>
      <select value={sizes.some((s) => `${s[1]}x${s[2]}` === sizeKey) ? sizeKey : 'custom'} onchange={(e) => { const [w, h] = e.currentTarget.value.split('x').map(Number); if (w && h) setProps((p) => (p.page_size = { w, h })); }}>
        {#each sizes as s}<option value={`${s[1]}x${s[2]}`}>{s[0]}</option>{/each}
        <option value="custom">Custom ({book.page_size.w} × {book.page_size.h})</option>
      </select>
    </label>
    <div class="row" style="margin-top:8px">
      {#if book.cover}<img class="cover" src={assetUrl(book.cover)} alt="Cover" />{/if}
      <button class="btn small" onclick={chooseCover}>{book.cover ? 'Change cover…' : 'Choose cover image…'}</button>
      {#if book.cover}<button class="btn small" onclick={() => setProps((p) => (p.cover = null))}>Remove</button>{/if}
    </div>
  </Section>

  <Section title="Masters">
    <p class="muted" style="margin:0 0 8px;font-size:12px">A master holds what repeats on pages: headers, footers, page numbers.</p>
    {#each masters as m, i (m.id)}
      <div class="row">
        <input class="grow" type="text" value={m.name} onchange={(e) => setMasters((all) => (all[i].name = e.currentTarget.value))} />
        <button class="btn small" onclick={() => ed.editMaster(m.id)} title="Edit what this master shows on pages">Edit</button>
        <button class="btn small" class:primary={book.default_master === m.id} onclick={() => setProps((p) => (p.default_master = book.default_master === m.id ? null : m.id))} title="Use on every page that has no master of its own">{book.default_master === m.id ? 'Default' : 'Make default'}</button>
        <button class="icon-btn tiny" onclick={() => confirm(`Delete master “${m.name}”?`) && setMasters((all) => all.splice(i, 1))} title="Delete master">×</button>
      </div>
    {/each}
    <button class="btn small" onclick={addMaster}>+ New master</button>
  </Section>

  <Section title="Fonts" open={false}>
    {#each book.fonts ?? [] as f, i}
      <div class="row"><span class="grow">{f.family} <span class="muted">{f.src.split('/').pop()}</span></span><button class="icon-btn tiny" onclick={() => setProps((p) => p.fonts.splice(i, 1))} title="Remove font">×</button></div>
    {/each}
    <button class="btn small" onclick={addFont}>+ Embed a font file…</button>
  </Section>

  <Section title="Book stylesheet (CSS)" open={false}>
    <textarea rows="10" spellcheck="false" value={book.css ?? ''} placeholder={'p { font-size: 20px; }\nh1 { color: #0b6e7a; }'} onchange={(e) => setProps((p) => (p.css = e.currentTarget.value))}></textarea>
    <p class="muted" style="font-size:12px">Applies to every page, and inside the editor canvas too. Use <code>url(assets/…)</code> for files in the book.</p>
  </Section>

  <Section title="Advanced & Scripting (JavaScript)" open={false}>
    <textarea rows="10" spellcheck="false" value={book.js ?? ''} placeholder={'// Global JavaScript: executes on all pages\nwindow.myBookHelper = function() {\n  console.log("Book loaded");\n};'} onchange={(e) => setProps((p) => (p.js = e.currentTarget.value))}></textarea>
    <p class="muted" style="font-size:12px">Global JavaScript code loaded across all pages in EPUB export, standalone web players, and previews. Use this for interactive logic, sound managers, state persistence, or math helpers.</p>
    <div class="row" style="margin-top:6px;gap:4px">
      <button class="btn tiny" onclick={() => setProps((p) => (p.js = (p.js ? p.js + '\n\n' : '') + '// Save reading position\nwindow.saveProgress = function(pageId) {\n  localStorage.setItem("book_last_page", pageId);\n};'))}>+ Save progress</button>
      <button class="btn tiny" onclick={() => setProps((p) => (p.js = (p.js ? p.js + '\n\n' : '') + '// Global sound player\nwindow.playSound = function(src) {\n  new Audio(src).play();\n};'))}>+ Audio player</button>
    </div>
  </Section>
{/if}

<style>
  .cover { width: 40px; height: 52px; object-fit: cover; border: 1px solid var(--line); border-radius: 3px; }
</style>
