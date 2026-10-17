<script lang="ts">
  let { label, value, onchange, step = 1, min, max, title }: { label: string; value: number | undefined; onchange: (v: number) => void; step?: number; min?: number; max?: number; title?: string } = $props();

  const show = (v: number | undefined) => (v === undefined || Number.isNaN(v) ? '' : String(Math.round(v * 100) / 100));

  function commit(e: Event & { currentTarget: HTMLInputElement }) {
    let v = parseFloat(e.currentTarget.value);
    if (!Number.isFinite(v)) {
      e.currentTarget.value = show(value);
      return;
    }
    if (min !== undefined) v = Math.max(min, v);
    if (max !== undefined) v = Math.min(max, v);
    onchange(v);
  }
</script>

<label class="field" {title}>
  <span>{label}</span>
  <input type="number" {step} {min} {max} value={show(value)} onchange={commit} />
</label>
