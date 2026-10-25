# Colophon Exporters & In-Place PubCoder Editing

Colophon supports multiple publication and export targets beyond standard EPUB 3 fixed-layout packages.

---

## 1. PubCoder Export & In-Place Editing

### Archive Structure
PubCoder packages (`.pubcoder`) are ZIP archives containing:
- `mimetype`: uncompressed `application/x-pubcoder`.
- `Contents/project.xml`: The complete project model (book metadata, device targets, overlay pages / masters, document pages, objects, and action lists).
- `Contents/assets.sqlite`: SQLite catalog of every file, in PubCoder's own table layout:
  ```sql
  CREATE TABLE asset (rowid INTEGER NOT NULL, assetid TEXT NOT NULL, name TEXT, category TEXT, path TEXT,
                      includeInPackage INTEGER, size INTEGER, width INTEGER, height INTEGER, duration INTEGER,
                      digest TEXT, thumb_XL TEXT, thumb_L TEXT, thumb_M TEXT, thumb_S TEXT, thumb_XS TEXT,
                      vers TEXT, alpha INTEGER DEFAULT 0, properties TEXT, PRIMARY KEY(rowid));
  ```
  `assetid` is a 32-character uppercase hex id. `path` is **relative to `Contents/Resources/`** (for example
  `images/logo.png`), never prefixed with `Resources/`: the file itself is the archive entry
  `Contents/Resources/<path>`. Only files that exist are catalogued, and two project files with the same name
  get distinct paths (`logo.png`, `logo-2.png`).
- `Contents/Resources/*`: Media assets organized into subdirectories (`images`, `audio`, `video`, `fonts`, `other`).
  Every file the book points at is packaged, including pictures mentioned only inside rich text or the book CSS,
  embedded fonts, and the cover.

PubCoder numbers pages and objects itself, so Colophon's ids do not survive in the file. Actions are written against
the numbers the pages and objects get there, so a button still toggles the same object and goes to the same page
after a round trip. Object settings use PubCoder's own property names (`rotation`, `hidden`, `alternativeText`,
`viewBackgroundColor`, `viewBorder*`, `viewShadowOuter*`, `lineHeight3`, ...), and the page size is stored in the
target device, as in PubCoder's files.

### In-Place Editing
Users can directly open `.pubcoder` packages in Colophon:
- **CLI**: `colophon serve book.pubcoder --ui ui/dist`
- **UI**: Click **Open .pubcoder…** from the Welcome screen, or select a `.pubcoder` file.

When opened:
1. Colophon stages the package into an isolated temporary workspace and imports it using `colophon_import::import_pubcoder`.
2. The `Session` tracks `backing_file: PathBuf`.
3. In the UI toolbar, a distinctive `PUBCODER` badge appears in the header.
4. When the user hits Save (`Ctrl+S` or the Save button), Colophon re-exports the book into the original archive.
   A save never makes the original worse (`crates/colophon-editor/src/inplace.rs`):
   1. The new file is written next to the original under a temporary name.
   2. It is **read back exactly the way Open reads it** and compared with the book in memory: pages, titles,
      chapters, every file the book points at, fonts, the stylesheet, the page size, masters, and **every setting of
      every object** (position, rotation, opacity, hidden, alt text, fill/border/radius/shadow, text spacing, quiz and
      gallery looks, and what each button's actions point at). Ids are compared by position, because the format
      renumbers them. Any difference means the save is **refused**: the message names what would be lost
      (for example `kind.text_align on 3 objects`), the original file is untouched, and the changes stay unsaved.
   3. The first save of a session copies the original to `<file>.bak` (never overwriting an older backup:
      `.bak`, `.bak-2`, ...). The UI tells you where. Later saves in the same session only replace the file.
   4. Only then is the new file moved into place with one rename.

The settings that PubCoder's format has no place for (text alignment/indent/hyphenation, text threading,
image zoom/pan, ellipse shapes, dashed borders, quiz feedback and explanations, gallery accent colours, groups) are
the ones that cause a refusal. Export the book as an EPUB (or keep it as a `.colophon` project) to keep those.

Other formats opened in place follow the same safe-save steps but with weaker comparisons:
- `.epub` is rebuilt object by object when reopened, so only pages and files are compared.
- `.iba` is compared on page count, object counts, files, and that every button still points at something.
- `.ibooks` is written as a plain EPUB, which the iBooks importer cannot read back, so saving into a `.ibooks`
  file is refused by the read-back step; use *Export* instead.

---

## 2. Standalone Web / HTML Player

The standalone web export generates a zero-dependency web publication folder suitable for self-hosting on static servers or running locally:
- **CLI**: `colophon build <project> --web <dest_folder>` (or `--format web`)
- **UI**: Toolbar **Export ▾** > **Web Publication (HTML)**

### Features:
- **Responsive Viewport Scaling**: Maintains the book's exact aspect ratio and dynamically scales using CSS transforms to fit any screen resolution without letterbox distortion.
- **Navigation Controls**:
  - Top toolbar with Previous / Next buttons, page number indicator, zoom in / out / fit toggles, and fullscreen mode.
  - Edge hotspots on left and right borders for quick clicks.
  - Keyboard shortcuts: `ArrowRight` / `PageDown` / `Space` (next), `ArrowLeft` / `PageUp` (previous), `Home` / `End`.
- **Slide-out Table of Contents**: Sidebar drawer showing page titles and chapters with instant jump.
- **Deep Linking**: Stores current page index in URL hash (e.g. `#page-3`) for bookmarking and sharing.
- **Static Compatibility**: Automatically exports `.html` mirrors alongside `.xhtml` files to work across web servers with strict XML MIME policies.

---

## 3. Direct PDF Document Export

Colophon generates print- and screen-ready PDF documents directly using `pdf-writer`:
- **CLI**: `colophon build <project> --pdf <output.pdf>` (or `--format pdf`)
- **UI**: Toolbar **Export ▾** > **PDF Document (.pdf)**

### Details:
- **Pure-Rust & Permissive**: Built with `pdf-writer` (MIT OR Apache-2.0, developed by Typst) with zero C libraries or AGPL dependencies.
- **Exact Geometry**: Translates Colophon 96 dpi screen coordinates to standard 72 pt/in PDF coordinates.
- **Layer Stacking**: Accurately renders background fills, master background objects (`master.below`), page objects, and master foreground furniture (`master.above`).
- **Shapes & Transforms**: Draws rectangles, rounded corners, ellipses (via cubic Bézier curves), borders, fills, and arbitrary rotation matrices.
- **Image XObjects**:
  - JPEGs are embedded directly as DCTDecode streams without lossy re-encoding.
  - PNGs, GIFs, and other formats are encoded as zlib-compressed FlateDecode RGB streams.
- **Typography**: Extracts and positions text lines, heading styles, and buttons using standard PDF Type 1 fonts (`/Helvetica`, `/Helvetica-Bold`, `/Times-Roman`, `/Courier`) with sanitized encoding.
- **Metadata**: Embeds document Title, Author, and Producer metadata into the PDF Info dictionary.
