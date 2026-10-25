//! PubCoder (.pubcoder) exporter.
//!
//! Produces a standard PubCoder project archive containing:
//! - `Contents/project.xml`: The complete project structure, pages, masters, objects, styles, and action lists.
//! - `Contents/assets.sqlite`: SQLite catalog mapping asset IDs to paths in the bundle.
//! - `Contents/Resources/*`: All asset files (images, audio, video, fonts).

use colophon_core::assets::AssetKind;
use colophon_core::geom::Color;
use colophon_core::*;
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::{io_err, Error, Result};

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// PubCoder color format is RRGGBBTT, where TT is transparency: `255 - alpha`.
fn color_to_pubcoder(c: Color) -> String {
    let transparency = 255u8.saturating_sub(c.a);
    format!("{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, transparency)
}

/// One file in the package.
struct AssetEntry {
    /// 32-character uppercase hex id, like the ones PubCoder writes.
    id: String,
    /// Path relative to `Contents/Resources/` (for example `images/cover.png`). This is the value stored
    /// in `assets.sqlite`; the file itself lives at `Contents/Resources/<path>` in the archive.
    path: String,
}

struct AssetCatalog {
    /// Keyed by the asset path used in the Colophon project (for example `images/cover.png`).
    entries: BTreeMap<String, AssetEntry>,
}

/// Deterministic 64-bit FNV-1a, so the same asset always gets the same id.
fn fnv1a(bytes: &[u8], seed: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn asset_id(path: &str) -> String {
    format!("{:016X}{:016X}", fnv1a(path.as_bytes(), 0), fnv1a(path.as_bytes(), 0x9e37_79b9_7f4a_7c15))
}

fn category_of(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Image => "image",
        AssetKind::Audio => "audio",
        AssetKind::Video => "video",
        AssetKind::Font => "font",
        AssetKind::Other => "document",
    }
}

impl AssetCatalog {
    fn build(book: &Book, assets_dir: &Path) -> Self {
        let mut entries: BTreeMap<String, AssetEntry> = BTreeMap::new();
        let mut taken: HashSet<String> = HashSet::new();

        // Only files that exist can be packaged; a reference to a missing file stays unresolved.
        let mut record = |src: &str| {
            let clean = src.trim().trim_start_matches('/').to_string();
            if clean.is_empty() || entries.contains_key(&clean) || !assets_dir.join(&clean).is_file() {
                return;
            }
            let kind = colophon_core::assets::kind_of(&clean);
            let subfolder = match kind {
                AssetKind::Image => "images",
                AssetKind::Audio => "audio",
                AssetKind::Video => "video",
                AssetKind::Font => "fonts",
                AssetKind::Other => "other",
            };
            let file_name = Path::new(&clean).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "asset".to_string());
            // Two project files with the same name (images/a/x.png, images/b/x.png) must not share a path.
            let (stem, ext) = match file_name.rsplit_once('.') {
                Some((s, e)) => (s.to_string(), format!(".{e}")),
                None => (file_name.clone(), String::new()),
            };
            let mut path = format!("{subfolder}/{file_name}");
            let mut n = 1;
            while !taken.insert(path.to_ascii_lowercase()) {
                n += 1;
                path = format!("{subfolder}/{stem}-{n}{ext}");
            }
            entries.insert(clean.clone(), AssetEntry { id: asset_id(&clean), path });
        };

        // Everything the book points at: objects, rich text, quizzes, CSS, fonts and the cover.
        for src in book.asset_refs() {
            record(&src);
        }

        Self { entries }
    }

    fn id_of(&self, src: &str) -> Option<&str> {
        let clean = src.trim().trim_start_matches('/');
        self.entries.get(clean).map(|e| e.id.as_str())
    }

    /// `assets.sqlite` with the same table and indexes PubCoder itself writes.
    fn create_sqlite(&self, assets_dir: &Path) -> Result<Vec<u8>> {
        let temp = tempfile::NamedTempFile::new().map_err(|e| Error::Io { path: PathBuf::from("temp.sqlite"), source: e })?;
        {
            let mut conn = Connection::open(temp.path())?;
            conn.execute_batch(
                "CREATE TABLE asset (rowid INTEGER NOT NULL, assetid TEXT NOT NULL, name TEXT, category TEXT, path TEXT, includeInPackage INTEGER, size INTEGER, width INTEGER, height INTEGER, duration INTEGER, digest TEXT, thumb_XL TEXT, thumb_L TEXT, thumb_M TEXT, thumb_S TEXT, thumb_XS TEXT, vers TEXT, alpha INTEGER DEFAULT 0, properties TEXT, PRIMARY KEY(rowid));
                 CREATE INDEX index_asset_assetid ON asset(assetid);
                 CREATE INDEX index_asset_name ON asset(name);
                 CREATE INDEX index_asset_category ON asset(category);
                 CREATE INDEX index_asset_path ON asset(path);",
            )?;
            let tx = conn.transaction()?;
            for (n, (src, e)) in self.entries.iter().enumerate() {
                let name = Path::new(&e.path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| src.clone());
                let kind = colophon_core::assets::kind_of(src);
                let disk = assets_dir.join(src);
                let size = fs::metadata(&disk).map(|m| m.len() as i64).unwrap_or(0);
                let (w, h) = if kind == AssetKind::Image { colophon_core::assets::image_size(&disk).map_or((0, 0), |(w, h)| (i64::from(w), i64::from(h))) } else { (0, 0) };
                // Fonts are always packaged; PubCoder itself writes 0 for pictures.
                let include = i64::from(kind == AssetKind::Font);
                tx.execute(
                    "INSERT INTO asset (rowid, assetid, name, category, path, includeInPackage, size, width, height, duration) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
                    rusqlite::params![(n + 1) as i64, e.id, name, category_of(kind), e.path, include, size, w, h],
                )?;
            }
            tx.commit()?;
        }
        let buf = fs::read(temp.path()).map_err(|e| Error::Io { path: temp.path().to_path_buf(), source: e })?;
        Ok(buf)
    }
}

