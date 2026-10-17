# Colophon

An open-source, cross-platform authoring suite for interactive fixed-layout books (EPUB 3): a
cleaner, friendlier successor to iBooks Author and PubCoder, written in Rust with a web-tech editor UI.

**Status: early but working.** You can open a book, edit it visually, preview it, and export a valid
EPUB 3. You can import an existing PubCoder project or an iBooks Author book. See
[docs/DESIGN.md](docs/DESIGN.md) for the architecture, what is verified and what is not.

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
* **Import** a PubCoder project (`colophon import pubcoder book.pubcoder my-book.colophon`) or an iBooks
  Author book (`colophon import ibooks book.ibooks my-book.colophon`: pages, text flowing around
  pictures, galleries, review quizzes, pop-overs, interactive images, video, glossary). Each import prints
  a report of what was converted and what was not, then validates the new project.

## Run it

Prerequisites: Rust (stable), Node 20+.

```bash
# the engine and tests
cargo test                                   # 85 tests
cargo build -p colophon-cli

# the editor UI (needs the backend running)
cd ui && npm install
npm test                                     # geometry unit tests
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
colophon import ibooks book.ibooks my-book.colophon      # the exported .ibooks, not the .iba bundle
```

A project is a folder: `book.json`, `pages/<id>.json`, `masters/<id>.json`, `assets/`.

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
