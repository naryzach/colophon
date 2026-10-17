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
crates/colophon-editor   editing session (undo/redo), JSON command layer (incl. `import_book`), native
                         dialogs, local HTTP server (loopback only, Host/Origin checked)
crates/colophon-cli      `colophon new|demo|info|check|build|serve`
crates/colophon-import   importers (PubCoder, iBooks Author)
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

## Status (2026-10-17)

Built and tested: 94 Rust tests, 12 UI unit tests, clean `svelte-check`, production UI build.

| Piece | State |
|---|---|
| Core model, edit ops/undo, validation, XHTML normalizer, factory | done, unit-tested |
| EPUB 3 fixed-layout exporter + vanilla runtime | done; package integrity tests; widgets exercised in a real browser |
| Editor backend (session, JSON commands, loopback server, dialogs) | done, tested (incl. CSRF/DNS-rebinding and path-traversal tests) |
| Editor UI | working: pages, canvas (select/move/resize/rotate/snap/marquee), in-place rich text, inspector for every object kind, actions/behavior editor, quiz and gallery editors, masters, issues panel, preview, export, undo/redo, show-hidden toggle. Verified interactively in the browser pane |
| Desktop shell (Tauri v2) | builds; smoke-tested (window opens, embedded server serves UI and API). Not yet: installers, file associations, native menus, close-with-unsaved-changes prompt |
| Import in the editor | **Import a book** on the start screen and **Import…** in the toolbar (`import_book` command; the importer is picked by file extension). Tested: command with a tiny built `.pubcoder`, destination naming, errors, no session lock during the import; UI verified in the browser pane with a 41 MB PubCoder book (progress, report, error toast, unsaved-changes confirm, typed-path fallback). Not exercised: the native "Choose…" dialogs (code path exists; rfd and Tauri filters use the new `books` group) |
| PubCoder importer | done; imports the full Neuroanatomy Lab Manual (86 pages, 3,021 objects, 270 assets) in ~5 s with 0 validation errors; exports to 397 MB (PubCoder's own export: 439 MB) |

| iBooks Author importer | done; imports the Neuroanatomy `.ibooks` (94 pages = 87 book pages + 7 glossary pages, 764 objects, 169 assets) in ~3 s with 0 validation errors; exports to a 113 MB EPUB (the iBook is 213 MB). Keynote widgets become their cover picture (see below) |

Verified vs not:

* **Verified**: everything above in a Chromium-based browser pane; EPUB packaging structure (XML well-formedness, manifest/spine/nav consistency, `scripted` flags).
* **Verified (iBooks import)**: every exported page of the imported book parses as XML; about fifteen pages were looked at in a Chromium pane against the iBooks authoring thumbnails (cover, text with gallery, wrapped text, quizzes, drag-the-label slides, a pop-over opening, interactive image, video frame, tables, glossary) and the tap-to-reveal marker/label swap was checked by script; a unit test builds a tiny `.ibooks` in memory and checks each conversion.
* **Not verified (iBooks import)**: pixel comparison against Apple Books (text is laid out by Colophon's renderer with whatever "Helvetica Neue" resolves to, so line breaks can differ and text may overflow where iBooks just fit); text overflow was not measured on every page; the pan/zoom of the original interactive image; `.iba` input (deliberately not read).
* **Not verified**: the exported EPUB in Apple Books, Thorium, Kobo or other reading systems; EPUBCheck (not run, Java not used); macOS/Linux builds; the desktop app's native file dialogs (code path exists, not exercised); visual comparison of every imported page against the PubCoder export (page 1 and page 4 checked by eye).

Known gaps / next steps:

1. **PubCoder widgets without a Colophon equivalent**: fill-in-the-gaps, match-word-with-picture (imported as visible placeholders); image crop/zoom offsets (`imageZoom/imageX/imageY`) are not applied, only contain/cover.
2. **Editor**: group/ungroup UI, distribute, text styles, hotspot/label widget, flashcards, thumbnails of gallery images, drag-and-drop of media/fonts, find/replace, accessibility reading-order editor, live text-overflow warnings (the old QA script's job), responsive layout for windows narrower than ~900 px.
3. **Importers**: `.ibooks` is done (see below). Still open: PowerPoint decks (native shapes + hotspot hyperlinks -> tagged objects); the Keynote `.kpf` widgets inside iBooks (their slide art is vector, see below); an `.iba` reader (only worth it for authors who no longer have the exported `.ibooks`).
   * iBooks follow-ups: a text box's own `columns` setting *balances* columns while iBooks fills the first column first (the importer writes an explicit column wrapper instead; a `column-fill:auto` option on the text box would remove that hack); wrapping text around objects in column 2 and beyond; pop-over links placed inside body text (the card is kept, the link is not wired); picture frames (`-ibooks-stroke: frame`); equations; text shapes with elliptical outlines.
4. **Export**: image pipeline (downscale, recompress, thumbnails), reflowable EPUB, PDF/web export, EPUBCheck integration.
5. **Distribution**: Tauri bundles/installers, signing, auto-update; CI for Windows/macOS/Linux.
6. **macOS/Linux**: native dialogs run through the Tauri dialog plugin in the desktop app, but `colophon serve` uses `rfd` from server threads, which macOS requires on the main thread.

## Import in the editor

`import_book {file, dest_dir?}` picks the importer by file extension (`importer_for` in
`crates/colophon-editor/src/import.rs`; a new format is one `match` arm there plus its extension in
`Filter::Books`), runs it **without the session lock** (a 560 MB book takes seconds, and the editor
must stay responsive) into a hidden staging folder, then renames that to
`<dest_dir>/<book title>.colophon` (`-2`, `-3`… when taken) and opens it. A failed import leaves
nothing behind. `dest_dir` defaults to `Documents/Colophon` under the home folder, never the
source's folder (sources often sit in OneDrive, and a book can be hundreds of MB). The command returns
`{status, report}`; the report is built by hand from the importer's `ImportReport` fields (title,
pages, objects, assets, asset_bytes, unsupported, warnings) plus `path` and `source`. The UI runs the
book check after a successful import and shows the report in a dialog.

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

## iBooks Author format notes (for the importer)

**Which file to import: the exported `.ibooks`, not the `.iba` authoring bundle.**

| | `.ibooks` (the export) | `.iba` (the authoring bundle) |
|---|---|---|
| Container | zip: `META-INF/container.xml`, `OPS/ibooks.opf` + `ibooks.ncx`, `OPS/contentN.xhtml`, `OPS/assets/{css,images,media,fonts,svg,widgets,hints}` | zip of a document bundle: one 7 MB `index.xml` (Apple SF-XML, `sl:`/`sf:`/`sfa:` namespaces), the original media at the top level, one folder per Keynote widget, `QuickLook/` |
| Text styles | resolved into CSS classes (`class="s4 s5"` on paragraphs, `.cN` on runs) | about 5,000 styles in `sf:stylesheet` with parent chains, referenced from every paragraph |
| Geometry | one `@page ::nth-instance { ::slot(id) { left; top; width; height; z-index } }` per landscape page | `sf:geometry`, bezier paths and wraps per drawable, plus a second (portrait) layout |
| Widgets | plain `data-*` attributes and child elements (gallery items with captions, review answers with weights, pop-over text) | `sl:gallery-widget-info`, `sl:multi-choice-question`, ... as cross-referenced model objects |
| Flowing text | the page breaks are marked in the text (`<a class="pageShape" id="pageN">`) | one text frame that "overflows" onto generated pages |
| Stability | EPUB 2 plus Apple extensions; the same across iBooks Author releases | a private serialisation (this file is `sl:version 122015020600`); a reader would have to re-implement Apple's style inheritance |
| What only it has | | original-resolution art, authoring-only placeholders, thumbnails (none of which a book needs) |

`colophon import ibooks book.iba x` stops with a message that says to export from iBooks Author (File > Export > iBooks) and import that.

What the importer relies on (all measured on the Neuroanatomy book):

* **Layout**: only the landscape (paginated) layout is imported: 1024 x 748 pt pages, the number of `@page` blocks equals `ibooks:pageCount`. Points are Colophon pixels. Slots parked far off the page (the "missing picture" icon) are skipped; pop-overs are parked there on purpose and are placed beside their trigger instead.
* **Type**: font sizes are percentages of 12 pt (`125%` = 15 px). `line-height: 1.40em` is a multiple of the font's *natural* line height, not of its size; from the line positions iBooks recorded itself (`assets/hints/*.plist`, `IBLF` records) body text at 16 px with `1.40em` is 25.2 pt per line, so the importer writes a unitless `em x 1.13`. A paragraph's space-before is ignored at the top of a text frame (CSS does not), so the first paragraph's top margin is zeroed.
* **Body text across pages**: the whole section's text is one flow; the `pageShape` anchors cut it into one text box per page (inline markup is closed and reopened at the cut). Blank spacer paragraphs at the end of a page are dropped; at the start they are kept (authors use them to push text below a widget).
* **Wrapping**: slots with `-ibooks-box-wrap-exterior-path` make the body text flow around them. A float cannot start part-way down a frame, so each wrapped object becomes a one-pixel "gap" float of the right height followed by a float of the object's size (`<div data-cl="wrap">`, first column only). Multi-column body frames are written as `<div data-cl="columns" style="height:..;column-fill:auto">` because the text box's `columns` setting balances.
* **Fills and strokes**: `fill`, `stroke`, `stroke-width`, `box-shadow` on the shape classes; gradients (`url(#SVG_DEF_n)`) become the average of their stops (read from `assets/svg/contentN.svg`); every iBooks style carries a grey 1 pt stroke, so thin strokes are not drawn around pictures; a `clip-path` smaller than the picture is applied as a crop of the picture's box.
* **Widgets**: `object[data-widget-type=...]`

  | iBooks | Colophon |
  |---|---|
  | `gallery` | gallery (items, captions, title from the widget's title shape, thumbnails flag) |
  | `review`, multiple choice only | quiz (answers with `data-review-answer-weight` > 0 are correct) |
  | `review` with `associate-question` (drag the labels onto the picture) | one slide per question (tag `rvN-qK`) with previous/next buttons; multiple choice -> one-question quiz; drag-the-label -> the picture plus a square on each target that reveals its label (`data-review-target-region`, `data-review-answer-geometry`) |
  | `viewport` (pop-over) in `<aside id="viewport-popup-N-aside">`, opened by the picture wrapped in `<a epub:type="noteref" href="#viewport-popup-N-aside">` | hidden group (background + text/pictures) shown by the trigger, tap the card to close |
  | `interactive-image` (callouts with title, caption and leader line) | the picture, one button per label in the side panel, a hidden description card per label (the original bubble positions depend on the widget's pan/zoom and are not kept) |
  | `frame` containing `<video>` | media object with its title and caption |
  | `keynote` (`data-bundle-path` -> a `.kpf` folder) | its cover picture (`thumbnail.jpeg`, the full-size first slide); reported as unsupported with slide and tap-target counts |
  | glossary (`glossary.xhtml` + one `glossaryN.xhtml` per term) | Glossary pages (sorted, two scrolling columns); links in the text point to the page that holds the term |

* **Keynote widgets**: the `.kpf` folder has `header.json` (`slideList`, slide size), `thumbnail.jpeg`, one `<slideId>/<slideId>.json` per slide and `global/shared.pdf`. Each slide JSON lists its tap targets (`events[].hyperlinks[]`: a `?slideid=<id>` jump or a web address, with a `targetRectangle`), so the navigation graph is recoverable, but the slide art is a tree of layers whose textures are *pages of the vector PDF* (439 in one deck): drawing them needs a PDF renderer, which Colophon does not have. The `.iba` holds the same bundles as folders at its root. The fixtures contain no external `.key` or `.pages` documents (only these bundles), so there is nothing external to follow. A deck can be rebuilt as tagged objects with the existing PowerPoint route.
* **Not imported**: Keynote slides beyond the cover, picture frames (`-ibooks-stroke: frame`), equations, the search index, the portrait layout, the line-hint plists, text shapes with non-rectangular outlines (3 open curves in the Neuroanatomy book), pop-over links inside body text.

The import report lists what was converted (counts per widget kind), what was not (per source kind) and every judgement call as a warning.

## Open questions for the author

* Project name (working title "Colophon"), licence (currently MIT OR Apache-2.0), repository location.