pub fn export_pubcoder(book: &Book, assets_dir: &Path, dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let file = File::create(dest).map_err(io_err(dest))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored_options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    // 1. mimetype (stored, not compressed)
    zip.start_file("mimetype", stored_options)?;
    zip.write_all(b"application/x-pubcoder")
        .map_err(io_err(dest))?;

    // 2. Build asset catalog and SQLite database
    let catalog = AssetCatalog::build(book, assets_dir);
    let sqlite_bytes = catalog.create_sqlite(assets_dir)?;
    zip.start_file("Contents/assets.sqlite", options)?;
    zip.write_all(&sqlite_bytes).map_err(io_err(dest))?;

    // 3. Copy asset files into the zip (streamed: videos can be large). The database path is relative
    //    to Contents/Resources, so the archive entry is Contents/Resources/<path>.
    for (src, entry) in &catalog.entries {
        let disk_path = assets_dir.join(src);
        let mut f = File::open(&disk_path).map_err(io_err(&disk_path))?;
        let len = f.metadata().map_err(io_err(&disk_path))?.len();
        let opts = if matches!(colophon_core::assets::kind_of(src), AssetKind::Image | AssetKind::Video | AssetKind::Audio) { stored_options } else { options };
        zip.start_file(format!("Contents/Resources/{}", entry.path), opts.large_file(len >= 0xFFFF_FFFF))?;
        std::io::copy(&mut f, &mut zip).map_err(io_err(&disk_path))?;
    }

    // 4. Generate Contents/project.xml
    let xml = generate_project_xml(book, &catalog);
    zip.start_file("Contents/project.xml", options)?;
    zip.write_all(xml.as_bytes()).map_err(io_err(dest))?;

    zip.finish()?;
    Ok(())
}

