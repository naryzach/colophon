<script lang="ts">
  import type { Snippet } from 'svelte';
  let { title, children, actions, open = true }: { title: string; children: Snippet; actions?: Snippet; open?: boolean } = $props();
  // svelte-ignore state_referenced_locally
  let isOpen = $state(open);
</script>

<div class="section">
  <h4>
    <button class="toggle" onclick={() => (isOpen = !isOpen)} aria-expanded={isOpen}>
      <span class="chev" class:open={isOpen}>›</span>{title}
    </button>
    {#if actions}<span class="acts">{@render actions()}</span>{/if}
  </h4>
  {#if isOpen}{@render children()}{/if}
</div>

<style>
  .toggle { display: inline-flex; align-items: center; gap: 4px; padding: 0; border: 0; background: transparent; color: inherit; font: inherit; letter-spacing: inherit; text-transform: inherit; cursor: pointer; }
  .chev { display: inline-block; width: 10px; transition: transform 0.12s; }
  .chev.open { transform: rotate(90deg); }
  .acts { display: inline-flex; gap: 2px; }
</style>
