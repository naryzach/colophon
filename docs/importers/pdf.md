# PDF importer

```
colophon import pdf <file.pdf> <dest.colophon> [--mode image|text] [--password <pw>] [--scale <n>] [--page-width <px>]
```

Turns a PDF into a Colophon project, so you can start from an existing handout or manual and add the
interactivity (buttons, show/hide, quizzes, galleries) in the editor. Code: `crates/colophon-import/src/pdf/`.

This document has the library decision (written before the code), then the behaviour, what converts and what
does not, and how it was verified.

| Option | Default | Meaning |
|---|---|---|
| `--mode image` | yes | a picture of each page plus an invisible text layer |
| `--mode text` | | editable text boxes, images and shapes |
| `--password` | none | for an encrypted file (files that only restrict printing/copying open without it) |
| `--scale` | 2.0 | image mode: pixels drawn per page pixel (2 = twice the page size) |
| `--page-width` | PDF width x 96/72 | width of a book page in px; the height follows |

From Rust: `colophon_import::import_pdf(src, dest)` or `import_pdf_with(src, dest, &PdfOptions { .. })`
(`PdfOptions` also has `jpeg_quality` and `threads`).

## Decision: which PDF stack

Requirements: permissive licence (Colophon is MIT OR Apache-2.0, so nothing AGPL/GPL, **not MuPDF**), builds
on Windows, macOS and Linux with `cargo build` alone, no runtime download, ideally pure Rust, and enough
of the PDF model to (1) draw a page to a bitmap, (2) read positioned text with Unicode, (3) read images and
simple vector shapes, (4) walk the document catalog for bookmarks, links and metadata, (5) open encrypted
files, (6) not hold a huge file in memory twice.

| Candidate | Licence | Pure Rust | Renders pages | Positioned text | Verdict |
|---|---|---|---|---|---|
| **hayro 0.8** (`hayro-syntax` + `hayro-interpret` + `hayro`) | Apache-2.0 OR MIT | yes (`forbid(unsafe_code)` in the interpreter and renderer) | yes (CPU rasteriser, `vello_cpu`) | yes, through a `Device` trait that receives glyph runs with Unicode, images and paths | **chosen** |
| `lopdf` 0.45 | MIT | yes | no | only a flat text dump, no positions or font sizes without writing a content-stream interpreter and font metrics ourselves | rejected: cannot produce the image mode, and text mode would need a second interpreter |
| `pdf` (pdf-rs) 0.10 | MIT | yes | no (the separate renderer is not maintained as a library) | partial | rejected |
| `pdf_oxide` 0.3 | MIT OR Apache-2.0 | yes | optional `rendering` feature (tiny-skia) that resolves fonts through the *system* font database, so the picture would differ per machine | yes | not chosen: young, and system-font dependent rendering is the opposite of a repeatable import |
| `pdfium-render` 0.9 | MIT OR Apache-2.0 (PDFium itself is BSD-3 / Apache-2.0) | no (binds to the PDFium C++ library) | yes, best fidelity | yes | not chosen: the crate does not contain PDFium. A `pdfium` shared library per OS and CPU (about 5 to 10 MB each) has to be built or downloaded and shipped next to the app and loaded at run time. Acceptable only if bundling is made clean; kept as the fallback if hayro turns out too weak |
| MuPDF (`mupdf-rs`), Ghostscript | AGPL-3.0 | no | yes | yes | **excluded by licence** |
| Poppler, pdf.js | GPL / needs a JS engine | no | yes | yes | excluded |

Why hayro:

* **It is the only candidate that is pure Rust, permissively licensed *and* a complete renderer.** One
  `cargo build` produces a binary that imports PDFs on all three platforms; nothing is downloaded or loaded.
* **The `Device` trait is exactly the hook the text mode needs.** The interpreter walks the page's content
  stream and calls `draw_glyph_run` (positioned glyphs with a Unicode value taken from `ToUnicode`, the Adobe
  Glyph List or `uniXXXX` names), `draw_image` and `draw_path`. The same interpreter drives the bitmap
  renderer, so what text mode reads is what image mode draws. Invisible text (render mode 3, the OCR layer of
  scanned PDFs) is reported too, with a `DrawMode::Invisible` flag.
* **Its object model is public.** `hayro-syntax` exposes `Dict`, `Array`, `Name`, `String` and `Stream`, so the
  importer can walk `/Outlines`, `/Dests`, `/Names`, page `/Annots` and `/Lang` itself. (hayro-syntax's own
  documentation says annotations are "not exposed"; they are reachable through the generic dictionary API.)
* **Encrypted files:** `Pdf::new_with_password` handles RC4 and AES (including an empty user password, the
  common "permissions only" encryption). A missing or wrong password becomes a clear error.
* **Image formats:** DCT, JPEG 2000 (`hayro-jpeg2000`), JBIG2 (`hayro-jbig2`) and CCITT (`hayro-ccitt`) are
  all pure Rust crates from the same project.
* **Bundled fonts are permissive.** With the `embed-fonts` feature hayro ships substitutes for the 14 standard
  PDF fonts: the Foxit fonts from PDFium (BSD-3-Clause), about 240 KB. The CMYK/Lab ICC profiles are CC0.
* **Whole dependency tree checked** (`cargo metadata`, 140 crates): every crate is MIT, Apache-2.0, BSD-3,
  Zlib, 0BSD, Unicode-3.0 or a dual licence that includes one of these. No GPL/AGPL/LGPL-only crate.

Known weaknesses of the choice (and what they mean for the importer):

* hayro is young (0.x). Its own notes list missing blending/isolation groups, knockout groups and colour-key
  masking. Pages that rely on them can render slightly wrong. Import still works and the report cannot see it.
  Check the first pages of an import by eye.
* No CJK fallback font is bundled. A PDF that uses a CJK font *without embedding it* renders those characters
  with the Latin substitute. Embedded CJK fonts are fine.
* The parser needs the whole file as one contiguous slice. For large PDFs the importer memory-maps the file
  (the operating system pages it in and out) instead of reading it into RAM.

Dependencies added to `crates/colophon-import`: `hayro` (which brings `hayro-syntax`, `hayro-interpret`,
`vello_cpu`, `kurbo`), `image` (PNG and JPEG encoders only) and `memmap2` (MIT OR Apache-2.0).