fn generate_project_xml(book: &Book, catalog: &AssetCatalog) -> String {
    let mut out = String::with_capacity(32 * 1024);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<SCProject>\n  <SCProperties>\n");
    write_prop_str(&mut out, "bookTitle", &book.meta.title);
    write_prop_str(&mut out, "bookAuthor", &book.meta.authors.join(", "));
    write_prop_str(&mut out, "bookPublisher", &book.meta.publisher);
    write_prop_str(&mut out, "bookDescription", &book.meta.description);
    write_prop_str(&mut out, "bookRights", &book.meta.rights);
    write_prop_str(&mut out, "bookLanguage", &book.meta.language);
    write_prop_str(&mut out, "customCssStyles", &book.css);
    if let Some(id) = book.cover.as_deref().and_then(|c| catalog.id_of(c)) {
        write_prop_str(&mut out, "colophonCover", id);
    }
    // Font family, weight and style are not part of PubCoder's catalog; keep them alongside it.
    let fonts: Vec<serde_json::Value> = book
        .fonts
        .iter()
        .filter_map(|f| catalog.id_of(&f.src).map(|id| serde_json::json!({"id": id, "family": f.family, "weight": f.weight, "italic": f.italic})))
        .collect();
    if !fonts.is_empty() {
        write_prop_str(&mut out, "colophonFonts", &serde_json::Value::Array(fonts).to_string());
    }
    write_prop_str(&mut out, "author", &book.meta.authors.join(", "));
    write_prop_real(&mut out, "pageWidth", book.page_size.w);
    write_prop_real(&mut out, "pageHeight", book.page_size.h);
    write_prop_str(&mut out, "version", "3.0");
    write_prop_str(&mut out, "language", &book.meta.language);

    // Collect master IDs and page IDs
    let master_ids: Vec<String> = (1..=book.masters.len()).map(|i| i.to_string()).collect();
    write_prop_str(&mut out, "overlayPagesArray", &master_ids.join(","));

    let page_ids: Vec<String> = (1..=book.pages.len()).map(|i| (i + 10).to_string()).collect();
    write_prop_str(&mut out, "pagesArray", &page_ids.join(","));
    // PubCoder numbers everything itself, so Colophon's ids do not survive. Actions are written against the
    // numbers the pages and objects get in this file, or a button would point at a page that is no longer there.
    let page_numbers: HashMap<String, String> = book.pages.iter().zip(&page_ids).map(|(p, n)| (p.id.clone(), n.clone())).collect();
    out.push_str("  </SCProperties>\n");
    // The page size lives in the target device, as it does in PubCoder's own files.
    out.push_str("  <properties><currentTargetDeviceID>1</currentTargetDeviceID></properties>\n");
    out.push_str(&format!(
        "  <targets><devices><SCDevice><properties><id>1</id><name>Colophon</name><screenWidth>{}</screenWidth><screenHeight>{}</screenHeight></properties></SCDevice></devices></targets>\n",
        book.page_size.w, book.page_size.h
    ));

    // Overlay pages (masters)
    out.push_str("  <overlayPages>\n");
    let mut id_counter = 1000usize;
    for (i, master) in book.masters.iter().enumerate() {
        let m_id = (i + 1).to_string();
        out.push_str(&format!("    <SCOverlayPage objectID=\"{m_id}\">\n"));
        out.push_str(&format!("      <properties><label>{0}</label><name>{0}</name></properties>\n", escape_xml(&master.name)));
        out.push_str("      <SCProperties>\n");
        write_prop_str(&mut out, "includeInPages2", "auto");
        
        let mut obj_ids = vec![];
        for _ in master.below.iter().chain(master.above.iter()) {
            id_counter += 1;
            obj_ids.push(id_counter.to_string());
        }
        write_prop_str(&mut out, "objectsArray", &obj_ids.join(","));
        out.push_str("      </SCProperties>\n");

        out.push_str("      <objects>\n");
        let object_numbers: HashMap<String, String> = master.below.iter().chain(master.above.iter()).zip(&obj_ids).map(|(o, n)| (o.id.clone(), n.clone())).collect();
        let ids = Numbering { pages: &page_numbers, objects: &object_numbers };
        let mut idx = 0;
        for o in master.below.iter().chain(master.above.iter()) {
            write_object(&mut out, o, &obj_ids[idx], catalog, &mut id_counter, &ids);
            idx += 1;
        }
        out.push_str("      </objects>\n");
        out.push_str("    </SCOverlayPage>\n");
    }
    out.push_str("  </overlayPages>\n");

    // Document pages
    out.push_str("  <pages>\n");
    for (i, page) in book.pages.iter().enumerate() {
        let p_id = (i + 11).to_string();
        out.push_str(&format!("    <SCPage objectID=\"{p_id}\">\n"));
        out.push_str(&format!("      <properties><label>{}</label></properties>\n", escape_xml(&page.title)));
        out.push_str("      <SCProperties>\n");
        write_prop_str(&mut out, "pageTitle", &page.title);
        if let Some(chapter) = &page.chapter {
            write_prop_str(&mut out, "chapterName", chapter);
        }

        let mut obj_ids = vec![];
        for _ in &page.objects {
            id_counter += 1;
            obj_ids.push(id_counter.to_string());
        }
        write_prop_str(&mut out, "objectsArray", &obj_ids.join(","));
        out.push_str("      </SCProperties>\n");

        out.push_str("      <objects>\n");
        let object_numbers: HashMap<String, String> = page.objects.iter().zip(&obj_ids).map(|(o, n)| (o.id.clone(), n.clone())).collect();
        let ids = Numbering { pages: &page_numbers, objects: &object_numbers };
        for (oi, o) in page.objects.iter().enumerate() {
            write_object(&mut out, o, &obj_ids[oi], catalog, &mut id_counter, &ids);
        }
        out.push_str("      </objects>\n");
        out.push_str("    </SCPage>\n");
    }
    out.push_str("  </pages>\n");
    out.push_str("</SCProject>\n");

    out
}

