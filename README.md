# <img src="app/src-tauri/icons/128x128.png" width="64" alt="" align="center"> Colophon

An open-source, cross-platform authoring suite for interactive fixed-layout books (EPUB 3): a
cleaner, friendlier successor to iBooks Author and PubCoder, written in Rust with a web-tech editor UI.

**Status: early but working.** You can open a book, edit it visually, preview it, and export a valid
EPUB 3. You can import an existing PubCoder project or an exported iBooks Author book (`.ibooks`). See
[docs/DESIGN.md](docs/DESIGN.md) for the architecture, what is verified and what is not.

## What you can do today

* **Edit visually (WYSIWYG)**:
  - Pages panel with live thumbnails and drag-to-reorder.
  - Stage with marquee selection, live transform handles, rotation, snap guides, nudge keys, z-order arranging, and alignment tools.
  - Native multi-column layout with in-place live editing (text flows dynamically across columns as you type without collapsing).
  - Advanced typography: full justification, first-line indent, auto-hyphenation, column divider rules, strikethrough, and blockquotes.
  - Text flow & threading: link text boxes across columns or pages with automatic and manual overflow handling.
  - Masters (headers, footers, page numbers) and instant undo/redo.
* **Edit in place without converting**:
  - Open and edit `.pubcoder`, `.epub`, `.iba`, and `.ibooks` files directly in place. Changes save right back to the original file format.
* **Interactive widgets with no scripting required**:
  - Image galleries (thumbnails, captions, arrows).
  - Multiple choice quizzes and interactive drag-and-drop quizzes with shuffled option bank and drop target snapping.
  - Pan/zoom images, audio and video players, interactive buttons, show/hide/toggle with animations.
  - Go-to-page links, external web links, object tag grouping (decks), and raw HTML embeds.
* **Advanced scripting & custom code**:
  - Direct raw HTML editing and custom JavaScript on Tap or Page Load in the inspector's Advanced pane.
* **Preview & check**:
  - Preview real exported pages with the full vanilla JS runtime directly inside the editor.
  - Book validator checks broken action targets, missing assets, quiz mistakes, accessibility, and unlinked flows.
* **Multiple export formats**:
  - EPUB 3 fixed-layout (`.epub`).
  - Apple Books (`.ibooks`), and iBooks Author (`.iba`) from the editor's Export menu.
  - PubCoder package (`.pubcoder`).
  - Standalone Web player with offline HTML/CSS/JS (`--web`).
  - Native PDF document (`.pdf`).
  - Unpacked EPUB directory (`--unpacked`).
* **Broad importer suite**:
  - PubCoder (`.pubcoder`), EPUB (`.epub`), iBooks Author (`.ibooks`), InDesign (`.idml`), DesignCraft (`.designcraft`), Keynote (`.key`), Pages (`.pages`), PowerPoint (`.pptx`), and PDF (`.pdf`).
  - Available from the GUI (**Import a book** on the start screen or **Import…** in the toolbar) and via the CLI.

## Run it

Prerequisites: Rust (stable), and Node 22.6 or newer (the UI unit tests run TypeScript files directly with `node --test`; CI uses Node 24). The desktop app also needs the [Tauri v2 system prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform.

```bash
# the engine and tests
cargo test                                   # engine crates (the default workspace members)
cargo build --release -p colophon-cli        # ./target/release/colophon

# the editor UI
cd ui && npm ci
npm test                                     # UI unit tests
npm run build                                # ui/dist
cd ..

# browser editor
./target/release/colophon demo out/showcase.colophon       # a book that uses every object type
./target/release/colophon serve out/showcase.colophon      # http://127.0.0.1:8792 (auto-detects ui/dist)

# edit files in-place directly:
./target/release/colophon serve book.pubcoder
./target/release/colophon serve book.epub
./target/release/colophon serve book.iba

# for UI development: `colophon serve <book> --dev` plus `npm run dev` in ui/ (http://localhost:5173)

# desktop app (native Tauri v2 shell; embeds ui/dist, so build the UI first)
cargo build --release -p colophon-app
./target/release/colophon-app                # colophon-app.exe on Windows
```

Opening books from the file explorer: the desktop installers register `.pubcoder` and `.iba`
files (double-click to open), and the macOS and Linux packages also list Colophon under "Open with" for
`.ibooks` and `.epub`. On Windows, use **Open with → Choose another app** for `.epub`/`.ibooks` (Colophon does
not take over your default EPUB reader), or drag a file onto `colophon-app.exe`. Opening a file while Colophon
is already running loads it in that window (you are asked first if the open book has unsaved changes), and
documents that need importing (`.idml`, `.key`, `.pages`, `.pptx`, `.pdf`) are imported on open.

Command line:

```bash
colophon new my-book.colophon --title "My Book"
colophon check my-book.colophon              # validation report

# Export formats:
colophon build my-book.colophon -o my-book.epub                        # EPUB 3
colophon build my-book.colophon --format ibooks -o my-book.ibooks      # Apple Books
colophon build my-book.colophon --format pubcoder -o my-book.pubcoder  # PubCoder archive
colophon build my-book.colophon --web out/web-player                   # Standalone Web player (index.html)
colophon build my-book.colophon --pdf out/my-book.pdf                  # Direct PDF document
colophon build my-book.colophon --unpacked out/unpacked                # Browse the raw EPUB package

# Importers:
colophon import pubcoder book.pubcoder my-book.colophon
colophon import epub book.epub my-book.colophon
colophon import ibooks book.ibooks my-book.colophon
colophon import idml book.idml my-book.colophon                        # InDesign IDML
colophon import designcraft doc.designcraft my-book.colophon
colophon import keynote deck.key my-book.colophon
colophon import pages doc.pages my-book.colophon
colophon import pptx deck.pptx my-book.colophon
colophon import pdf book.pdf my-book.colophon
```

A project is a folder: `book.json`, `pages/<id>.json`, `masters/<id>.json`, `assets/`.

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
