# Colophon

An open-source, cross-platform authoring suite for interactive fixed-layout books (EPUB 3): a
cleaner, friendlier successor to iBooks Author and PubCoder, written in Rust with a web-tech editor UI.

**Status: early but working.** You can open a book, edit it visually, preview it, and export a valid
EPUB 3. You can import an existing PubCoder project. See [docs/DESIGN.md](docs/DESIGN.md) for the
architecture, what is verified and what is not.

## What you can do today

* **Edit visually**: pages panel with live thumbnails and drag-to-reorder; a canvas with
  select / marquee / move / resize / rotate, snapping guides, nudge keys, copy-paste, z-order and
  alignment; in-place rich-text editing; masters (headers, footers, page numbers); undo/redo.
* **Interactive widgets with no scripting**: image galleries, quizzes (per-answer feedback and a
  per-question explanation), pan/zoom images, video/audio, buttons, show/hide/toggle with effects,
  go-to-page and web links, groups of objects addressable by tag (decks), raw HTML where needed.
* **Preview** the real exported pages with the real runtime, inside the editor.
* **Check** the book (broken action targets, missing files, quiz mistakes, missing alt text) and
  **export** EPUB 3 fixed-layout (Apple Books, Thorium and other readers).
* **Import** a PubCoder project, from the editor (**Import a book** on the start screen, or **Import…** in
  the toolbar of an open book) or from the command line:
  `colophon import pubcoder book.pubcoder my-book.colophon`. The editor saves the new book under
  `Documents/Colophon` (or a folder you choose; never next to the original, which may live in a synced
  folder), opens it, runs the book check and shows an import report: counts, what could not be
  converted, and warnings. Your original file is never changed.

## Run it

Prerequisites: Rust (stable), Node 20+.

```bash
# the engine and tests
cargo test                                   # 79 tests
cargo build -p colophon-cli

# the editor UI (needs the backend running)
cd ui && npm install
npm test                                     # UI unit tests (geometry, formatting)
npm run build                                # ui/dist
cd ..

# browser editor
./target/debug/colophon demo out/showcase.colophon       # a book that uses every object type
./target/debug/colophon serve out/showcase.colophon --ui ui/dist      # http://127.0.0.1:8792
# for UI development: `colophon serve <book> --dev` plus `npm run dev` in ui/ (http://localhost:5173)

# desktop app (Tauri v2 shell around the same server)
cargo run -p colophon-app                    # run `npm run build` in ui/ first
```

Command line:

```bash
colophon new my-book.colophon --title "My Book"
colophon check my-book.colophon              # validation report
colophon build my-book.colophon -o my-book.epub
colophon build my-book.colophon --unpacked out/unpacked   # browse the pages directly
colophon import pubcoder book.pubcoder my-book.colophon
```

A project is a folder: `book.json`, `pages/<id>.json`, `masters/<id>.json`, `assets/`.

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
