<script lang="ts">
  import Icon from '../Icon.svelte';
  import { ed } from '../store.svelte';
  import type { Action, Binding, EffectKind, Obj, Target } from '../types';

  let { obj }: { obj: Obj } = $props();

  const kinds: [Action['do'], string][] = [
    ['show', 'Show'],
    ['hide', 'Hide'],
    ['toggle', 'Show / hide'],
    ['go_to_page', 'Go to page'],
    ['next_page', 'Next page'],
    ['prev_page', 'Previous page'],
    ['open_url', 'Open web link'],
    ['script', 'Run script'],
  ];
  const effects: [EffectKind, string][] = [
    ['none', 'No effect'],
    ['fade', 'Fade'],
    ['zoom', 'Zoom'],
    ['slide_up', 'Slide up'],
    ['slide_down', 'Slide down'],
    ['slide_left', 'Slide left'],
    ['slide_right', 'Slide right'],
  ];

  const bindings = $derived(obj.bindings ?? []);
  const others = $derived((ed.page?.objects ?? []).filter((o) => o.id !== obj.id));
  const tags = $derived([...new Set((ed.page?.objects ?? []).flatMap((o) => o.tags ?? []))]);

  function change(label: string, fn: (b: Binding[]) => void) {
    return ed.updateObjects(label, [obj.id], (o) => {
      const b = o.bindings ?? [];
      fn(b);
      o.bindings = b.length ? b : undefined;
    });
  }

  const blank = (kind: Action['do']): Action => {
    switch (kind) {
      case 'show':
      case 'hide':
      case 'toggle':
        return { do: kind, targets: [], effect: { kind: 'fade', duration_ms: 300 } };
      case 'go_to_page':
        return { do: 'go_to_page', page: ed.status.pages[0]?.id ?? '' };
      case 'open_url':
        return { do: 'open_url', url: 'https://' };
      case 'script':
        return { do: 'script', code: '' };
      default:
        return { do: kind } as Action;
    }
  };

  const targetLabel = (t: Target): string => {
    if (t === 'this') return 'This object';
    if ('object' in t) {
      const o = ed.page?.objects.find((x) => x.id === t.object);
      return o ? o.name || o.kind.type : '(missing object)';
    }
    return '#' + t.tag;
  };

  const sameTarget = (a: Target, b: Target) => JSON.stringify(a) === JSON.stringify(b);
  const pageName = (id: string) => {
    const i = ed.status.pages.findIndex((p) => p.id === id);
    return i < 0 ? '(missing page)' : `${i + 1}. ${ed.status.pages[i].title || 'Untitled'}`;
  };
</script>

