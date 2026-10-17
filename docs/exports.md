# Colophon Exporters & In-Place PubCoder Editing

Colophon supports multiple publication and export targets beyond standard EPUB 3 fixed-layout packages.

---

## 1. PubCoder Export & In-Place Editing

### Archive Structure
PubCoder packages (`.pubcoder`) are ZIP archives containing:
- `mimetype`: uncompressed `application/x-pubcoder`.
- `Contents/project.xml`: The complete project model (book metadata, device targets, overlay pages / masters, document pages, objects, and action lists).
- `Contents/assets.sqlite`: SQLite database mapping numeric asset IDs to package relative paths with schema:
  ```sql
  CREATE TABLE asset (
      assetid TEXT PRIMARY KEY,
      name TEXT,
      category TEXT,
      path TEXT,
      includeInPackage INTEGER
  );
  ```
- `Contents/Resources/*`: Media assets organized into subdirectories (`images`, `audio`, `video`, `fonts`, `other`).

### In-Place Editing
Users can directly open `.pubcoder` packages in Colophon:
- **CLI**: `colophon serve book.pubcoder --ui ui/dist`
- **UI**: Click **Open .pubcoder…** from the Welcome screen, or select a `.pubcoder` file.

When opened:
1. Colophon stages the package into an isolated temporary workspace and imports it using `colophon_import::import_pubcoder`.
2. The `Session` tracks `backing_file: PathBuf`.
3. In the UI toolbar, a distinctive `PUBCODER` badge appears in the header.
4. When the user hits Save (`Ctrl+S` or the Save button), Colophon persists the changes to the internal model and automatically re-exports the package directly into the original `.pubcoder` archive on disk via `colophon_export::export_pubcoder`.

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
