<script lang="ts">
  // Small stroke icon set (24x24 grid). Paths are hand-drawn to stay dependency-free.
  const paths: Record<string, string> = {
    text: 'M5 6V4h14v2M12 4v16M9 20h6',
    rect: 'M4 6h16v12H4z',
    ellipse: 'M12 5c4.4 0 8 3.1 8 7s-3.6 7-8 7-8-3.1-8-7 3.6-7 8-7z',
    image: 'M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4M15.5 9.5h.01',
    button: 'M3 8h18v8H3zM8 12h8',
    gallery: 'M4 5h7v6H4zM13 5h7v6h-7zM4 13h7v6H4zM13 13h7v6h-7z',
    quiz: 'M5 5h14v14H5zM8.5 12l2.5 2.5 4.5-5',
    media: 'M4 5h16v14H4zM10 9.5v5l4.5-2.5z',
    panzoom: 'M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM15.5 15.5L20 20M8 10.5h5M10.5 8v5',
    html: 'M8 7l-5 5 5 5M16 7l5 5-5 5M13.5 5l-3 14',
    undo: 'M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3',
    redo: 'M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3',
    save: 'M5 4h11l3 3v13H5zM8 4v5h7V4M8 20v-6h8v6',
    export: 'M12 15V3M7.5 7.5L12 3l4.5 4.5M5 12v8h14v-8',
    import: 'M12 3v12M7.5 10.5L12 15l4.5-4.5M5 12v8h14v-8',
    plus: 'M12 5v14M5 12h14',
    minus: 'M5 12h14',
    trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6',
    copy: 'M9 9h11v11H9zM5 15V4h11',
    eye: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z',
    eyeoff: 'M3 3l18 18M10.6 5.1A9.7 9.7 0 0 1 12 5c6 0 10 7 10 7a17 17 0 0 1-3.2 4M6.5 6.7C3.8 8.5 2 12 2 12s4 7 10 7c1.7 0 3.2-.5 4.5-1.2M9.9 9.9a3 3 0 0 0 4.2 4.2',
    lock: 'M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3',
    play: 'M7 4.5v15l12-7.5z',
    fit: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
    check: 'M5 12.5l4.5 4.5L19 7.5',
    close: 'M6 6l12 12M18 6L6 18',
    chevron: 'M9 6l6 6-6 6',
    up: 'M6 15l6-6 6 6',
    down: 'M6 9l6 6 6-6',
    bold: 'M7 4h6a3.5 3.5 0 0 1 0 7H7zM7 11h7a3.5 3.5 0 0 1 0 7H7z',
    italic: 'M10 4h8M6 20h8M14 4l-4 16',
    underline: 'M7 4v7a5 5 0 0 0 10 0V4M5 20h14',
    alignleft: 'M4 6h16M4 10h10M4 14h16M4 18h10',
    aligncenter: 'M4 6h16M7 10h10M4 14h16M7 18h10',
    alignright: 'M4 6h16M10 10h10M4 14h16M10 18h10',
    ul: 'M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01',
    ol: 'M10 6h10M10 12h10M10 18h10M4 5l1.5-1v4M4 13h2.5L4 16h3',
    warn: 'M12 4l9.5 16h-19zM12 10v4.5M12 17.5h.01',
    book: 'M5 4h11a3 3 0 0 1 3 3v13H8a3 3 0 0 1-3-3zM5 17a3 3 0 0 1 3-3h11',
    folder: 'M3 6h6l2 2h10v11H3z',
    front: 'M8 8h12v12H8zM4 4h9v2M4 4v9h2',
    back: 'M4 4h12v12H4zM20 20h-9v-2M20 20v-9h-2',
    drag: 'M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01',
    cursor: 'M5 4l14 6-6 2-2 6z',
  };
  let { name, size = 18 }: { name: string; size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <path d={paths[name] ?? ''} />
</svg>