fn write_prop_str(out: &mut String, name: &str, val: &str) {
    out.push_str(&format!("    <SCProperty name=\"{name}\" type=\"string\"><val>{}</val></SCProperty>\n", escape_xml(val)));
}

fn write_prop_real(out: &mut String, name: &str, val: f32) {
    out.push_str(&format!("    <SCProperty name=\"{name}\" type=\"real\"><val>{val}</val></SCProperty>\n"));
}

fn write_prop_bool(out: &mut String, name: &str, val: bool) {
    out.push_str(&format!("    <SCProperty name=\"{name}\" type=\"bool\"><val>{}</val></SCProperty>\n", if val { "1" } else { "0" }));
}

fn write_appearance(out: &mut String, a: &Appearance, is_quiz: bool) {
    if let Some(fill) = a.fill {
        write_prop_str(out, "viewBackgroundColor", &color_to_pubcoder(fill));
    }
    if a.border.is_some() || a.radius > 0.0 {
        // PubCoder only honours the corner radius while its border switch is on, so a rounded box with no line
        // keeps the switch on and simply has no colour.
        write_prop_bool(out, "viewBorderEnabled", true);
        if let Some(b) = &a.border {
            write_prop_str(out, "viewBorderColor", &color_to_pubcoder(b.color));
            write_prop_real(out, "viewBorderWidth", b.width);
        }
        write_prop_real(out, "viewBorderCornerRadius", a.radius);
    }
    if let Some(sh) = &a.shadow {
        write_prop_bool(out, "viewShadowOuterEnabled", true);
        write_prop_str(out, "viewShadowOuterColor", &color_to_pubcoder(sh.color));
        write_prop_real(out, "viewShadowOuterDX", sh.dx);
        write_prop_real(out, "viewShadowOuterDY", sh.dy);
        write_prop_real(out, "viewShadowOuterBlur", sh.blur);
        write_prop_real(out, "viewShadowOuterSpread", sh.spread);
    }
    if is_quiz {
        // A quiz reads its own radius property and treats a missing one as square.
        write_prop_real(out, "quizCornerRadius", a.radius);
    }
}

