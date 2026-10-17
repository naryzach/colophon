# Importing DesignCraft (.designcraft)

```bash
colophon import designcraft book.designcraft my-book.colophon
```

DesignCraft (https://github.com/storytold/designcraft) is an open-source, Rust-based layout tool saving documents as `.designcraft`: a zip package containing `document.json`, `assets/`, and `meta.json`.

Source: `crates/colophon-import/src/designcraft/`.

## What is converted

| DesignCraft feature | Colophon equivalent |
|---|---|
| Pages and Spreads | Each page of a spread becomes an individual Colophon page. Page dimensions in points are converted to 96 dpi pixels ($\times 4/3$). Oversized pages ($> 2048\text{ px}$) are scaled down proportionally with a report warning. |
| Parent pages (masters) | Parent pages become Colophon masters by side (left/right). The page-number marker is translated to the `<span data-field="page">` dynamic field. |
| Z-order and Stacking | Frame ordering within spreads and layers is preserved. |
| Text frames and Stories | Paragraph and character styles are resolved through style inheritance into inline-styled XHTML. Preserves fonts, sizes, line heights, indents, alignments, text colors, and lists. Threaded stories are split across frame chains. |
| Tables | Converted to semantic HTML tables with column widths, borders, fills, and cell insets. |
| Footnotes | Reference marks within text frames are preserved with note blocks placed at the end of the frame. |
| Shapes and Geometry | Rectangles, ovals, polygons, and vector paths become native shape objects or crisp inline SVG. Stroke weights, dash styles, and corner roundings are preserved. |
| Colors and Swatches | Named, RGB, and CMYK swatches (converted to sRGB approximations). Solid fills, tints, and linear/radial gradients. |
| Images | Copied from `assets/` by content hash, preserving crop, scale, and fit. |
| Multi-state objects (MSO) | Converted into tagged Colophon objects where only the active state is initially visible, with interactive switch buttons. |
| Interactivity | Buttons and actions (show/hide objects, open URLs, go to pages). Bookmarks become page chapters and navigation links. |

## What is not converted

Features not yet mapped are logged in the import report under `unsupported` or as warnings:
* Complex text wrap around arbitrary contour vectors.
* Advanced graphic effects (drop shadows, feathering, bevel/emboss).
* Baseline grid alignment.
* PDF form field elements.

## Verification

* **Unit tests**: 54 automated unit and integration tests passing in `crates/colophon-import/src/designcraft/tests.rs` covering layout, text threading, footnotes, tables, colors, multi-state objects, and parents.
* Evaluated against DesignCraft format version 2 schema.
