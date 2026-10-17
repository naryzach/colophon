# Colophon: design and roadmap

Colophon is an open-source, cross-platform authoring suite for interactive fixed-layout books
(EPUB 3). It is meant to replace both iBooks Author (the visual editor) and PubCoder (the
interactive-widget exporter) with one clean tool. Converting old books is a migration path,
not the product: the product is the editor.

## What went wrong with the old tools (from the Neuroanatomy Lab Manual project)

| Pain | Colophon answer |
|---|---|
| `.pubcoder` is a 21 MB opaque XML + sqlite; edits needed regex surgery | Project = folder of small JSON files (`book.json`, `pages/<id>.json`, `assets/`), diff- and git-friendly |
| Every exported page loads ~35 jQuery-era scripts; 560 MB books | One ~12 KB vanilla runtime, loaded only on pages that need it; plain navigation uses real links and ships no script |
| "Please explain" = button + card + close button + actions, wired by hand | Quiz answers carry `feedback`, questions carry `explanation`; show/hide/toggle actions target objects or tags |
| PPTX decks imported as Smart Objects with iframes/jQuery | A deck is ordinary objects sharing a tag; buttons Hide(tag) + Show(object) |
| `&nbsp;`, bare `&`, `<br>` break pages; needed `check_xhtml.py` | All rich text goes through an HTML-to-XHTML normalizer; malformed output is impossible by construction |
| Text overflow found by a custom QA script | Planned: live overflow detection in the editor canvas |

## Architecture

```
crates/colophon-core     book model, invertible edit ops, project folder I/O, validation,
                         XHTML normalizer, default-object factory, demo book
crates/colophon-epub     renderer (object -> XHTML, shared by export AND editor canvas),
                         vanilla JS/CSS runtime, EPUB 3 fixed-layout packager
crates/colophon-editor   editing session (undo/redo), JSON command layer, native dialogs,
                         local HTTP server (loopback only, Host/Origin checked)
crates/colophon-cli      `colophon new|demo|info|check|build|serve`
crates/colophon-import   importers (PubCoder today)
ui/                      editor UI (Svelte 5 + TypeScript + Vite), talks to colophon-editor over HTTP
app/src-tauri/           desktop shell (Tauri v2): starts the server, serves the bundled UI, opens a window
```

Key decisions:

* **Rust owns the document.** The UI sends invertible `Op`s (`edit`), the backend applies them,
  keeps undo/redo, and returns re-rendered pages. One source of truth, testable without a UI.
* **WYSIWYG by construction.** The editor canvas renders with the same Rust renderer as the
  export; "Preview" runs the real runtime on a real unpacked export.
* **One transport.** The desktop app embeds the same loopback server and loads the UI from it,
  so browser mode and desktop mode are identical. Native dialogs sit behind a `Dialogs` trait:
  `rfd` for `colophon serve`, the Tauri dialog plugin in the desktop app.
* **Scoped canvas CSS.** The canvas loads the book's fonts and wraps widget/book CSS in a
  `.cl-stage { ... }` nesting scope so book CSS cannot leak into the editor chrome.
* Canvas hit-testing is model-based (frames), not DOM-based, so widgets never swallow clicks
  while editing; drags move DOM elements live and commit one `edit` on release.

## Status (2026-10-16)

Built and tested: 69 Rust tests, 9 UI geometry tests, clean `svelte-check`, production UI build.

| Piece | State |
|---|---|
| Core model, edit ops/undo, validation, XHTML normalizer, factory | done, unit-tested |
| EPUB 3 fixed-layout exporter + vanilla runtime | done; package integrity tests; widgets exercised in a real browser |
| Editor backend (session, JSON commands, loopback server, dialogs) | done, tested (incl. CSRF/DNS-rebinding and path-traversal tests) |
| Editor UI | working: pages, canvas (select/move/resize/rotate/snap/marquee), in-place rich text, inspector for every object kind, actions/behavior editor, quiz and gallery editors, masters, issues panel, preview, export, undo/redo, show-hidden toggle. Verified interactively in the browser pane |
| Desktop shell (Tauri v2) | builds; smoke-tested (window opens, embedded server serves UI and API). Not yet: installers, file associations, native menus, close-with-unsaved-changes prompt |
| PubCoder importer | done; imports the full Neuroanatomy Lab Manual (86 pages, 3,021 objects, 270 assets) in ~5 s with 0 validation errors; exports to 397 MB (PubCoder's own export: 439 MB) |

Verified vs not:

* **Verified**: everything above in a Chromium-based browser pane; EPUB packaging structure (XML well-formedness, manifest/spine/nav consistency, `scripted` flags).
* **Not verified**: the exported EPUB in Apple Books, Thorium, Kobo or other reading systems; EPUBCheck (not run, Java not used); macOS/Linux builds; the desktop app's native file dialogs (code path exists, not exercised); visual comparison of every imported page against the PubCoder export (page 1 and page 4 checked by eye).

Known gaps / next steps:

1. **PubCoder widgets without a Colophon equivalent**: fill-in-the-gaps, match-word-with-picture (imported as visible placeholders); image crop/zoom offsets (`imageZoom/imageX/imageY`) are not applied, only contain/cover.
2. **Editor**: group/ungroup UI, distribute, text styles, hotspot/label widget, flashcards, thumbnails of gallery images, drag-and-drop of media/fonts, find/replace, accessibility reading-order editor, live text-overflow warnings (the old QA script's job), responsive layout for windows narrower than ~900 px.
3. **Importers**: `.ibooks` / `.iba` (iBooks Author) and PowerPoint decks (native shapes + hotspot hyperlinks -> tagged objects).
4. **Export**: image pipeline (downscale, recompress, thumbnails), reflowable EPUB, PDF/web export, EPUBCheck integration.
5. **Distribution**: Tauri bundles/installers, signing, auto-update; CI for Windows/macOS/Linux.
6. **macOS/Linux**: native dialogs run through the Tauri dialog plugin in the desktop app, but `colophon serve` uses `rfd` from server threads, which macOS requires on the main thread.

## PubCoder format notes (for the importer)

* `Contents/project.xml`: `<SCProject>` with `overlayPages` (masters) and `pages`; each page has
  `<objects>` in z-order; each object has `<SCProperties><SCProperty name type><val>`; geometry is
  `x/y/w/h` with values like `-33@1` (number before `@`). Colours are `RRGGBBTT`, **TT = transparency**
  (`00` opaque).
* Object types seen: SCText (`htmlText`, `vAlign`, `padding`, `columnCount`), SCRectangle, SCImage
  (`image` = asset id, `autoCropMode`, `imageZoom`), SCImageGallery (+Item), SCQuiz/Question/Answer,
  SCButton, SCSmartObject (`source` HTML), SCMovie, SCPanZoomImage, SCActionList (`handlerName`
  `onTap`) with SCActionShow/Hide/ToggleVisibility (`actionTarget` = object id or `self`) and
  SCActionRunJavaScript (jQuery `$(".dk-x").css("display", ...)`, convertible to tag actions).
  Unsupported by Colophon so far: SCFillInTheGaps, SCMatchWordWithPicture, SCMwwpPair.
* Asset ids map to files through `Contents/assets.sqlite` (`asset` table: `assetid`, `path`).
* Pages are 1024x768; overlay objects use `includeInPages2` (`auto` = all pages).

## Open questions for the author

* Project name (working title "Colophon"), licence (currently MIT OR Apache-2.0), repository location.
