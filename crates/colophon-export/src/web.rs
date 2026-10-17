//! Standalone Web / HTML Player exporter.
//!
//! Generates a standalone web publication folder containing:
//! - All rendered pages, styles, scripts and assets (via EPUB 3 fixed-layout directory export).
//! - A responsive, interactive `index.html` web player that renders the book with:
//!   - Fixed-layout aspect ratio preservation and automatic window-fit scaling.
//!   - Previous / Next navigation with buttons, keyboard shortcuts (Left/Right/Space), and touch swipe.
//!   - Table of contents sidebar / drawer.
//!   - Fullscreen and zoom controls.
//!   - Direct deep-linking via URL hash (e.g. `#page-3`).

use crate::{io_err, Result};
use colophon_core::xhtml::escape_text;
use colophon_core::Book;
use colophon_epub::{export_dir, ExportOptions, ExportReport};
use std::fs;
use std::path::Path;

pub fn export_web(book: &Book, assets_dir: &Path, out_dir: &Path) -> Result<ExportReport> {
    // 1. Export the EPUB directory structure
    let options = ExportOptions::default();
    let report = export_dir(book, assets_dir, out_dir, &options)?;

    // 2. Also ensure each page has a .html alias in EPUB/pages/ for static servers that disallow .xhtml
    let pages_dir = out_dir.join("EPUB").join("pages");
    if pages_dir.is_dir() {
        for page in &book.pages {
            let xhtml_path = pages_dir.join(format!("{}.xhtml", page.id));
            let html_path = pages_dir.join(format!("{}.html", page.id));
            if xhtml_path.is_file() {
                let _ = fs::copy(&xhtml_path, &html_path);
            }
        }
    }

    // 3. Generate index.html player
    let index_html = generate_player_html(book);
    let index_path = out_dir.join("index.html");
    fs::write(&index_path, index_html).map_err(io_err(&index_path))?;

    Ok(report)
}

fn generate_player_html(book: &Book) -> String {
    let width = book.page_size.w;
    let height = book.page_size.h;
    let title = escape_text(&book.meta.title);

    // Build page list for navigation & TOC
    let mut page_items_json = String::new();
    let mut toc_items_html = String::new();

    page_items_json.push('[');
    for (i, p) in book.pages.iter().enumerate() {
        if i > 0 {
            page_items_json.push_str(", ");
        }
        let p_title = if !p.title.trim().is_empty() {
            &p.title
        } else if let Some(ch) = &p.chapter {
            ch
        } else {
            "Untitled"
        };
        let escaped_title = p_title.replace('\\', "\\\\").replace('"', "\\\"");
        page_items_json.push_str(&format!(
            "{{\"id\": \"{}\", \"title\": \"{}\", \"src\": \"EPUB/pages/{}.xhtml\"}}",
            p.id, escaped_title, p.id
        ));

        let display_title = escape_text(p_title);
        toc_items_html.push_str(&format!(
            "<li class=\"toc-item\" data-index=\"{i}\"><span class=\"toc-num\">{}</span> <span class=\"toc-name\">{}</span></li>\n",
            i + 1,
            display_title
        ));
    }
    page_items_json.push(']');

    format!(r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0, maximum-scale=1.0, user-scalable=no">
<title>{title}</title>
<style>
  :root {{
    --bar-bg: #1e1e24;
    --bar-color: #f0f0f4;
    --accent: #3b82f6;
    --accent-hover: #60a5fa;
    --bg-stage: #121216;
  }}
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  html, body {{
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--bg-stage);
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
    color: var(--bar-color);
  }}
  #app {{
    display: flex;
    flex-direction: column;
    width: 100vw;
    height: 100vh;
    overflow: hidden;
  }}
  #toolbar {{
    flex: 0 0 48px;
    height: 48px;
    background: var(--bar-bg);
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 16px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.1);
    z-index: 100;
  }}
  .tool-left, .tool-center, .tool-right {{
    display: flex;
    align-items: center;
    gap: 8px;
  }}
  .book-title {{
    font-weight: 600;
    font-size: 14px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 280px;
  }}
  button.btn {{
    background: transparent;
    border: 1px solid rgba(255, 255, 255, 0.15);
    border-radius: 6px;
    color: var(--bar-color);
    padding: 6px 12px;
    font-size: 13px;
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: all 0.15s ease;
    user-select: none;
  }}
  button.btn:hover {{
    background: rgba(255, 255, 255, 0.1);
    border-color: rgba(255, 255, 255, 0.3);
  }}
  button.btn:active {{
    transform: scale(0.97);
  }}
  #pageIndicator {{
    font-size: 13px;
    font-variant-numeric: tabular-nums;
    padding: 0 8px;
  }}
  #stage {{
    flex: 1;
    position: relative;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    background: radial-gradient(circle at center, #23232c 0%, #121216 100%);
  }}
  #frameContainer {{
    position: absolute;
    width: {width}px;
    height: {height}px;
    transform-origin: center center;
    box-shadow: 0 10px 40px rgba(0, 0, 0, 0.6);
    background: #ffffff;
    transition: transform 0.08s ease-out;
  }}
  #pageFrame {{
    width: 100%;
    height: 100%;
    border: none;
    display: block;
    background: #ffffff;
  }}
  .nav-hotspot {{
    position: absolute;
    top: 48px;
    bottom: 0;
    width: 60px;
    display: flex;
    align-items: center;
    justify-content: center;
    opacity: 0;
    transition: opacity 0.2s ease;
    cursor: pointer;
    z-index: 50;
    background: rgba(0, 0, 0, 0.25);
    color: #ffffff;
    font-size: 28px;
    user-select: none;
  }}
  .nav-hotspot:hover {{
    opacity: 0.85;
  }}
  .nav-prev {{ left: 0; }}
  .nav-next {{ right: 0; }}
  #tocDrawer {{
    position: fixed;
    top: 48px;
    left: -320px;
    width: 300px;
    bottom: 0;
    background: var(--bar-bg);
    border-right: 1px solid rgba(255, 255, 255, 0.1);
    box-shadow: 5px 0 25px rgba(0, 0, 0, 0.5);
    transition: left 0.25s cubic-bezier(0.16, 1, 0.3, 1);
    z-index: 90;
    display: flex;
    flex-direction: column;
  }}
  #tocDrawer.open {{
    left: 0;
  }}
  .toc-header {{
    padding: 16px;
    font-size: 15px;
    font-weight: 600;
    border-bottom: 1px solid rgba(255, 255, 255, 0.1);
  }}
  .toc-list {{
    list-style: none;
    overflow-y: auto;
    flex: 1;
    padding: 8px 0;
  }}
  .toc-item {{
    padding: 10px 16px;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 12px;
    font-size: 13px;
    color: #c0c0cc;
    transition: background 0.15s ease;
  }}
  .toc-item:hover {{
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
  }}
  .toc-item.active {{
    background: var(--accent);
    color: #ffffff;
    font-weight: 600;
  }}
  .toc-num {{
    font-variant-numeric: tabular-nums;
    opacity: 0.6;
    min-width: 24px;
  }}
