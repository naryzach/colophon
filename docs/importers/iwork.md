# iWork importer (Keynote and Pages)

`colophon import keynote deck.key my-deck.colophon [--deck]`
`colophon import pages document.pages my-doc.colophon`

This file starts with the feasibility study that was done before any code was written; the
sections after it describe what was built and how it was checked (they are filled in as the work
lands).

## 1. What the user actually has

Searched: `Neuroanatomy Book\` (including `Assets`, `Past Exports`, the `.iba`, the `.ibooks`).

| What | Where | Count | Format |
|---|---|---|---|
| Keynote decks (`.key`) | `Assets\Interactive PPTs-Keynotes\Keynote Versions\` | 8 | modern iWork (Keynote 10.2 to 12), single-file zip |
| Pages documents (`.pages`) | `Past Exports\Widget and Cover Content\` | 43 | modern iWork, single-file zip; written by iBooks Author as "sidecar" files (build history says `iba-sidecar`, Pages M14.1) |
| Numbers (`.numbers`) | none | 0 | not needed |
| The same Keynote decks as PowerPoint | `Assets\Interactive PPTs-Keynotes\Powerpoint Versions\` | 8 | `.pptx` (the PowerPoint importer's job) |
| Keynote widgets inside the iBooks Author bundle | `Past Exports\Neuroanatomy Lab_GLM_Final_V3.iba` (folders such as `coronal interactive-3`) and `Neuroanatomy Lab_Final_V3.ibooks` (`OPS/assets/widgets/*.kpf`) | 7 | **not** `.key` files, see below |

The eight decks: `brainstem-re-purves_motor_nuclei`, `brainstem-re-purves_sensory_nuclei`,
`brainstem_tracts_review`, `coronal interactive`, `corticospinal tract`, `dcml tract`,
`horizontal all sections`, `spinothalamic tract` (6 to 24 MB each, 14 to 62 slides).

### The Keynote widgets inside the iBooks Author bundle are a different format

The `.iba` and `.ibooks` do not contain the `.key` files. Each Keynote widget is stored as a
"KPF" folder: `header.json` (title, slide size, slide id list, creator `Apple Keynote 6.x`), one
`<slide-uuid>/<slide-uuid>.json` per slide (a pre-rendered drawing description, 85 to 260 KB each),
`<slide-uuid>/thumbnail.jpeg` and `global/shared.pdf` (all pictures of the deck in one PDF). It is
what iBooks Author's Keynote export produced for display in an iBook. It is not editable Keynote
data, so it is out of scope for this importer; the iBooks importer is the right place to decide what
to do with it. What the iBooks importer already does with it: it keeps the widget's cover picture
and lists the interactive slides as unsupported. A real `.key` file (this importer) or the `.pptx`
version of the same deck (PowerPoint importer) is the better source for the interactive slides.

## 2. The format

Modern iWork (2013 and later) is a zip archive (older iWork '09 was a gzip'd `index.xml`/`index.apxl`
package; none of the user's files are that old, so it is not supported and gets a clear error).

```
Index/Document.iwa  Index/Slide-<id>.iwa  Index/MasterSlide-<id>.iwa  Index/DocumentStylesheet.iwa
Index/Metadata.iwa  Index/CalculationEngine.iwa ...      (one .iwa per slide in Keynote 10+)
Data/<media files>  (pictures, movies, slide thumbnails `st-<slide uuid>-<id>.jpg`)
Metadata/Properties.plist  Metadata/BuildVersionHistory.plist  preview*.jpg
```

An `.iwa` file is:

1. a sequence of Snappy chunks: a zero byte, a 3 byte little-endian length, then a raw Snappy block
   of that length (Apple's variant: no stream framing, no CRCs);
2. the decompressed bytes are a sequence of **archives**: a varint length, a `TSP.ArchiveInfo`
   protobuf (`identifier` = object id, and one `MessageInfo` per payload with `type` and `length`),
   then that many payload bytes. Each payload is a protobuf message whose type is looked up in a
   table of numeric type ids (for example 5 = `KN.SlideArchive`, 3008 = `TSD.GroupArchive`,
   2011 = `TSWP.ShapeInfoArchive`, 2001 = `TSWP.StorageArchive`);
3. messages refer to each other by object id (`TSP.Reference`), media by data id
   (`TSP.DataReference`, resolved through `TSP.PackageMetadata.datas` in `Index/Metadata.iwa` to a
   file in `Data/`).

Schemas are not published. They were recovered by the community from the app binaries; the field
numbers used here were taken from `obriensp/iWorkFileFormat` / `proto-dump`, `cyberbryce/iwork` and
`psobot/keynote-parser` as a reference and were then **checked against the user's own files**
(decoding with generic protobuf output, comparing with Keynote's slide thumbnails stored in each
file). No code or `.proto` text from those projects is copied; the table in
`crates/colophon-import/src/iwork/` is written from scratch.

Field numbers are stable across Keynote versions (protobuf), but Apple adds fields and message
types; the importer reads only what it knows and ignores the rest.

## 3. Verdict

| Format | Feasible natively? | Notes |
|---|---|---|
| Keynote (`.key`, 2013+) | **Yes** | Snappy + protobuf is small; slides, groups, shapes, text, pictures and slide links are plain archives. Animations (builds), transitions, charts, tables, media beyond pictures are not converted. |
| Pages (`.pages`, 2013+) | **Yes, simplified** | Floating objects convert like Keynote ones; flowing body text becomes text boxes (see section 6). |
| Numbers | not attempted | not part of the brief and no files |
| iWork '09 (`index.xml`/`index.apxl`) | no | different (XML) format, none present; error message says to open and re-save in current Keynote/Pages, or export to PPTX/PDF |
| Anything unreadable | error | tells the user to export to PPTX (Keynote: File > Export To > PowerPoint) and use the PowerPoint importer |

Needed outside the format itself:

* `Snappy` decompression: about 60 lines, written here (no dependency).
* Pictures: Keynote keeps pictures as PNG/JPEG (copied as is), **TIFF** (macOS paste; decoded and
  re-encoded as PNG with the `tiff` and `png` crates, both MIT/Apache-2.0) and single-image
  **PDF** (macOS paste "Quartz PDFContext" files: one Flate RGB image plus a gray soft mask;
  extracted and re-encoded as PNG; PDFs of any other shape fall back to Keynote's 256 px preview
  with a warning).

The sections below are completed as the importer is built.
