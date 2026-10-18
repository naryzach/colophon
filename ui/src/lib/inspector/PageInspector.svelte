<script lang="ts">
  import { ed } from '../store.svelte';
  import ColorField from './ColorField.svelte';
  import Section from './Section.svelte';

  // Always the real page, even while a master is being edited.
  const page = $derived(ed.book?.pages.find((p) => p.id === ed.pageId) ?? null);
  const masters = $derived(ed.book?.masters ?? []);
  const masterChoice = $derived(page?.no_master ? '__none' : (page?.master ?? ''));

  const set = (label: string, fn: (p: NonNullable<typeof page>) => void) => ed.commitPage(label, fn);
  const loadObj = $derived(page?.objects.find((o) => o.bindings?.some((b) => b.on === 'load' && b.actions.some((a) => a.do === 'script'))));
  const pageLoadScript = $derived(loadObj?.bindings?.find((b) => b.on === 'load')?.actions?.find((a) => a.do === 'script')?.code ?? '');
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

  <Section title="Advanced & Scripting" open={false}>
    <div class="field">
      <span>Page On-Load JavaScript</span>
      <textarea rows="5" spellcheck="false" value={pageLoadScript} placeholder={'// JavaScript executed when this page opens\nconsole.log("Page loaded");'} onchange={(e) => {
        const code = e.currentTarget.value.trim();
        set('Page load script', (p) => {
          let target = p.objects.find((o) => o.bindings?.some((b) => b.on === 'load' && b.actions.some((a) => a.do === 'script')));
          if (!code) {
            if (target && target.bindings) {
              const b = target.bindings.find((x) => x.on === 'load');
              if (b) {
                b.actions = b.actions.filter((a) => a.do !== 'script');
                if (!b.actions.length) target.bindings = target.bindings.filter((x) => x.on !== 'load');
              }
              if (!target.bindings.length) delete target.bindings;
            }
          } else {
            if (!target) {
              target = p.objects[0];
            }
            if (target) {
              target.bindings ??= [];
              let b = target.bindings.find((x) => x.on === 'load');
              if (!b) {
                b = { on: 'load', actions: [] };
                target.bindings.push(b);
              }
              const act = b.actions.find((a) => a.do === 'script');
              if (act && act.do === 'script') {
                act.code = code;
              } else {
                b.actions.push({ do: 'script', code });
              }
            }
          }
        });
      }}></textarea>
      <p class="muted" style="font-size:12px">Runs automatically when readers turn to this page.</p>
    </div>
    <div class="row" style="margin-top:8px">
      <button class="btn small" onclick={() => ed.insert('html')}>+ Insert HTML widget on page</button>
    </div>
  </Section>
{/if}