{#if !bindings.length}
  <p class="hint">Nothing happens when this is tapped. Add a behavior to show or hide objects, jump to a page, and more.</p>
{/if}

{#each bindings as b, bi}
  <div class="binding">
    <div class="when">
      <span>When</span>
      <select value={b.on} onchange={(e) => change('Edit behavior', (all) => (all[bi].on = e.currentTarget.value as 'tap'))}>
        <option value="tap">tapped</option>
        <option value="load">the page opens</option>
      </select>
      <div class="spacer"></div>
      <button class="icon-btn tiny" onclick={() => change('Remove behavior', (all) => all.splice(bi, 1))} title="Remove this behavior"><Icon name="trash" size={14} /></button>
    </div>

    {#each b.actions as a, ai}
      <div class="action">
        <div class="line">
          <select value={a.do} onchange={(e) => change('Edit action', (all) => (all[bi].actions[ai] = blank(e.currentTarget.value as Action['do'])))}>
            {#each kinds as [v, t]}<option value={v}>{t}</option>{/each}
          </select>
          <button class="icon-btn tiny" onclick={() => change('Remove action', (all) => all[bi].actions.splice(ai, 1))} title="Remove action"><Icon name="close" size={13} /></button>
        </div>

        {#if a.do === 'show' || a.do === 'hide' || a.do === 'toggle'}
          <div class="chips">
            {#each a.targets as t, ti}
              <span class="chip">{targetLabel(t)}<button onclick={() => change('Edit targets', (all) => ((all[bi].actions[ai] as typeof a).targets.splice(ti, 1)))} title="Remove">×</button></span>
            {:else}
              <span class="muted none">Choose what to {a.do}…</span>
            {/each}
          </div>
          <select
            value=""
            onchange={(e) => {
              const v = e.currentTarget.value;
              e.currentTarget.value = '';
              if (!v) return;
              const t: Target = v === 'this' ? 'this' : v.startsWith('o:') ? { object: v.slice(2) } : { tag: v.slice(2) };
              change('Edit targets', (all) => {
                const act = all[bi].actions[ai] as typeof a;
                if (!act.targets.some((x) => sameTarget(x, t))) act.targets.push(t);
              });
            }}
          >
            <option value="">+ Add target…</option>
            <option value="this">This object</option>
            {#if others.length}
              <optgroup label="Objects on this page">
                {#each others as o}<option value={'o:' + o.id}>{o.name || o.kind.type}{o.hidden ? ' (hidden)' : ''}</option>{/each}
              </optgroup>
            {/if}
            {#if tags.length}
              <optgroup label="Groups (tags)">
                {#each tags as t}<option value={'t:' + t}>#{t}</option>{/each}
              </optgroup>
            {/if}
          </select>
          <div class="line">
            <select value={a.effect?.kind ?? 'none'} onchange={(e) => change('Edit effect', (all) => { const act = all[bi].actions[ai] as typeof a; act.effect = { ...act.effect, kind: e.currentTarget.value as EffectKind }; })}>
              {#each effects as [v, t]}<option value={v}>{t}</option>{/each}
            </select>
            {#if a.effect?.kind && a.effect.kind !== 'none'}
              <input class="ms" type="number" min="50" step="50" value={a.effect.duration_ms ?? 300} title="Duration in milliseconds" onchange={(e) => change('Edit effect', (all) => { const act = all[bi].actions[ai] as typeof a; act.effect = { ...act.effect, duration_ms: +e.currentTarget.value || 300 }; })} />
              <span class="muted">ms</span>
            {/if}
          </div>
        {:else if a.do === 'go_to_page'}
          <select value={a.page} onchange={(e) => change('Edit action', (all) => ((all[bi].actions[ai] as typeof a).page = e.currentTarget.value))}>
            {#each ed.status.pages as p, i}<option value={p.id}>{i + 1}. {p.title || 'Untitled'}</option>{/each}
            {#if !ed.status.pages.some((p) => p.id === a.page)}<option value={a.page}>{pageName(a.page)}</option>{/if}
          </select>
        {:else if a.do === 'open_url'}
          <input type="text" value={a.url} placeholder="https://…" onchange={(e) => change('Edit action', (all) => ((all[bi].actions[ai] as typeof a).url = e.currentTarget.value))} />
        {:else if a.do === 'script'}
          <textarea rows="4" spellcheck="false" value={a.code} placeholder="JavaScript — `this` is the object" onchange={(e) => change('Edit action', (all) => ((all[bi].actions[ai] as typeof a).code = e.currentTarget.value))}></textarea>
        {/if}
      </div>
    {/each}

    <button class="btn small add" onclick={() => change('Add action', (all) => all[bi].actions.push(blank('show')))}><Icon name="plus" size={13} /> Add action</button>
  </div>
{/each}

<button class="btn small" onclick={() => change('Add behavior', (all) => all.push({ on: 'tap', actions: [blank('show')] }))}><Icon name="plus" size={13} /> Add behavior</button>

<style>
  .hint { margin: 0 0 8px; color: var(--muted); font-size: 12px; }
  .binding { margin-bottom: 10px; padding: 8px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel-2); display: flex; flex-direction: column; gap: 8px; }
  .when { display: flex; align-items: center; gap: 8px; font-weight: 600; }
  .when select { width: auto; }
  .action { display: flex; flex-direction: column; gap: 6px; padding: 8px; border: 1px solid var(--line); border-radius: 6px; background: var(--panel); }
  .line { display: flex; align-items: center; gap: 6px; }
  .line select { flex: 1; }
  .chips { display: flex; flex-wrap: wrap; gap: 4px; min-height: 22px; }
  .none { font-size: 12px; }
  .ms { width: 64px; }
  .add { align-self: flex-start; }
</style>
