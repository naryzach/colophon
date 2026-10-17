<script lang="ts">
  import { ed } from '../store.svelte';
  import ColorField from './ColorField.svelte';
  import Section from './Section.svelte';

  // Always the real page, even while a master is being edited.
  const page = $derived(ed.book?.pages.find((p) => p.id === ed.pageId) ?? null);
  const masters = $derived(ed.book?.masters ?? []);
  const masterChoice = $derived(page?.no_master ? '__none' : (page?.master ?? ''));

  const set = (label: string, fn: (p: NonNullable<typeof page>) => void) => ed.commitPage(label, fn);
</script>

{#if page}
  <Section title="Page">
    <label class="field"><span>Title (shown in the page list and contents)</span>
      <input type="text" value={page.title} onchange={(e) => set('Page title', (p) => (p.title = e.currentTarget.value))} />
    </label>
    <label class="field" style="margin-top:8px"><span>Starts a chapter called…</span>
      <input type="text" value={page.chapter ?? ''} placeholder="(not a chapter start)" onchange={(e) => set('Chapter', (p) => (p.chapter = e.currentTarget.value.trim() || undefined))} />
    </label>
    <div style="height:8px"></div>
    <ColorField label="Background" value={page.background} onchange={(v) => set('Page background', (p) => (p.background = v))} />
  </Section>

  <Section title="Master (headers, footers, page numbers)">
    <label class="field"><span>Master for this page</span>
      <select
        value={masterChoice}
        onchange={(e) => {
          const v = e.currentTarget.value;
          set('Page master', (p) => {
            delete p.master;
            delete p.no_master;
            if (v === '__none') p.no_master = true;
            else if (v) p.master = v;
          });
        }}
      >
        <option value="">Book default{ed.book?.default_master ? ` (${masters.find((m) => m.id === ed.book?.default_master)?.name ?? '?'})` : ' (none)'}</option>
        <option value="__none">No master</option>
        {#each masters as m}<option value={m.id}>{m.name}</option>{/each}
      </select>
    </label>
    {@const used = page.no_master ? undefined : (page.master ?? ed.book?.default_master)}
    {#if used && masters.some((m) => m.id === used)}
      <button class="btn small" style="margin-top:8px" onclick={() => ed.editMaster(used)}>Edit this master…</button>
    {/if}
    <p class="muted" style="font-size:12px">Masters are created in the <em>Book</em> tab.</p>
  </Section>

  <Section title="Actions">
    <div class="row">
      <button class="btn small" onclick={() => ed.duplicatePage(page.id)}>Duplicate page</button>
      <button class="btn small danger" onclick={() => confirm('Delete this page?') && ed.deletePage(page.id)}>Delete page</button>
    </div>
  </Section>
{/if}
