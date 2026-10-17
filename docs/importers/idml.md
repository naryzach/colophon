# Importing InDesign (IDML)

```bash
colophon import idml book.idml my-book.colophon
```

IDML is InDesign's open interchange format: a zip of XML files. The importer reads it into a new
Colophon project, prints a report of what it could not convert, and validates the result the way
`colophon check` does. Source: `crates/colophon-import/src/idml/`.

## Getting an IDML file out of InDesign

In InDesign: **File > Save As...** and choose *InDesign CS4 or later (IDML)* (hold Shift to make
"Save a Copy As..."), or, in recent versions, **File > Export...** and choose *InDesign Markup
(IDML)*.

IDML does not carry pictures that are only linked. They come across if you do one of these:

* embed them first (Links panel, *Embed Link*), or
* put the picture files in a `Links` folder next to the `.idml` file (or inside the zip), or
* import on the computer that still has the files where InDesign linked them.

A picture that cannot be found becomes a visible placeholder and a warning that names the file.

A binary `.indd` file cannot be imported with `colophon import idml`; the command says so and
explains how to export IDML. (Direct `.indd` import through the `indd` converter crate is not part of
this change; see "Binary .indd" below.)

## What is converted

| InDesign | Colophon |
|---|---|
| Each page of each spread (facing pages are split) | One page each, in order. Page size from the first page's geometry, points to px at 96 dpi (x 4/3); a page whose long edge would exceed 2400 px is scaled down and the report says by how much. Pages of other sizes keep their objects' positions on the book's single page size, with a warning. |
| Stacking order | Kept: objects are emitted in the spread's order, groups flattened in place. |
| Objects that straddle the spine | Shapes and pictures appear on both pages (the page clips them); text frames go to the page holding their centre. Objects entirely on the pasteboard are left out and counted. |
| Rectangles, ovals, rounded corners | Shape objects with fill, border (stroke weight, centred/inside/outside alignment, dashed/dotted), corner radius, rotation, opacity, drop shadow. |
| Polygons, lines, curves, skewed or mirrored items | Inline SVG with the transform baked into the path (exact geometry), fill/gradient, stroke, caps, joins, dashes. |
| Colours | Swatches (CMYK, RGB, Lab), tints, solid and gradient fills. CMYK is converted with a fixed SWOP-like table, not colour-managed (see below). Linear and radial gradients become CSS (or SVG) gradients using InDesign's start, length and angle. |
| Item transforms | `ItemTransform` matrices including nested groups: position, scale and rotation become the object's frame and rotation. |
| Groups | Flattened; every member carries a tag `group-<name>` so a show/hide action can address the group. A hidden group hides its members. |
| Text frames | Text boxes with the story's text. Insets become padding, columns and gutter, vertical alignment (top/centre/bottom), fill and stroke carry over. |
| Paragraph and character styles | Resolved through `BasedOn` chains and baked into inline styles: font family and style (bold/italic/semibold/light...), size, leading, colour/tint, tracking, capitals and small capitals, underline, strike-through, super/subscript, baseline shift, alignment (incl. justified-with-last-line), space before/after, indents, bullets and numbered lists, paragraph rules above and below. |
| Heading styles | Styles named `Heading 1`..`Heading 6` (or `H1`..) become `<h1>`..`<h6>` and the page takes the first level 1-2 heading as its title. |
| Threaded text frames | A story that runs through several frames is split across them at word boundaries. This is an **estimate** (average glyph width = half the font size); see below. |
| Tables | HTML tables: column widths, row heights, spans, cell fills, cell and outer-border strokes, vertical alignment, cell insets, cell text. Kept whole inside a column. |
| Footnotes | A superscript number in the text; the note text follows under a rule at the end of the frame's text. |
| Forced line breaks, tabs | A tab becomes an em space (tab stops are not reproduced). |
| Pictures | Embedded or linked PNG, JPEG, GIF, WebP, SVG are copied as assets. TIFF and BMP are converted to PNG. The frame's crop and the picture's scale and offset become the image's zoom and pan (so the frame stays the frame); an oval frame clips to an ellipse. Pictures anchored in a line of text become inline images. |
| Movies and sounds | Placed MP4/M4V/MOV/WebM video and MP3/M4A/AAC/WAV/OGG audio become media objects (controls on, no autoplay). |
| Master spreads | One Colophon master per master page (left/right), with a parent master's items included. The page-number marker (`<?ACE 18?>`) becomes the page-number field; a page that overrides a master item gets its own master variant without that item. |
| Hyperlinks | Text sources to a URL become `<a href>`; to a page or a text anchor become links to the page (`pN.xhtml`); page items that are link sources get a tap action (open URL / go to page). Cross-reference text keeps its generated wording and its link. |
| Buttons | The button's artwork plus a transparent object carrying the actions: go to URL / next / previous / first / last / a page, and show / hide / toggle objects (groups through their tag). |
| Layers, visibility | Hidden layers and hidden items are imported as hidden objects (the editor's "show hidden" shows them). Locked items are locked. |
| Alternative text | `CustomAltText` of the object's export options. |

## What is not converted

Each of these is counted in the report's *not converted* list, or mentioned in a warning, when
the importer meets it.

* **Effects** other than drop shadow: feathers, inner shadow, glows, bevel and emboss, satin;
  blend modes; drop shadows on free-form (SVG) shapes.
* **Text:** text on a path, text wrap around objects (text runs under the object), tab stops and
  tab leaders, drop caps, optical margin alignment, hyphenation and InDesign's line breaking
  (lines will break differently), horizontal/vertical glyph scaling, OpenType features, baseline grid,
  ruby/kenten/CJK features, index markers, endnotes, notes, conditional text. Tracked changes keep
  all of their text.
* **Anchored objects** other than picture frames (anchored text frames and groups).
* **Strokes:** arrow heads on lines, stroke styles other than solid/dashed/dotted, stroke gradients
  (first colour is used), overprint.
* **Corners** other than plain rounded ones; different radii per corner (the largest is used).
* **Pictures:** PSD, AI, EPS and PDF placements (a web view cannot show them; export PNG/JPEG),
  CMYK TIFFs the image decoder cannot read, clipping paths, alpha channels, a picture rotated or
  flipped inside its frame, colour profiles (no colour management).
* **Interactive:** buttons' hover/focus events, animations and page transitions, multi-state
  objects (the first state only), form fields, media options such as posters and play-on-page-turn.
* **Document:** sections and roman or prefixed page numbers (the field counts 1..n), bleed, slug,
  guides, grids, mixed inks, fonts (names are kept, files are not embedded; readers substitute
  fonts they do not have: the report lists them).

## Approximations to know about

* **Threaded frames.** Without InDesign's composer there is no way to know where a line breaks.
  The text is split across the frames of a thread by estimating line count (characters per line
  from the font size) and cutting at a space; keep-with rules and break characters are honoured.
  Check where each frame's text ends. Over-long stories put the remainder in the last frame.
* **CMYK to RGB** interpolates between the eight full-strength process mixes
  (cyan #00AEEF, magenta #EC008C, yellow #FFF200, ...). Black (K only) is a plain grey ramp so black text
  is exactly #000000. Rich blacks and spot colours are close, not exact.
* **Numbered lists** restart after any interrupting paragraph.
* **Footnotes** are placed after the text of the frame, not pinned to its bottom.
* **Frames with strokes**: a centred InDesign stroke is reproduced by growing the frame by half the
  stroke and drawing a CSS border; text insets are reduced accordingly.

## How it works (for maintainers)

* `package.rs` reads the zip, finds linked files, base64/percent-decoding.
* `styles.rs` / `color.rs`: `Styles.xml` and `Graphic.xml` into attribute bags and swatches.
* `text.rs`: story to paragraphs to inline-styled HTML; flow across frames; tables.
* `items.rs`: page items to objects: geometry, fills, strokes, pictures, SVG, buttons.
* `spread.rs`: pages of a spread, assigning items to pages, masters and their variants.
* `mod.rs`: the pipeline: designmap, hyperlinks, page ids, frame discovery and story flow,
  masters, pages, button actions, report.

Geometry conventions: IDML's `ItemTransform` is `a b c d tx ty` with `x' = a*x + c*y + tx`,
`y' = b*x + d*y + ty` (the PostScript/SVG convention, y down). InDesign rotates counter-clockwise
for positive angles, which appears as `b = -sin`; CSS rotates clockwise, so the importer's rotation
is `atan2(b, a)`. Spread space has its origin at the spine; a page's rectangle in it is its
`GeometricBounds` through its own `ItemTransform`.

## How this was verified

Run `cargo test -p colophon-import idml` (55 tests) and `cargo clippy -p colophon-import`.

**Verified**

* Synthetic IDML packages built in the tests (`tests.rs`, `tests_more.rs`) from the IDML
  specification and the shapes of files written by InDesign and DesignCraft: a master with left/right
  folios and page-number markers, three pages (one alone, a facing pair), styled text with hyperlinks,
  bullets, numbering, footnotes and tables, threaded frames, an embedded PNG with a crop, linked
  pictures found in the package / beside it, TIFF conversion, shapes with fills, strokes, gradients,
  shadows, rotation, skew and mirror, groups, hidden items and layers, buttons, page-item hyperlinks,
  overridden master items, huge pages, and the refusal messages.
* The importer, the editor and the exporter, end to end, on those packages: imported with
  `colophon import idml`, opened in the editor in the browser pane, checked with `colophon check`,
  built with `colophon build` (0 errors).
* **A realistic document:** DesignCraft's sample magazine (`designcraft-cli run --sample --export
  magazine.idml`, DesignCraft commit `fc36957`; its authors say its IDML export is hand-verified in
  InDesign) imports to 4 pages, 29 objects and 2 assets. Pages were compared by eye with
  DesignCraft's own renders of the same pages: cover, feature page, three-column page and swatch
  page match in layout, colours, gradients, embedded pictures, paragraph rules and master folios.
  Differences seen: fonts (the sample uses fonts not installed here), text wrap around the pull
  quote (not supported), and the line breaks.

**Not verified**

* **No real InDesign export was available.** The only InDesign file in the user's Neuroanatomy
  folder is a binary `UNR Neuroanatomy.indd` (InDesign 20.4); there was no `.idml`. Everything
  above that did not come from a real InDesign export (including the DesignCraft sample, which is a
  third-party writer's idea of IDML) is unverified against InDesign itself. Please export that
  document as IDML and run the importer on it.
* The element and attribute names for **buttons and their behaviours** (`GotoURLBehavior`,
  `ShowHideFieldsBehavior`, ...), for **page items as hyperlink sources**
  (`HyperlinkPageItemSource`), and for **placed movies and sounds** are written from the scripting
  object model and the specification, not from a real file; the importer reads them tolerantly.
* The rotation direction and matrix convention agree with DesignCraft's writer and with SVG, but
  no real InDesign rotated frame was imported.
* Large real-world books (performance, memory), right-to-left and CJK documents, and documents with
  hundreds of linked pictures.

## Binary .indd

`.indd` files cannot be read directly by this importer. The `indd` crate
(<https://github.com/storytold/indd-utils>, `indd::convert` turns `.indd`/`.indt` into an IDML package in
memory) is the intended route for `colophon import indd`; the importer already accepts a package
from memory plus the previews the converter extracts for missing links
(`idml::import_bytes`). The remaining shim (a git dependency pinned to
commit `7f3060e5bce78d21ea70e0d5eacb96edce15dfbe`, the `indd` module and the CLI arm) was not added
because adding that third-party dependency needs your approval; the hand-over note next to this
work has the code ready.

## Credits

Reference material consulted for element and attribute names: Adobe's published IDML
specification and scripting object model, and the open-source
[SimpleIDML](https://github.com/Starou/SimpleIDML) test packages and
[DesignCraft](https://github.com/storytold/designcraft) (MIT OR Apache-2.0), whose IDML writer was
read and whose sample magazine was exported as a fixture. No code was copied from either.