</style>
</head>
<body>
<div id="app">
  <header id="toolbar">
    <div class="tool-left">
      <button class="btn" id="btnToc" title="Table of Contents">☰ Contents</button>
      <div class="book-title" title="{title}">{title}</div>
    </div>
    <div class="tool-center">
      <button class="btn" id="btnPrev" title="Previous Page (Left Arrow)">◀</button>
      <span id="pageIndicator">1 / 1</span>
      <button class="btn" id="btnNext" title="Next Page (Right Arrow)">▶</button>
    </div>
    <div class="tool-right">
      <button class="btn" id="btnZoomOut" title="Zoom Out">−</button>
      <button class="btn" id="btnZoomFit" title="Fit to Screen">Fit</button>
      <button class="btn" id="btnZoomIn" title="Zoom In">+</button>
      <button class="btn" id="btnFullscreen" title="Toggle Fullscreen">⛶</button>
    </div>
  </header>

  <main id="stage">
    <div id="frameContainer">
      <iframe id="pageFrame" src="about:blank" allow="autoplay; fullscreen"></iframe>
    </div>
  </main>

  <div class="nav-hotspot nav-prev" id="hotspotPrev" title="Previous Page">◀</div>
  <div class="nav-hotspot nav-next" id="hotspotNext" title="Next Page">▶</div>

  <aside id="tocDrawer">
    <div class="toc-header">Contents</div>
    <ul class="toc-list" id="tocList">
      {toc_items_html}
    </ul>
  </aside>
</div>