/// The numbers this file gives to the pages, and to the objects on the page being written.
struct Numbering<'a> {
    pages: &'a HashMap<String, String>,
    objects: &'a HashMap<String, String>,
}

fn write_object(out: &mut String, o: &Object, id_str: &str, catalog: &AssetCatalog, id_counter: &mut usize, ids: &Numbering) {
    let tag = match &o.kind {
        Kind::Text(_) => "SCText",
        Kind::Image(_) => "SCImage",
        Kind::PanZoom(_) => "SCPanZoomImage",
        Kind::Shape(_) => "SCRectangle",
        Kind::Button(_) => "SCButton",
        Kind::Gallery(_) => "SCImageGallery",
        Kind::Quiz(_) => "SCQuiz",
        Kind::Media(_) => "SCMovie",
        Kind::Html(_) => "SCSmartObject",
        _ => "SCRectangle",
    };

    out.push_str(&format!("            <{tag} objectID=\"{id_str}\">\n"));
    out.push_str(&format!("              <properties><label>{}</label></properties>\n", escape_xml(&o.name)));
    out.push_str("              <SCProperties>\n");
    // Standard geometry and appearance properties
    out.push_str(&format!("                <SCProperty name=\"x\" type=\"real\"><val>{}@1</val></SCProperty>\n", o.frame.x));
    out.push_str(&format!("                <SCProperty name=\"y\" type=\"real\"><val>{}@1</val></SCProperty>\n", o.frame.y));
    out.push_str(&format!("                <SCProperty name=\"w\" type=\"real\"><val>{}@1</val></SCProperty>\n", o.frame.w));
    out.push_str(&format!("                <SCProperty name=\"h\" type=\"real\"><val>{}@1</val></SCProperty>\n", o.frame.h));
    // These are the names PubCoder itself uses (and the importer reads), so a saved file keeps its look.
    write_prop_real(out, "rotation", o.rotation);
    write_prop_real(out, "opacity", o.opacity);
    write_prop_bool(out, "hidden", o.hidden);
    write_prop_bool(out, "isLocked", o.locked);
    if !o.alt.is_empty() {
        write_prop_str(out, "alternativeText", &o.alt);
    }
    write_prop_bool(out, "isDecorative", o.decorative);
    if !o.css.is_empty() {
        write_prop_str(out, "customCssStyles", &o.css);
    }
    // PubCoder has one list of CSS classes; the tags that actions address travel in it when there are no classes.
    let classes = if o.class.is_empty() { o.tags.join(" ") } else { o.class.clone() };
    if !classes.is_empty() {
        write_prop_str(out, "customCssClasses", &classes);
    }
    write_appearance(out, &o.appearance, matches!(o.kind, Kind::Quiz(_)));

    // Type-specific properties
    match &o.kind {
        Kind::Text(t) => {
            write_prop_str(out, "htmlText", &t.html);
            let valign_str = match t.valign {
                VAlign::Top => "SCTextVAlignTop",
                VAlign::Middle => "SCTextVAlignMiddle",
                VAlign::Bottom => "SCTextVAlignBottom",
            };
            write_prop_str(out, "vAlign", valign_str);
            write_prop_real(out, "padding", t.padding);
            write_prop_real(out, "columnCount", t.columns as f32);
            write_prop_real(out, "columnSpacing", t.column_gap);
            write_prop_bool(out, "scrollable", t.scrollable);
            write_prop_bool(out, "selectable", t.selectable);
            if let Some(ff) = &t.font_family {
                write_prop_str(out, "boxFontFamily", ff);
            }
            if let Some(fs) = t.font_size {
                write_prop_real(out, "boxFontSize", fs);
            }
            if let Some(c) = t.color {
                write_prop_str(out, "boxTextColor", &color_to_pubcoder(c));
            }
            if let Some(lh) = t.line_height {
                write_prop_real(out, "lineHeight3", lh);
            }
            if let Some(ls) = t.letter_spacing {
                write_prop_real(out, "letterSpacing", ls);
            }
        }
        Kind::Shape(sh) => {
            if let Some(aid) = sh.pattern.as_deref().and_then(|p| catalog.id_of(p)) {
                write_prop_str(out, "patternImageFile", aid);
            }
        }
        Kind::Image(i) => {
            if let Some(aid) = catalog.id_of(&i.src) {
                write_prop_str(out, "image", aid);
            }
            write_prop_str(out, "autoCropMode", match i.fit { Fit::Cover => "fill", _ => "fit" });
            write_prop_bool(out, "isToMagnify", i.magnify);
        }
        Kind::PanZoom(pz) => {
            if let Some(aid) = catalog.id_of(&pz.src) {
                write_prop_str(out, "image", aid);
            }
            write_prop_bool(out, "enablePan", pz.pan);
            write_prop_bool(out, "enableZoom", pz.zoom);
        }
        Kind::Button(b) => {
            write_prop_str(out, "buttonTitle", &b.title);
            if let Some(ff) = &b.font_family {
                write_prop_str(out, "buttonTitleFontFamily", ff);
            }
            if let Some(fs) = b.font_size {
                write_prop_real(out, "buttonTitleFontSize", fs);
            }
            if let Some(c) = b.color {
                write_prop_str(out, "buttonTitleTextColor", &color_to_pubcoder(c));
            }
        }
        Kind::Gallery(g) => {
            write_prop_str(out, "title", &g.title);
            write_prop_bool(out, "showArrows", g.arrows);
            write_prop_bool(out, "showThumbnails", g.thumbnails);
            write_prop_bool(out, "showCaptions", g.captions);
            write_prop_bool(out, "showFullscreenControls", g.fullscreen);
            if let Some(c) = g.text_color {
                write_prop_str(out, "titleColor", &color_to_pubcoder(c));
            }
            if let Some(ff) = &g.font_family {
                write_prop_str(out, "captionFont", ff);
            }
            let mut item_ids = vec![];
            for _ in &g.items {
                *id_counter += 1;
                item_ids.push(id_counter.to_string());
            }
            write_prop_str(out, "imageGalleryItemArray", &item_ids.join(","));
            out.push_str("              </SCProperties>\n");
            out.push_str("              <contained-objects>\n");
            for (item_i, item) in g.items.iter().enumerate() {
                let it_id = &item_ids[item_i];
                out.push_str(&format!("                <SCImageGalleryItem objectID=\"{it_id}\">\n"));
                out.push_str("                  <SCProperties>\n");
                if let Some(aid) = catalog.id_of(&item.src) {
                    write_prop_str(out, "image", aid);
                }
                write_prop_str(out, "caption", &item.caption);
                out.push_str("                  </SCProperties>\n");
                out.push_str("                </SCImageGalleryItem>\n");
            }
            out.push_str("              </contained-objects>\n");
        }
        Kind::Quiz(q) => {
            write_prop_str(out, "QuizMultiTitle", &q.title);
            write_prop_str(out, "quizLayout", match q.layout { QuizLayout::Paged => "paged", QuizLayout::Scroll => "scroll" });
            write_prop_bool(out, "quizShowMissedAnswers", q.show_missed);
            write_prop_bool(out, "quizEnableReset", q.allow_reset);
            if let Some(c) = q.text_color {
                write_prop_str(out, "quizTextColor", &color_to_pubcoder(c));
            }
            if let Some(ff) = &q.font_family {
                write_prop_str(out, "QuizFontFamily", ff);
            }
            if let Some(fs) = q.font_size {
                write_prop_real(out, "QuizFontSize", fs);
            }
            let mut q_ids = vec![];
            for _ in &q.questions {
                *id_counter += 1;
                q_ids.push(id_counter.to_string());
            }
            write_prop_str(out, "quizQuestionsArray", &q_ids.join(","));
            out.push_str("              </SCProperties>\n");
            out.push_str("              <contained-objects>\n");
            for (qi, quest) in q.questions.iter().enumerate() {
                let qid = &q_ids[qi];
                out.push_str(&format!("                <SCQuizQuestion objectID=\"{qid}\">\n"));
                out.push_str("                  <SCProperties>\n");
                write_prop_str(out, "quizQuestionText", &quest.text);
                let mut a_ids = vec![];
                for _ in &quest.answers {
                    *id_counter += 1;
                    a_ids.push(id_counter.to_string());
                }
                write_prop_str(out, "quizAnswersArray", &a_ids.join(","));
                out.push_str("                  </SCProperties>\n");
                out.push_str("                  <contained-objects>\n");
                for (ai, ans) in quest.answers.iter().enumerate() {
                    let aid = &a_ids[ai];
                    out.push_str(&format!("                    <SCQuizAnswer objectID=\"{aid}\">\n"));
                    out.push_str("                      <SCProperties>\n");
                    write_prop_str(out, "QuizQuestionAnswerText", &ans.text);
                    write_prop_bool(out, "QuizQuestionAnswerIsCorrect", ans.correct);
                    out.push_str("                      </SCProperties>\n");
                    out.push_str("                    </SCQuizAnswer>\n");
                }
                out.push_str("                  </contained-objects>\n");
                out.push_str("                </SCQuizQuestion>\n");
            }
            out.push_str("              </contained-objects>\n");
        }
        Kind::Media(m) => {
            if let Some(aid) = catalog.id_of(&m.src) {
                write_prop_str(out, "movie", aid);
            }
            write_prop_bool(out, "showMovieControls", m.controls);
            write_prop_bool(out, "autoplay", m.autoplay);
            write_prop_bool(out, "loop", m.looping);
            write_prop_bool(out, "muted", m.muted);
            if let Some(p) = &m.poster {
                if let Some(aid) = catalog.id_of(p) {
                    write_prop_str(out, "moviePosterImage", aid);
                }
            }
        }
        Kind::Html(h) => {
            write_prop_str(out, "source", &h.html);
            write_prop_bool(out, "scrollable", h.scrollable);
        }
        _ => {}
    }

    if !matches!(o.kind, Kind::Gallery(_) | Kind::Quiz(_)) {
        out.push_str("              </SCProperties>\n");
    }

    // Bindings / Actions
    if !o.bindings.is_empty() {
        out.push_str("              <action-lists>\n");
        for b in &o.bindings {
            *id_counter += 1;
            let al_id = id_counter.to_string();
            let handler = match b.on {
                Trigger::Tap => "onTap",
                Trigger::Load => "onLoad",
            };
            out.push_str(&format!("                  <SCActionList objectID=\"{al_id}\" handlerName=\"{handler}\">\n"));
            out.push_str("                    <SCProperties>\n");
            let mut action_ids = vec![];
            for _ in &b.actions {
                *id_counter += 1;
                action_ids.push(id_counter.to_string());
            }
            write_prop_str(out, "actionsArray", &action_ids.join(","));
            out.push_str("                    </SCProperties>\n");
            out.push_str("                    <contained-objects>\n");
            for (ai, action) in b.actions.iter().enumerate() {
                let act_id = &action_ids[ai];
                match action {
                    Action::Show { targets, effect } => {
                        for t in targets {
                            match t {
                                Target::Tag(tag) => {
                                    write_script_action(out, act_id, &format!("$(\".{tag}\").css(\"display\",\"block\");"));
                                }
                                _ => {
                                    out.push_str(&format!("                      <SCActionShow objectID=\"{act_id}\">\n"));
                                    out.push_str("                        <SCProperties>\n");
                                    write_target_prop(out, t, ids);
                                    write_prop_str(out, "animationType", &format!("{:?}", effect.kind));
                                    write_prop_real(out, "effectDuration", effect.duration_ms as f32 / 1000.0);
                                    out.push_str("                        </SCProperties>\n");
                                    out.push_str("                      </SCActionShow>\n");
                                }
                            }
                        }
                    }
                    Action::Hide { targets, effect } => {
                        for t in targets {
                            match t {
                                Target::Tag(tag) => {
                                    write_script_action(out, act_id, &format!("$(\".{tag}\").css(\"display\",\"none\");"));
                                }
                                _ => {
                                    out.push_str(&format!("                      <SCActionHide objectID=\"{act_id}\">\n"));
                                    out.push_str("                        <SCProperties>\n");
                                    write_target_prop(out, t, ids);
                                    write_prop_str(out, "animationType", &format!("{:?}", effect.kind));
                                    write_prop_real(out, "effectDuration", effect.duration_ms as f32 / 1000.0);
                                    out.push_str("                        </SCProperties>\n");
                                    out.push_str("                      </SCActionHide>\n");
                                }
                            }
                        }
                    }
                    Action::Toggle { targets, effect } => {
                        for t in targets {
                            out.push_str(&format!("                      <SCActionToggleVisibility objectID=\"{act_id}\">\n"));
                            out.push_str("                        <SCProperties>\n");
                            write_target_prop(out, t, ids);
                            write_prop_str(out, "showAnimationType", &format!("{:?}", effect.kind));
                            write_prop_real(out, "showEffectDuration", effect.duration_ms as f32 / 1000.0);
                            out.push_str("                        </SCProperties>\n");
                            out.push_str("                      </SCActionToggleVisibility>\n");
                        }
                    }
                    Action::GoToPage { page } => {
                        let num = ids.pages.get(page).cloned().unwrap_or_else(|| page.chars().filter(|c| c.is_ascii_digit()).collect());
                        out.push_str(&format!("                      <SCActionGotoPage objectID=\"{act_id}\">\n"));
                        out.push_str("                        <SCProperties>\n");
                        write_prop_str(out, "targetPage", &num);
                        out.push_str("                        </SCProperties>\n");
                        out.push_str("                      </SCActionGotoPage>\n");
                    }
                    Action::OpenUrl { url } => {
                        write_script_action(out, act_id, &format!("window.open('{url}', '_blank');"));
                    }
                    Action::Script { code } => {
                        write_script_action(out, act_id, code);
                    }
                    _ => {}
                }
            }
            out.push_str("                    </contained-objects>\n");
            out.push_str("                  </SCActionList>\n");
        }
        out.push_str("              </action-lists>\n");
    }

    out.push_str(&format!("            </{tag}>\n"));
}

fn write_target_prop(out: &mut String, t: &Target, ids: &Numbering) {
    match t {
        Target::This => write_prop_str(out, "actionTarget", "self"),
        Target::Object(id) => {
            // An object the book does not have (already a validation error) keeps whatever number it had.
            let num = ids.objects.get(id).cloned().unwrap_or_else(|| id.chars().filter(|c| c.is_ascii_digit()).collect());
            write_prop_str(out, "actionTarget", if num.is_empty() { id } else { &num });
        }
        Target::Tag(tag) => write_prop_str(out, "actionTarget", tag),
    }
}

fn write_script_action(out: &mut String, act_id: &str, code: &str) {
    out.push_str(&format!("                      <SCActionRunJavaScript objectID=\"{act_id}\">\n"));
    out.push_str("                        <SCProperties>\n");
    write_prop_str(out, "code", code);
    out.push_str("                        </SCProperties>\n");
    out.push_str("                      </SCActionRunJavaScript>\n");
}
