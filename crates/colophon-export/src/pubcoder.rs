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
use std::collections::HashMap;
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

struct AssetCatalog {
    /// maps relative asset path (e.g. "images/cover.png") to (numeric_id_str, target_zip_path)
    entries: HashMap<String, (String, String)>,
}

impl AssetCatalog {
    fn build(book: &Book, assets_dir: &Path) -> Self {
        let mut entries = HashMap::new();
        let mut next_id = 1usize;

        let mut record = |src: &str| {
            let clean = src.trim().trim_start_matches('/').to_string();
            if clean.is_empty() || entries.contains_key(&clean) {
                return;
            }
            let id = next_id.to_string();
            next_id += 1;
            let kind = colophon_core::assets::kind_of(&clean);
            let subfolder = match kind {
                AssetKind::Image => "images",
                AssetKind::Audio => "audio",
                AssetKind::Video => "video",
                AssetKind::Font => "fonts",
                AssetKind::Other => "other",
            };
            let file_name = Path::new(&clean).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| format!("asset_{id}"));
            let target_path = format!("Resources/{subfolder}/{file_name}");
            entries.insert(clean, (id, target_path));
        };

        // Scan all object assets
        let mut scan_obj = |o: &Object| match &o.kind {
            Kind::Image(i) => record(&i.src),
            Kind::PanZoom(p) => record(&p.src),
            Kind::Shape(s) => {
                if let Some(p) = &s.pattern {
                    record(p);
                }
            }
            Kind::Gallery(g) => {
                for item in &g.items {
                    record(&item.src);
                }
            }
            Kind::Media(m) => {
                record(&m.src);
                if let Some(p) = &m.poster {
                    record(p);
                }
            }
            _ => {}
        };

        for m in &book.masters {
            colophon_core::walk_all(&m.below, &mut scan_obj);
            colophon_core::walk_all(&m.above, &mut scan_obj);
        }
        for p in &book.pages {
            colophon_core::walk_all(&p.objects, &mut scan_obj);
        }

        // Also check any files directly on disk in assets_dir
        if let Ok(dir_entries) = fs::read_dir(assets_dir) {
            for entry in dir_entries.flatten() {
                if let Ok(ft) = entry.file_type() {
                    if ft.is_file() {
                        let name = entry.file_name().to_string_lossy().to_string();
                        record(&name);
                    }
                }
            }
        }

        Self { entries }
    }

    fn id_of(&self, src: &str) -> Option<&str> {
        let clean = src.trim().trim_start_matches('/');
        self.entries.get(clean).map(|(id, _)| id.as_str())
    }

    fn create_sqlite(&self) -> Result<Vec<u8>> {
        let temp = tempfile::NamedTempFile::new().map_err(|e| Error::Io { path: PathBuf::from("temp.sqlite"), source: e })?;
        {
            let conn = Connection::open(temp.path())?;
            conn.execute(
                "CREATE TABLE asset (
                    assetid TEXT PRIMARY KEY,
                    name TEXT,
                    category TEXT,
                    path TEXT,
                    includeInPackage INTEGER
                )",
                [],
            )?;

            for (src, (id, path)) in &self.entries {
                let name = Path::new(src).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| src.clone());
                let kind = colophon_core::assets::kind_of(src);
                let category = match kind {
                    AssetKind::Image => "image",
                    AssetKind::Audio => "audio",
                    AssetKind::Video => "video",
                    AssetKind::Font => "font",
                    AssetKind::Other => "document",
                };
                conn.execute(
                    "INSERT INTO asset (assetid, name, category, path, includeInPackage) VALUES (?1, ?2, ?3, ?4, 1)",
                    [id, &name, category, path],
                )?;
            }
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
    let sqlite_bytes = catalog.create_sqlite()?;
    zip.start_file("Contents/assets.sqlite", options)?;
    zip.write_all(&sqlite_bytes).map_err(io_err(dest))?;

    // 3. Copy asset files into zip
    for (src, (_, target_path)) in &catalog.entries {
        let disk_path = assets_dir.join(src);
        if disk_path.is_file() {
            if let Ok(data) = fs::read(&disk_path) {
                zip.start_file(format!("Contents/{target_path}"), options)?;
                let _ = zip.write_all(&data);
            }
        }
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
    out.push_str("  </SCProperties>\n");

    // Overlay pages (masters)
    out.push_str("  <overlayPages>\n");
    let mut id_counter = 1000usize;
    for (i, master) in book.masters.iter().enumerate() {
        let m_id = (i + 1).to_string();
        out.push_str(&format!("    <SCOverlayPage objectID=\"{m_id}\">\n"));
        out.push_str(&format!("      <properties><label>{}</label></properties>\n", escape_xml(&master.name)));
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
        let mut idx = 0;
        for o in master.below.iter().chain(master.above.iter()) {
            write_object(&mut out, o, &obj_ids[idx], catalog, &mut id_counter);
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

        let mut obj_ids = vec![];
        for _ in &page.objects {
            id_counter += 1;
            obj_ids.push(id_counter.to_string());
        }
        write_prop_str(&mut out, "objectsArray", &obj_ids.join(","));
        out.push_str("      </SCProperties>\n");

        out.push_str("      <objects>\n");
        for (oi, o) in page.objects.iter().enumerate() {
            write_object(&mut out, o, &obj_ids[oi], catalog, &mut id_counter);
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

fn write_object(out: &mut String, o: &Object, id_str: &str, catalog: &AssetCatalog, id_counter: &mut usize) {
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
    write_prop_real(out, "rotationAngle", o.rotation);
    write_prop_real(out, "opacity", o.opacity);
    write_prop_bool(out, "isHidden", o.hidden);
    write_prop_bool(out, "isLocked", o.locked);

    if let Some(fill) = o.appearance.fill {
        write_prop_str(out, "backgroundColor", &color_to_pubcoder(fill));
    }
    if let Some(border) = &o.appearance.border {
        write_prop_real(out, "borderWidth", border.width);
        write_prop_str(out, "borderColor", &color_to_pubcoder(border.color));
    }
    if o.appearance.radius > 0.0 {
        write_prop_real(out, "borderRadius", o.appearance.radius);
    }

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
                                    write_target_prop(out, t);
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
                                    write_target_prop(out, t);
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
                            write_target_prop(out, t);
                            write_prop_str(out, "showAnimationType", &format!("{:?}", effect.kind));
                            write_prop_real(out, "showEffectDuration", effect.duration_ms as f32 / 1000.0);
                            out.push_str("                        </SCProperties>\n");
                            out.push_str("                      </SCActionToggleVisibility>\n");
                        }
                    }
                    Action::GoToPage { page } => {
                        let num: String = page.chars().filter(|c| c.is_ascii_digit()).collect();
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

fn write_target_prop(out: &mut String, t: &Target) {
    match t {
        Target::This => write_prop_str(out, "actionTarget", "self"),
        Target::Object(id) => {
            let num: String = id.chars().filter(|c| c.is_ascii_digit()).collect();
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
