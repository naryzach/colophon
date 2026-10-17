# Importing PowerPoint (.pptx)

```bash
# one page per slide (default)
colophon import pptx deck.pptx my-book.colophon

# interactive deck on a single page
colophon import pptx --deck deck.pptx my-book.colophon
```

The PowerPoint importer converts Microsoft PowerPoint presentation decks (`.pptx`) into Colophon books. Source: `crates/colophon-import/src/pptx/`.

## Modes

1. **Page-per-slide (default)**:
   Every slide in the presentation becomes its own Colophon page. Hyperlinks between slides become `go_to_page`, `next_page`, and `prev_page` actions.

2. **Single-page interactive deck (`--deck`)**:
   All slides are assembled on a single Colophon page. Every object on slide $N$ carries the tags `dk-<name>` and `dk-<name>-sN`. The first slide starts visible; subsequent slides start hidden. Slide-jump hyperlinks and hotspot shapes become tap actions that hide tag `dk-<name>` and show tag `dk-<name>-sTARGET`. This directly reproduces the interactive widget structure used in digital lab manuals without requiring iframes or external runtimes.

## What is converted

| PowerPoint feature | Colophon equivalent |
|---|---|
| Slide dimensions (`sldSz`) | Scaled from EMUs ($914,400\text{ EMU} = 96\text{ px} = 1\text{ in}$) to pixels. |
| Text frames and runs | Resolved into inline-styled HTML text boxes. Preserves font family, font size, bold, italic, underline, text colour, text alignment (left, center, right, justify), line spacing, and bullet/numbered lists. |
| Autoshapes | Rectangles, rounded rectangles, and ellipses become native Colophon shapes with fill and stroke. Other custom geometry is converted to inline SVG artwork. |
| Pictures | Embedded images (PNG, JPEG, GIF, WebP) are extracted, copied to `assets/`, and mapped to `ImageBox` objects with crop and rotation preserved. |
| Groups | Flattened in place; composite transformation matrices (translation, scale, rotation) are composed into final object positions and rotations. |
| Layout and Master inheritance | Shape and text placeholders inherit positions, dimensions, formatting, and defaults from slide layouts and slide masters. |
| Hyperlinks and Navigation | Slide jump actions (`ppaction://hlinksldjump`), next/prev jumps (`ppaction://hlinkshowjump?jump=nextslide|previousslide`), and web URLs (`http://`, `https://`) become interactive Tap bindings (`Action::GoToPage`, `Action::NextPage`, `Action::PrevPage`, `Action::OpenUrl`). |
| Visibility & Backgrounds | Slide background fills (solid colours, scheme colours) are applied. |

## What is not converted

Features not yet mapped are recorded in the import report under `unsupported` or as warnings:
* Dynamic animations, entrance/exit effects, and slide transition effects (slides are imported in their final static state).
* SmartArt diagrams and charts (rendered placeholder with warning).
* Audio and video elements embedded inside slides.
* EMF / WMF vector image formats (not supported natively in web engines; warning issued).
* Freehand ink annotations.

## Verification

* **Unit tests**: 20 automated tests in `crates/colophon-import/src/pptx/` verifying unit conversions, color cascading, run formatting, geometry scaling, rotation, and rels resolution.
* **Real fixtures**:
  - `coronal interactive_moritz.pptx` (14 slides, 594 objects, 3 assets, 2.7 MB): Verified in both default mode (14 pages) and `--deck` mode (1 page, 594 objects, interactive hotspot navigation), producing 0 validation errors.
  - `combined_horizontal_coronal_interactive.pptx` (30 slides, 1,358 objects, 2 assets, 4.5 MB): Verified in default mode (30 pages) and `--deck` mode with 0 validation errors.