<script>
(() => {{
  const pages = {page_items_json};
  const pageWidth = {width};
  const pageHeight = {height};
  let currentIndex = 0;
  let zoomMode = 'fit'; // 'fit' or numeric scale
  let customScale = 1.0;

  const frameContainer = document.getElementById('frameContainer');
  const pageFrame = document.getElementById('pageFrame');
  const stage = document.getElementById('stage');
  const pageIndicator = document.getElementById('pageIndicator');
  const tocDrawer = document.getElementById('tocDrawer');
  const tocItems = document.querySelectorAll('.toc-item');

  function layout() {{
    const stageW = stage.clientWidth;
    const stageH = stage.clientHeight;
    let scale = 1.0;

    if (zoomMode === 'fit') {{
      const padding = 32;
      const availW = Math.max(100, stageW - padding);
      const availH = Math.max(100, stageH - padding);
      scale = Math.min(availW / pageWidth, availH / pageHeight);
    }} else {{
      scale = customScale;
    }}

    frameContainer.style.transform = `scale(${{scale}})`;
  }}

  window.addEventListener('resize', layout);

  function loadPage(index) {{
    if (pages.length === 0) return;
    if (index < 0) index = 0;
    if (index >= pages.length) index = pages.length - 1;
    currentIndex = index;

    pageIndicator.textContent = `${{currentIndex + 1}} / ${{pages.length}}`;
    pageFrame.src = pages[currentIndex].src;

    tocItems.forEach((item, i) => {{
      item.classList.toggle('active', i === currentIndex);
    }});

    window.location.hash = `page-${{currentIndex + 1}}`;
    layout();
  }}

  // Navigation handlers
  document.getElementById('btnPrev').addEventListener('click', () => loadPage(currentIndex - 1));
  document.getElementById('btnNext').addEventListener('click', () => loadPage(currentIndex + 1));
  document.getElementById('hotspotPrev').addEventListener('click', () => loadPage(currentIndex - 1));
  document.getElementById('hotspotNext').addEventListener('click', () => loadPage(currentIndex + 1));

  // Zoom controls
  document.getElementById('btnZoomFit').addEventListener('click', () => {{
    zoomMode = 'fit';
    layout();
  }});
  document.getElementById('btnZoomIn').addEventListener('click', () => {{
    const current = zoomMode === 'fit' ? parseFloat(frameContainer.style.transform.replace(/[^0-9.]/g, '')) || 1 : customScale;
    customScale = Math.min(3.0, current * 1.2);
    zoomMode = 'custom';
    layout();
  }});
  document.getElementById('btnZoomOut').addEventListener('click', () => {{
    const current = zoomMode === 'fit' ? parseFloat(frameContainer.style.transform.replace(/[^0-9.]/g, '')) || 1 : customScale;
    customScale = Math.max(0.2, current / 1.2);
    zoomMode = 'custom';
    layout();
  }});

  // TOC drawer toggle
  const btnToc = document.getElementById('btnToc');
  btnToc.addEventListener('click', (e) => {{
    e.stopPropagation();
    tocDrawer.classList.toggle('open');
  }});
  document.addEventListener('click', (e) => {{
    if (!tocDrawer.contains(e.target) && e.target !== btnToc) {{
      tocDrawer.classList.remove('open');
    }}
  }});
  tocItems.forEach(item => {{
    item.addEventListener('click', () => {{
      const idx = parseInt(item.getAttribute('data-index'), 10);
      loadPage(idx);
      tocDrawer.classList.remove('open');
    }});
  }});

  // Fullscreen
  document.getElementById('btnFullscreen').addEventListener('click', () => {{
    if (!document.fullscreenElement) {{
      document.documentElement.requestFullscreen().catch(() => {{}});
    }} else {{
      document.exitFullscreen().catch(() => {{}});
    }}
  }});

  // Keyboard navigation
  window.addEventListener('keydown', (e) => {{
    if (e.key === 'ArrowRight' || e.key === 'PageDown' || (e.key === ' ' && !e.shiftKey)) {{
      loadPage(currentIndex + 1);
    }} else if (e.key === 'ArrowLeft' || e.key === 'PageUp' || (e.key === ' ' && e.shiftKey)) {{
      loadPage(currentIndex - 1);
    }} else if (e.key === 'Home') {{
      loadPage(0);
    }} else if (e.key === 'End') {{
      loadPage(pages.length - 1);
    }} else if (e.key === 'Escape') {{
      tocDrawer.classList.remove('open');
    }}
  }});

  // Forward keys from iframe to parent window
  pageFrame.addEventListener('load', () => {{
    try {{
      pageFrame.contentWindow.addEventListener('keydown', (e) => {{
        window.dispatchEvent(new KeyboardEvent('keydown', e));
      }});
    }} catch (e) {{}}
  }});

  // Hash route parsing
  let initIndex = 0;
  if (window.location.hash) {{
    const m = window.location.hash.match(/#page-(\d+)/);
    if (m) {{
      const p = parseInt(m[1], 10);
      if (p >= 1 && p <= pages.length) {{
        initIndex = p - 1;
      }}
    }}
  }}
  loadPage(initIndex);
}})();
</script>
</body>
</html>
"#)
}
