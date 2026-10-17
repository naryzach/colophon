<script lang="ts">
  import { onMount } from 'svelte';
  import { ed } from './store.svelte';

  let { id, width = 176 }: { id: string; width?: number } = $props();

  let el: HTMLDivElement;
  const pw = $derived(ed.book?.page_size.w ?? 1024);
  const ph = $derived(ed.book?.page_size.h ?? 768);
  const k = $derived(width / pw);
  const r = $derived(ed.rendered[id]);

  // Render lazily: only pages that scroll into view cost a render and their images a download.
  onMount(() => {
    const io = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) void ed.ensureRendered(id);
    }, { rootMargin: '200px' });
    io.observe(el);
    return () => io.disconnect();
  });

  $effect(() => {
    // A cache flush (epoch change) must re-request pages that are still on screen.
    void ed.epoch;
    const b = el?.getBoundingClientRect();
    if (b && b.bottom > -200 && b.top < window.innerHeight + 200) void ed.ensureRendered(id);
  });
</script>

<div class="thumb" bind:this={el} style="width:{width}px;height:{ph * k}px">
  {#if r}
    <div class="cl-stage" style="width:{pw}px;height:{ph}px;transform:scale({k});transform-origin:0 0">
      <div class="cl-page" style={r.style}>{@html r.html}</div>
    </div>
  {/if}
</div>

<style>
  .thumb { position: relative; overflow: hidden; background: #fff; pointer-events: none; }
  .cl-stage { position: absolute; left: 0; top: 0; }
  .cl-page { position: relative; }
</style>
