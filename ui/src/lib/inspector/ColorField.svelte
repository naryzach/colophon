<script lang="ts">
  // A colour with optional transparency. Values are "#rrggbb" or "#rrggbbaa" (or undefined for "none").
  let { label, value, onchange, alpha = true, clearable = true }: { label?: string; value: string | undefined; onchange: (v: string | undefined) => void; alpha?: boolean; clearable?: boolean } = $props();

  const hex = $derived(value ? value.slice(0, 7) : '#000000');
  const a = $derived(value && value.length === 9 ? parseInt(value.slice(7, 9), 16) / 255 : 1);
  const toHex = (n: number) => Math.round(Math.max(0, Math.min(1, n)) * 255).toString(16).padStart(2, '0');
  const join = (h: string, op: number) => (op >= 0.999 ? h : h + toHex(op));
</script>

<div class="cf">
  {#if label}<span class="lbl">{label}</span>{/if}
  <div class="ctl">
    <input type="color" value={hex} onchange={(e) => onchange(join(e.currentTarget.value, a))} class:none={!value} title={value ?? 'None'} />
    {#if value && alpha}
      <input class="a" type="range" min="0" max="1" step="0.01" value={a} onchange={(e) => onchange(join(hex, +e.currentTarget.value))} title="Opacity {Math.round(a * 100)}%" />
    {:else if !value}
      <span class="muted none-label">None</span>
    {/if}
    {#if value && clearable}<button class="icon-btn tiny" onclick={() => onchange(undefined)} title="Remove">×</button>{/if}
  </div>
</div>

<style>
  .cf { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .lbl { font-size: 10px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.04em; }
  .ctl { display: flex; align-items: center; gap: 6px; height: 28px; }
  .none { opacity: 0.4; }
  .a { flex: 1; min-width: 0; }
  .none-label { font-size: 12px; }
</style>
