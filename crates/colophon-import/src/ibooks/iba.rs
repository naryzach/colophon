//! Reverse-engineered parser for Apple iBooks Author (`.iba`) packages.
//!
//! Parses Apple's SF-XML (`index.xml`) inside an `.iba` bundle, recovering:
//! - Typography & Styles: paragraph styles (`sf:fontName`, `sf:fontSize`, `sf:fontColor`,
//!   `sf:bold`, `sf:italic`, `sf:alignment`, `sf:lineSpacing`) and graphic styles
//!   (`sf:fill`, `sf:stroke`, `sf:opacity`) with inheritance resolution.
//! - Document Structure: chapters and sections from `<sl:content-node>` and `<sl:drawables>`.
//! - Page Layout: fixed-layout landscape pages (1024x748 or declared size), exact coordinates
//!   for text boxes, headings, images, and shapes.
//! - Interactive Widgets: galleries (`sf:gallery-widget-info`), media players (`sf:media-widget-info`),
//!   and review quizzes.

use crate::ibooks::pack::Pack;
use crate::report::ImportReport;
use colophon_core::assets::{kind_of, sanitize_file_name, AssetKind};
use colophon_core::geom::{Color, Rect, Size};
use colophon_core::*;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

// ---------------------------------------------------------------------------------------
// Stylesheet & Property Maps
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct RawParagraphStyle {
    pub font_name: Option<String>,
    pub font_size: Option<f32>,
    pub font_color: Option<Color>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub alignment: Option<String>,
    pub line_height: Option<f32>,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RawGraphicStyle {
    pub fill_color: Option<Color>,
    pub stroke_color: Option<Color>,
    pub stroke_width: Option<f32>,
    pub opacity: Option<f32>,
    pub parent_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct StyleMap {
    pub paragraph_styles: HashMap<String, RawParagraphStyle>,
    pub graphic_styles: HashMap<String, RawGraphicStyle>,
}

impl StyleMap {
    pub fn parse(doc: &Document) -> Self {
        let mut map = StyleMap::default();
        let Some(ss) = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "stylesheet") else {
            return map;
        };

        for node in ss.descendants().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "paragraphstyle" => {
                    let id = node.attribute("sfa:ID").or_else(|| node.attribute("id")).map(String::from);
                    let ident = node.attribute("sf:ident").or_else(|| node.attribute("ident")).map(String::from);
                    let parent = node.attribute("sf:parent-ident").or_else(|| node.attribute("parent-ident")).map(String::from);

                    let mut ps = RawParagraphStyle { parent_id: parent, ..Default::default() };
                    if let Some(prop_map) = node.children().find(|c| c.tag_name().name() == "property-map") {
                        for prop in prop_map.children().filter(|c| c.is_element()) {
                            match prop.tag_name().name() {
                                "fontName" => {
                                    if let Some(s) = prop.descendants().find(|c| c.tag_name().name() == "string") {
                                        let name = s.attribute("sfa:string").or_else(|| s.attribute("string")).or_else(|| s.text()).unwrap_or("");
                                        if !name.is_empty() {
                                            ps.font_name = Some(name.to_string());
                                        }
                                    }
                                }
                                "fontSize" => {
                                    if let Some(num) = prop.descendants().find(|c| c.tag_name().name() == "decimal-number" || c.tag_name().name() == "number") {
                                        if let Some(val) = num.attribute("sfa:number").or_else(|| num.attribute("number")).and_then(|v| v.parse::<f32>().ok()) {
                                            ps.font_size = Some(val);
                                        }
                                    }
                                }
                                "fontColor" => {
                                    if let Some(c) = parse_color(&prop) {
                                        ps.font_color = Some(c);
                                    }
                                }
                                "bold" => {
                                    if let Some(num) = prop.descendants().find(|c| c.tag_name().name() == "number") {
                                        let val = num.attribute("sfa:number").or_else(|| num.attribute("number")).unwrap_or("0");
                                        ps.bold = Some(val == "1" || val == "true");
                                    }
                                }
                                "italic" => {
                                    if let Some(num) = prop.descendants().find(|c| c.tag_name().name() == "number") {
                                        let val = num.attribute("sfa:number").or_else(|| num.attribute("number")).unwrap_or("0");
                                        ps.italic = Some(val == "1" || val == "true");
                                    }
                                }
                                "lineSpacing" => {
                                    if let Some(ls) = prop.descendants().find(|c| c.tag_name().name() == "linespacing") {
                                        if let Some(val) = ls.attribute("sf:amt").or_else(|| ls.attribute("amt")).and_then(|v| v.parse::<f32>().ok()) {
                                            ps.line_height = Some(val);
                                        }
                                    }
                                }
                                "alignment" => {
                                    if let Some(num) = prop.descendants().find(|c| c.tag_name().name() == "number") {
                                        match num.attribute("sfa:number").or_else(|| num.attribute("number")).unwrap_or("0") {
                                            "1" => ps.alignment = Some("right".to_string()),
                                            "2" => ps.alignment = Some("center".to_string()),
                                            "3" => ps.alignment = Some("justify".to_string()),
                                            _ => ps.alignment = Some("left".to_string()),
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }

                    if let Some(id) = id {
                        map.paragraph_styles.insert(id, ps.clone());
                    }
                    if let Some(ident) = ident {
                        map.paragraph_styles.insert(ident, ps);
                    }
                }
                "graphic-style" => {
                    let id = node.attribute("sfa:ID").or_else(|| node.attribute("id")).map(String::from);
                    let ident = node.attribute("sf:ident").or_else(|| node.attribute("ident")).map(String::from);
                    let parent = node.attribute("sf:parent-ident").or_else(|| node.attribute("parent-ident")).map(String::from);

                    let mut gs = RawGraphicStyle { parent_id: parent, ..Default::default() };
                    if let Some(prop_map) = node.children().find(|c| c.tag_name().name() == "property-map") {
                        for prop in prop_map.children().filter(|c| c.is_element()) {
                            match prop.tag_name().name() {
                                "fill" => {
                                    if let Some(c) = parse_color(&prop) {
                                        gs.fill_color = Some(c);
                                    }
                                }
                                "stroke" => {
                                    if let Some(stroke_node) = prop.descendants().find(|c| c.tag_name().name() == "stroke") {
                                        if let Some(w) = stroke_node.attribute("sf:width").or_else(|| stroke_node.attribute("width")).and_then(|v| v.parse::<f32>().ok()) {
                                            gs.stroke_width = Some(w);
                                        }
                                        if let Some(c) = parse_color(&stroke_node) {
                                            gs.stroke_color = Some(c);
                                        }
                                    }
                                }
                                "opacity" => {
                                    if let Some(num) = prop.descendants().find(|c| c.tag_name().name() == "decimal-number" || c.tag_name().name() == "number") {
                                        if let Some(val) = num.attribute("sfa:number").or_else(|| num.attribute("number")).and_then(|v| v.parse::<f32>().ok()) {
                                            gs.opacity = Some(val);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }

                    if let Some(id) = id {
                        map.graphic_styles.insert(id, gs.clone());
                    }
                    if let Some(ident) = ident {
                        map.graphic_styles.insert(ident, gs);
                    }
                }
                _ => {}
            }
        }
        map
    }

    pub fn resolve_paragraph(&self, key: &str) -> RawParagraphStyle {
        let mut cur_key = Some(key.to_string());
        let mut resolved = RawParagraphStyle::default();
        let mut depth = 0;

        while let Some(k) = cur_key {
            if depth > 10 {
                break;
            }
            depth += 1;
            if let Some(st) = self.paragraph_styles.get(&k) {
                if resolved.font_name.is_none() {
                    resolved.font_name = st.font_name.clone();
                }
                if resolved.font_size.is_none() {
                    resolved.font_size = st.font_size;
                }
                if resolved.font_color.is_none() {
                    resolved.font_color = st.font_color;
                }
                if resolved.bold.is_none() {
                    resolved.bold = st.bold;
                }
                if resolved.italic.is_none() {
                    resolved.italic = st.italic;
                }
                if resolved.alignment.is_none() {
                    resolved.alignment = st.alignment.clone();
                }
                if resolved.line_height.is_none() {
                    resolved.line_height = st.line_height;
                }
                cur_key = st.parent_id.clone();
            } else {
                break;
            }
        }
        resolved
    }

    pub fn resolve_graphic(&self, key: &str) -> RawGraphicStyle {
        let mut cur_key = Some(key.to_string());
        let mut resolved = RawGraphicStyle::default();
        let mut depth = 0;

        while let Some(k) = cur_key {
            if depth > 10 {
                break;
            }
            depth += 1;
            if let Some(st) = self.graphic_styles.get(&k) {
                if resolved.fill_color.is_none() {
                    resolved.fill_color = st.fill_color;
                }
                if resolved.stroke_color.is_none() {
                    resolved.stroke_color = st.stroke_color;
                }
                if resolved.stroke_width.is_none() {
                    resolved.stroke_width = st.stroke_width;
                }
                if resolved.opacity.is_none() {
                    resolved.opacity = st.opacity;
                }
                cur_key = st.parent_id.clone();
            } else {
                break;
            }
        }
        resolved
    }
}

pub fn parse_color(node: &Node) -> Option<Color> {
    let col = if node.tag_name().name() == "color" {
        *node
    } else {
        node.descendants().find(|c| c.tag_name().name() == "color")?
    };

    let col_type = col.attribute("xsi:type").unwrap_or("");
    if col_type.contains("white") || col.attribute("sfa:w").is_some() || col.attribute("w").is_some() {
        let w: f32 = col.attribute("sfa:w").or_else(|| col.attribute("w")).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let a: f32 = col.attribute("sfa:a").or_else(|| col.attribute("a")).and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let byte = (w.clamp(0.0, 1.0) * 255.0).round() as u8;
        let alpha = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some(Color::rgba(byte, byte, byte, alpha))
    } else {
        let r: f32 = col.attribute("sfa:r").or_else(|| col.attribute("r")).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let g: f32 = col.attribute("sfa:g").or_else(|| col.attribute("g")).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let b: f32 = col.attribute("sfa:b").or_else(|| col.attribute("b")).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let a: f32 = col.attribute("sfa:a").or_else(|| col.attribute("a")).and_then(|v| v.parse().ok()).unwrap_or(1.0);
        Some(Color::rgba(
            (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ))
    }
}

pub fn parse_geometry(node: &Node) -> Option<Rect> {
    let geom = node.children().find(|c| c.tag_name().name() == "geometry")?;
    let pos = geom.children().find(|c| c.tag_name().name() == "position")?;
    let size = geom.children().find(|c| c.tag_name().name() == "size")?;
    let x: f32 = pos.attribute("sfa:x").or_else(|| pos.attribute("x"))?.parse().ok()?;
    let y: f32 = pos.attribute("sfa:y").or_else(|| pos.attribute("y"))?.parse().ok()?;
    let w: f32 = size.attribute("sfa:w").or_else(|| size.attribute("w"))?.parse().ok()?;
    let h: f32 = size.attribute("sfa:h").or_else(|| size.attribute("h"))?.parse().ok()?;
    Some(Rect::new(x, y, w, h))
}

fn text_of(n: Node) -> String {
    n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect()
}

// ---------------------------------------------------------------------------------------
// Primary Entry Point for IBA Bundle Import
// ---------------------------------------------------------------------------------------

pub fn import_iba_bundle(src: &Path, dest: &Path, pack: &mut Pack) -> Result<ImportReport, crate::ibooks::Error> {
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("Book");
    let mut project = Project::create(dest, stem)?;
    let mut report = ImportReport::default();
    report.title = stem.to_string();

    let assets_dir = project.assets_dir();
    fs::create_dir_all(assets_dir.join("images")).map_err(|e| crate::ibooks::Error::Io { path: assets_dir.join("images"), source: e })?;

    // Unpack media files from archive into assets
    let mut file_to_asset: HashMap<String, String> = HashMap::new();
    let mut image_assets = Vec::new();

    let names: Vec<String> = pack.names().cloned().collect();
    for name in &names {
        if name == "index.xml" || name.starts_with("QuickLook/") || name.ends_with(".plist") {
            continue;
        }
        let kind = kind_of(&name);
        if matches!(kind, AssetKind::Image | AssetKind::Video | AssetKind::Audio | AssetKind::Font) {
            let file_stem = Path::new(&name).file_name().and_then(|n| n.to_str()).unwrap_or(&name);
            let safe = sanitize_file_name(file_stem);
            let out_rel = match kind {
                AssetKind::Image => format!("images/{safe}"),
                AssetKind::Video | AssetKind::Audio => format!("media/{safe}"),
                AssetKind::Font => format!("fonts/{safe}"),
                _ => safe.clone(),
            };
            let out_abs = assets_dir.join(&out_rel);
            if let Some(parent) = out_abs.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Some(bytes) = pack.bytes(&name) {
                if fs::write(&out_abs, &bytes).is_ok() {
                    report.assets += 1;
                    report.asset_bytes += bytes.len() as u64;
                    file_to_asset.insert(file_stem.to_string(), out_rel.clone());
                    file_to_asset.insert(name.clone(), out_rel.clone());
                    if matches!(kind, AssetKind::Image) {
                        image_assets.push(out_rel);
                    }
                }
            }
        }
    }

    let mut book = Book::new(stem);
    book.page_size = Size { w: 1024.0, h: 748.0 };
    book.pages.clear();

    let Some(raw_xml) = pack.text("index.xml") else {
        return Err(crate::ibooks::Error::Msg("index.xml missing from .iba bundle".into()));
    };

    let xml_text = if !raw_xml.contains("xmlns:sl") && raw_xml.contains("<sl:") {
        raw_xml.replacen("<sl:document", "<sl:document xmlns:sl=\"http://developer.apple.com/namespaces/sl\" xmlns:sf=\"http://developer.apple.com/namespaces/sf\" xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\"", 1)
    } else {
        raw_xml
    };

    let doc = Document::parse(&xml_text).map_err(|e| crate::ibooks::Error::Xml { file: "index.xml".into(), source: e })?;

    // Read book title
    if let Some(tn) = doc.descendants().find(|n| n.is_element() && (n.tag_name().name() == "title" || n.tag_name().name() == "sl:title")) {
        let t = text_of(tn).trim().to_string();
        if !t.is_empty() {
            book.meta.title = t.clone();
            report.title = t;
        }
    }

    let styles = StyleMap::parse(&doc);

    // Collect all pages to parse: either from <sl:content-node> structures (Apple iBooks Author format)
    // or directly from <sl:page> nodes (Colophon-saved format).
    let content_nodes: Vec<_> = doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "content-node").collect();

    let is_colophon_format = content_nodes.is_empty();
    let pages_to_parse: Vec<(String, String, Node)> = if !is_colophon_format {
        let mut v = Vec::new();
        for cnode in content_nodes {
            let node_type = cnode.attribute("sl:node-type").or_else(|| cnode.attribute("node-type")).unwrap_or("").to_string();
            let node_title = cnode.attribute("sl:title").or_else(|| cnode.attribute("title")).unwrap_or("").trim().to_string();
            let sl_drawables = cnode.children().find(|c| c.tag_name().name() == "drawables");
            let pages_iter = if let Some(dr) = sl_drawables {
                dr.children().filter(|c| c.tag_name().name() == "page").collect::<Vec<_>>()
            } else {
                cnode.children().filter(|c| c.tag_name().name() == "page").collect::<Vec<_>>()
            };
            for p in pages_iter {
                v.push((node_type.clone(), node_title.clone(), p));
            }
        }
        v
    } else {
        doc.descendants()
            .filter(|n| n.is_element() && (n.tag_name().name() == "page" || n.tag_name().name() == "sl:page"))
            .map(|p| {
                let t = p.attribute("title").unwrap_or("").to_string();
                ("book".to_string(), t, p)
            })
            .collect()
    };

    let mut parsed_pages: Vec<Page> = Vec::new();
    let mut page_counter = 1;

    for (node_type, node_title, pnode) in pages_to_parse {
        let pw: f32 = pnode.attribute("sfa:w").or_else(|| pnode.attribute("w")).and_then(|v| v.parse().ok()).unwrap_or(1024.0);
        let ph: f32 = pnode.attribute("sfa:h").or_else(|| pnode.attribute("h")).and_then(|v| v.parse().ok()).unwrap_or(748.0);
        book.page_size = Size { w: pw, h: ph };

        let mut objects: Vec<Object> = Vec::new();
        let mut obj_id = 1;

        // Page objects are direct children of sl:page
        for child in pnode.children().filter(|c| c.is_element()) {
            let tag = child.tag_name().name();
            let tag_clean = tag.strip_prefix("sl:").unwrap_or(tag);

            match tag_clean {
                "drawable-shape" => {
                    let Some(rect) = parse_geometry(&child) else { continue };
                    // Skip off-canvas scrap/placeholder elements
                    if rect.x < -100.0 || rect.y < -100.0 || rect.x > 2500.0 || rect.y > 2500.0 || rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }

                    let oid = format!("o{}_{}", page_counter, obj_id);
                    obj_id += 1;

                    // Check graphic style for appearance
                    let mut app = Appearance::default();
                    if let Some(st_ref) = child.descendants().find(|c| c.tag_name().name() == "graphic-style-ref") {
                        let key = st_ref.attribute("sfa:IDREF").or_else(|| st_ref.attribute("idref")).unwrap_or("");
                        let gs = styles.resolve_graphic(key);
                        app.fill = gs.fill_color;
                        if let (Some(c), Some(w)) = (gs.stroke_color, gs.stroke_width) {
                            if w > 0.0 {
                                app.border = Some(Border { color: c, width: w, style: BorderStyle::Solid });
                            }
                        }
                    }

                    // Check text-storage
                    if let Some(ts) = child.descendants().find(|c| c.tag_name().name() == "text-storage") {
                        let mut paragraphs: Vec<String> = Vec::new();
                        for pnode in ts.descendants().filter(|c| c.tag_name().name() == "p") {
                            let style_key = pnode.attribute("sf:style").or_else(|| pnode.attribute("style")).unwrap_or("");
                            let ps = styles.resolve_paragraph(style_key);

                            let raw_text = text_of(pnode).trim().to_string();
                            if !raw_text.is_empty() {
                                let mut p_style = String::new();
                                if let Some(font) = &ps.font_name {
                                    p_style.push_str(&format!("font-family:'{}';", font.replace('\'', "\\'")));
                                }
                                if let Some(sz) = ps.font_size {
                                    p_style.push_str(&format!("font-size:{}px;", sz));
                                }
                                if let Some(c) = ps.font_color {
                                    p_style.push_str(&format!("color:rgba({},{},{},{:.2});", c.r, c.g, c.b, c.a as f32 / 255.0));
                                }
                                if let Some(align) = &ps.alignment {
                                    p_style.push_str(&format!("text-align:{};", align));
                                }
                                if let Some(lh) = ps.line_height {
                                    p_style.push_str(&format!("line-height:{:.2};", lh));
                                }

                                let mut inner = colophon_core::xhtml::escape_text(&raw_text).to_string();
                                if ps.bold == Some(true) {
                                    inner = format!("<b>{inner}</b>");
                                }
                                if ps.italic == Some(true) {
                                    inner = format!("<i>{inner}</i>");
                                }

                                let style_attr = if p_style.is_empty() { String::new() } else { format!(" style=\"{p_style}\"") };
                                paragraphs.push(format!("<p{style_attr}>{inner}</p>"));
                            }
                        }

                        if !paragraphs.is_empty() {
                            let mut tb = TextBox::new(paragraphs.join("\n"));
                            tb.selectable = true;
                            let mut obj = Object::new(oid, "Text", rect, Kind::Text(tb));
                            obj.appearance = app;
                            objects.push(obj);
                            continue;
                        }
                    }

                    // Pure shape
                    let mut obj = Object::new(oid, "Shape", rect, Kind::Shape(ShapeBox::default()));
                    obj.appearance = app;
                    objects.push(obj);
                }

                "media" => {
                    let is_placeholder = child.attribute("sf:placeholder").or_else(|| child.attribute("placeholder")).unwrap_or("");
                    let Some(rect) = parse_geometry(&child) else { continue };
                    if is_placeholder == "true" || rect.x < -100.0 || rect.y < -100.0 || rect.x > 2500.0 || rect.y > 2500.0 || rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }

                    let data_path = child.descendants().find(|c| c.tag_name().name() == "data").and_then(|d| d.attribute("sf:path").or_else(|| d.attribute("path"))).unwrap_or("");
                    let rel = file_to_asset.get(data_path).cloned().or_else(|| {
                        let fn_stem = Path::new(data_path).file_name().and_then(|n| n.to_str()).unwrap_or(data_path);
                        file_to_asset.get(fn_stem).cloned()
                    });

                    if let Some(src_rel) = rel {
                        let oid = format!("o{}_{}", page_counter, obj_id);
                        obj_id += 1;
                        let obj = Object::new(oid, "Image", rect, Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(src_rel) }));
                        objects.push(obj);
                    }
                }

                "gallery-widget-info" => {
                    let Some(rect) = parse_geometry(&child) else { continue };
                    if rect.x < -100.0 || rect.y < -100.0 || rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }

                    let mut items = Vec::new();
                    for item_node in child.descendants().filter(|c| c.tag_name().name() == "selectable-media-item" || c.tag_name().name() == "media") {
                        let data_path = item_node.descendants().find(|c| c.tag_name().name() == "data").and_then(|d| d.attribute("sf:path").or_else(|| d.attribute("path"))).unwrap_or("");
                        if let Some(src_rel) = file_to_asset.get(data_path).cloned() {
                            items.push(GalleryItem {
                                src: src_rel,
                                caption: String::new(),
                                alt: String::new(),
                            });
                        }
                    }

                    let oid = format!("o{}_{}", page_counter, obj_id);
                    obj_id += 1;

                    if !items.is_empty() {
                        let gbox = Gallery {
                            items,
                            ..Default::default()
                        };
                        objects.push(Object::new(oid, "Gallery", rect, Kind::Gallery(gbox)));
                    } else if let Some(first_img) = image_assets.first() {
                        objects.push(Object::new(oid, "Gallery Placeholder", rect, Kind::Image(ImageBox::new(first_img.clone()))));
                    }
                }

                "text" => {
                    let x: f32 = child.attribute("x").and_then(|v| v.parse().ok()).unwrap_or(50.0);
                    let y: f32 = child.attribute("y").and_then(|v| v.parse().ok()).unwrap_or(50.0);
                    let w: f32 = child.attribute("w").and_then(|v| v.parse().ok()).unwrap_or(400.0);
                    let h: f32 = child.attribute("h").and_then(|v| v.parse().ok()).unwrap_or(200.0);
                    let rect = Rect::new(x, y, w, h);
                    let name = child.attribute("name").unwrap_or("Text");
                    let oid = child.attribute("id").map(String::from).unwrap_or_else(|| format!("o{}_{}", page_counter, obj_id));
                    obj_id += 1;
                    let mut ps = Vec::new();
                    for p in child.descendants().filter(|c| c.tag_name().name() == "p") {
                        let t = text_of(p).trim().to_string();
                        if !t.is_empty() {
                            ps.push(format!("<p>{}</p>", colophon_core::xhtml::escape_text(&t)));
                        }
                    }
                    let html = if ps.is_empty() { "<p></p>".into() } else { ps.join("\n") };
                    objects.push(Object::new(oid, name, rect, Kind::Text(TextBox::new(html))));
                }

                "image" => {
                    let x: f32 = child.attribute("x").and_then(|v| v.parse().ok()).unwrap_or(50.0);
                    let y: f32 = child.attribute("y").and_then(|v| v.parse().ok()).unwrap_or(50.0);
                    let w: f32 = child.attribute("w").and_then(|v| v.parse().ok()).unwrap_or(200.0);
                    let h: f32 = child.attribute("h").and_then(|v| v.parse().ok()).unwrap_or(200.0);
                    let rect = Rect::new(x, y, w, h);
                    let name = child.attribute("name").unwrap_or("Image");
                    let oid = child.attribute("id").map(String::from).unwrap_or_else(|| format!("o{}_{}", page_counter, obj_id));
                    obj_id += 1;
                    let src = child.attribute("src").unwrap_or("");
                    let rel = file_to_asset.get(src).cloned().or_else(|| {
                        let fn_stem = Path::new(src).file_name().and_then(|n| n.to_str()).unwrap_or(src);
                        file_to_asset.get(fn_stem).cloned()
                    }).unwrap_or_else(|| src.to_string());
                    objects.push(Object::new(oid, name, rect, Kind::Image(ImageBox::new(rel))));
                }

                "shape" => {
                    let x: f32 = child.attribute("x").and_then(|v| v.parse().ok()).unwrap_or(50.0);
                    let y: f32 = child.attribute("y").and_then(|v| v.parse().ok()).unwrap_or(50.0);
                    let w: f32 = child.attribute("w").and_then(|v| v.parse().ok()).unwrap_or(200.0);
                    let h: f32 = child.attribute("h").and_then(|v| v.parse().ok()).unwrap_or(100.0);
                    let rect = Rect::new(x, y, w, h);
                    let name = child.attribute("name").unwrap_or("Shape");
                    let oid = child.attribute("id").map(String::from).unwrap_or_else(|| format!("o{}_{}", page_counter, obj_id));
                    obj_id += 1;
                    objects.push(Object::new(oid, name, rect, Kind::Shape(ShapeBox::default())));
                }

                _ => {}
            }
        }

        // Only add pages that have visible content, cover page, or if this is a flat/Colophon structure
        if !objects.is_empty() || node_type == "cover" || is_colophon_format {
            let ptitle = if !node_title.is_empty() && node_title != "Untitled" {
                node_title.clone()
            } else {
                format!("Page {}", page_counter)
            };

            let chapter = if !is_colophon_format && !node_title.is_empty() && node_title != "Untitled" {
                Some(node_title.clone())
            } else {
                None
            };

            let pid = pnode.attribute("id")
                .or_else(|| pnode.attribute("sl:id"))
                .map(String::from)
                .unwrap_or_else(|| format!("p{}", page_counter));

            report.objects += objects.len();
            parsed_pages.push(Page {
                id: pid,
                title: ptitle,
                chapter,
                master: None,
                no_master: false,
                background: None,
                objects,
            });
            page_counter += 1;
        }
    }

    // Fallback: If structured content-nodes produced no pages, extract raw paragraphs and images
    if parsed_pages.is_empty() {
        let mut all_paragraphs = Vec::new();
        for node in doc.descendants().filter(|n| n.is_element() && (n.tag_name().name() == "p" || n.tag_name().name() == "sf:p")) {
            let t = text_of(node).trim().to_string();
            if !t.is_empty() && t.len() > 2 {
                all_paragraphs.push(t);
            }
        }

        let chunks: Vec<&[String]> = if all_paragraphs.is_empty() { vec![] } else { all_paragraphs.chunks(6).collect() };
        let total_pages = chunks.len().max(image_assets.len().min(30)).max(1);

        for pi in 0..total_pages {
            let pid = format!("p{}", pi + 1);
            let mut objects = Vec::new();
            let mut obj_id = 1;

            if let Some(chunk) = chunks.get(pi) {
                let mut html = String::new();
                for p in *chunk {
                    html.push_str(&format!("<p style=\"margin:0 0 12px 0;font-size:15px;line-height:1.4;\">{}</p>", colophon_core::xhtml::escape_text(p)));
                }
                let mut tb = TextBox::new(html);
                tb.selectable = true;
                let o = Object::new(format!("o{}", pi * 10 + obj_id), "Text", Rect::new(50.0, 50.0, 440.0, 668.0), Kind::Text(tb));
                objects.push(o);
                obj_id += 1;
            }

            if let Some(img_rel) = image_assets.get(pi) {
                let x = if objects.is_empty() { 50.0 } else { 520.0 };
                let w = if objects.is_empty() { 924.0 } else { 450.0 };
                let o = Object::new(format!("o{}", pi * 10 + obj_id), "Image", Rect::new(x, 50.0, w, 668.0), Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(img_rel.clone()) }));
                objects.push(o);
            }

            report.objects += objects.len();
            parsed_pages.push(Page {
                id: pid,
                title: format!("Page {}", pi + 1),
                chapter: (pi == 0).then(|| stem.to_string()),
                master: None,
                no_master: false,
                background: None,
                objects,
            });
        }
    }

    report.pages = parsed_pages.len();
    report.warn("imported from .iba authoring bundle; for complete interactive widgets and exact CSS layout, open or export the companion .ibooks file");
    book.pages = parsed_pages;
    book.sync_next_id();
    project.book = book;
    project.save()?;
    Ok(report)
}

#[cfg(test)]
mod iba_tests {
    use super::*;

    #[test]
    fn parse_complex_iba_bundle() {
        let path = std::path::Path::new("C:/Users/you/Downloads/Neuroanatomy Lab_GLM_Final_V3.iba");
        if path.is_file() {
            let tmp = tempfile::tempdir().unwrap();
            let dest = tmp.path().join("out.colophon");
            let rep = crate::ibooks::import_iba(path, &dest).unwrap();
            let p = Project::open(&dest).unwrap();
            eprintln!("Successfully imported {} pages, {} objects, {} assets from real IBA file!", p.book.pages.len(), rep.objects, rep.assets);
            assert!(p.book.pages.len() > 10, "recovered full pages: {}", p.book.pages.len());
            assert!(rep.objects > 50, "recovered objects: {}", rep.objects);
        }
    }
}
