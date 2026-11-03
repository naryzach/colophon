//! EPUB 3 (and EPUB 2) importer.
//!
//! Imports standard fixed-layout and reflowable EPUB packages into a Colophon project:
//! - Reads package metadata (title, author, language, description).
//! - Extracts images, media, and embedded fonts into the project assets folder.
//! - Extracts and merges book CSS stylesheets, rewriting asset paths.
//! - For fixed-layout books, resolves page viewports, backgrounds, and positioned objects.
//! - For reflowable books, converts each spine document into a formatted page.

use crate::report::ImportReport;
use colophon_core::assets::{kind_of, sanitize_file_name};
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("not an .epub file: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{file}: {source}")]
    Xml { file: String, source: roxmltree::Error },
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

struct ZipPack {
    zip: zip::ZipArchive<File>,
}

impl ZipPack {
    fn open(path: &Path) -> Result<Self> {
        let f = File::open(path).map_err(|e| Error::Io { path: path.to_path_buf(), source: e })?;
        let zip = zip::ZipArchive::new(f)?;
        Ok(Self { zip })
    }

    fn text(&mut self, name: &str) -> Option<String> {
        let mut entry = self.zip.by_name(name).ok()?;
        let mut s = String::new();
        entry.read_to_string(&mut s).ok()?;
        Some(s)
    }

    fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let mut entry = self.zip.by_name(name).ok()?;
        let mut b = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut b).ok()?;
        Some(b)
    }
}

pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    let mut pack = ZipPack::open(src)?;

    // 1. Find OPF package document
    let container = pack.text("META-INF/container.xml")
        .ok_or_else(|| Error::Msg("META-INF/container.xml is missing; not a valid EPUB".into()))?;
    let opf_path = {
        let doc = Document::parse_with_options(&container, ParsingOptions { allow_dtd: true, ..Default::default() })
            .map_err(|source| Error::Xml { file: "container.xml".into(), source })?;
        doc.descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "rootfile")
            .and_then(|n| n.attribute("full-path").map(String::from))
            .ok_or_else(|| Error::Msg("container.xml names no rootfile package document".into()))?
    };

    let opf_base = opf_path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let opf_text = pack.text(&opf_path)
        .ok_or_else(|| Error::Msg(format!("package document {opf_path} not found")))?;
    let opf_doc = Document::parse_with_options(&opf_text, ParsingOptions { allow_dtd: true, ..Default::default() })
        .map_err(|source| Error::Xml { file: opf_path.clone(), source })?;

    // 2. Metadata
    let meta_node = opf_doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "metadata");
    let mut title = String::from("Untitled Book");
    let mut authors = Vec::new();
    let mut language = String::from("en");
    let mut description = String::new();
    let mut publisher = String::new();
    let mut rights = String::new();
    let mut is_fixed_layout = false;

    if let Some(m) = meta_node {
        for c in m.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "title" if !c.text().unwrap_or("").trim().is_empty() => {
                    title = c.text().unwrap_or("").trim().to_string();
                }
                "creator" if !c.text().unwrap_or("").trim().is_empty() => {
                    authors.push(c.text().unwrap_or("").trim().to_string());
                }
                "language" if !c.text().unwrap_or("").trim().is_empty() => {
                    language = c.text().unwrap_or("").trim().to_string();
                }
                "description" if !c.text().unwrap_or("").trim().is_empty() => {
                    description = c.text().unwrap_or("").trim().to_string();
                }
                "publisher" if !c.text().unwrap_or("").trim().is_empty() => {
                    publisher = c.text().unwrap_or("").trim().to_string();
                }
                "rights" if !c.text().unwrap_or("").trim().is_empty() => {
                    rights = c.text().unwrap_or("").trim().to_string();
                }
                "meta" => {
                    if c.attribute("property") == Some("rendition:layout") && c.text() == Some("pre-paginated") {
                        is_fixed_layout = true;
                    }
                    if c.attribute("name") == Some("fixed-layout") && c.attribute("content") == Some("true") {
                        is_fixed_layout = true;
                    }
                }
                _ => {}
            }
        }
    }

    // 3. Manifest
    let mut manifest_items: HashMap<String, (String, String)> = HashMap::new(); // id -> (href, media_type)
    let manifest_node = opf_doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "manifest");
    if let Some(m) = manifest_node {
        for c in m.children().filter(|c| c.is_element()) {
            if c.tag_name().name() == "item" {
                if let (Some(id), Some(href)) = (c.attribute("id"), c.attribute("href")) {
                    let media = c.attribute("media-type").unwrap_or("").to_string();
                    manifest_items.insert(id.to_string(), (href.to_string(), media));
                }
            }
        }
    }

    // 4. Spine
    let mut spine_ids: Vec<String> = Vec::new();
    let spine_node = opf_doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "spine");
    if let Some(s) = spine_node {
        for c in s.children().filter(|c| c.is_element() && c.tag_name().name() == "itemref") {
            if let Some(idref) = c.attribute("idref") {
                spine_ids.push(idref.to_string());
            }
        }
    }

    let mut project = Project::create(dest, &title)?;
    let mut book = Book::new(&title);
    book.pages.clear();
    book.meta.title = title.clone();
    book.meta.authors = authors;
    book.meta.language = language;
    book.meta.description = description;
    book.meta.publisher = publisher;
    book.meta.rights = rights;

    let mut report = ImportReport::default();
    report.title = title;

    // Asset copy tracking
    let mut asset_map: HashMap<String, String> = HashMap::new(); // path/href -> asset rel path
    let mut taken_assets: HashSet<String> = HashSet::new();
    let assets_dir = project.assets_dir();

    // 5. Extract all media/fonts/images
    for (_id, (href, media_type)) in &manifest_items {
        // Skip documents (pages, the navigation file, the package file). `image/svg+xml` also contains "xml",
        // but it is a picture, and dropping it silently lost every SVG image in every book.
        let is_picture = media_type.starts_with("image/");
        if media_type.contains("html") || (media_type.contains("xml") && !is_picture) || href.ends_with(".ncx") {
            continue;
        }
        let full_zip_path = if opf_base.is_empty() {
            href.clone()
        } else {
            format!("{opf_base}/{href}")
        };

        if let Some(bytes) = pack.bytes(&full_zip_path) {
            let filename = href.rsplit('/').next().unwrap_or(href);
            let sanitized = sanitize_file_name(filename);
            let dir = kind_of(&sanitized).dir();
            let (stem, ext) = match sanitized.rsplit_once('.') {
                Some((s, e)) => (s.to_string(), format!(".{e}")),
                None => (sanitized.clone(), String::new()),
            };
            let mut rel = format!("{dir}/{sanitized}");
            let mut n = 1;
            while taken_assets.contains(&rel) {
                n += 1;
                rel = format!("{dir}/{stem}-{n}{ext}");
            }
            taken_assets.insert(rel.clone());
            let out_file = assets_dir.join(&rel);
            if let Some(p) = out_file.parent() {
                let _ = fs::create_dir_all(p);
            }
            if fs::write(&out_file, &bytes).is_ok() {
                report.assets += 1;
                report.asset_bytes += bytes.len() as u64;
                asset_map.insert(full_zip_path.clone(), rel.clone());
                asset_map.insert(href.clone(), rel.clone());
                asset_map.insert(url_decode(href), rel.clone());
                asset_map.insert(url_decode(&full_zip_path), rel.clone());
                asset_map.insert(filename.to_string(), rel);
            }
        }
    }

    // Default dimensions
    let mut page_size = Size { w: 1024.0, h: 768.0 };
    let mut found_size = false;

    // 6. Extract and merge CSS stylesheets
    let mut css_rules_map: HashMap<String, Rect> = HashMap::new(); // selector (#id or .class) -> Rect
    let mut book_css = String::new();

    for (_id, (href, media_type)) in &manifest_items {
        if media_type == "text/css" || href.ends_with(".css") {
            let full_zip_path = if opf_base.is_empty() {
                href.clone()
            } else {
                format!("{opf_base}/{href}")
            };
            let css_base = full_zip_path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
            if let Some(css_text) = pack.text(&full_zip_path) {
                parse_css_rules(&css_text, page_size, &mut css_rules_map);
                let rewritten = rewrite_style_urls(&css_text, &css_base, &asset_map);
                book_css.push_str(&rewritten);
                book_css.push('\n');
            }
        }
    }
    book.css = book_css;

    // 7. Process pages from spine
    let mut next_obj_id = 1u64;

    for (page_idx, idref) in spine_ids.iter().enumerate() {
        let Some((href, _)) = manifest_items.get(idref) else { continue };
        let full_zip_path = if opf_base.is_empty() {
            href.clone()
        } else {
            format!("{opf_base}/{href}")
        };
        let doc_base = full_zip_path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();

        let Some(html_text) = pack.text(&full_zip_path) else { continue };

        // Check viewport or body size
        if let Some(vp) = extract_viewport(&html_text) {
            if !found_size {
                page_size = vp;
                found_size = true;
            }
        }

        let page_title = format!("Page {}", page_idx + 1);
        let page_id = format!("p{}", page_idx + 1);
        let mut objects: Vec<Object> = Vec::new();
        let mut page_bg: Option<Color> = None;

        let parse_opts = ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        match Document::parse_with_options(&html_text, parse_opts) {
            Err(_) => {}
            Ok(xhtml_doc) => {
            if let Some(body) = xhtml_doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "body") {
                let body_style = body.attribute("style").unwrap_or("");
                if let Some(bg) = parse_background_color(body_style) {
                    page_bg = Some(bg);
                }

                // If body has explicit dimensions in style, capture it
                if !found_size {
                    if let Some(sz) = extract_dimensions_from_style(body_style) {
                        page_size = sz;
                        found_size = true;
                    }
                }

                // Check for full-page background image on body
                if let Some(bg_url) = extract_bg_image_url(body_style) {
                    let resolved = resolve_href(&doc_base, &bg_url);
                    if let Some(rel) = lookup_asset(&asset_map, &resolved).or_else(|| lookup_asset(&asset_map, &bg_url)) {
                        let obj = Object::new(
                            format!("o{next_obj_id}"),
                            "Background Image",
                            Rect::new(0.0, 0.0, page_size.w, page_size.h),
                            Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(rel.clone()) }),
                        );
                        next_obj_id += 1;
                        objects.push(obj);
                    }
                }

                // Collect positioned elements
                let mut positioned_nodes: Vec<Node> = Vec::new();
                collect_positioned_nodes(body, &css_rules_map, &mut positioned_nodes);

                if !positioned_nodes.is_empty() || is_fixed_layout {
                    for node in positioned_nodes {
                        let node_style = node.attribute("style").unwrap_or("");
                        let node_id = node.attribute("id").unwrap_or("");

                        let mut rect = if !node_style.is_empty() && (node_style.contains("left") || node_style.contains("width") || node_style.contains("transform")) {
                            parse_css_rect(node_style, page_size)
                        } else if let Some(r) = css_rules_map.get(node_id) {
                            *r
                        } else {
                            parse_css_rect(node_style, page_size)
                        };

                        // Check if node contains or is an image
                        let img_node = if node.tag_name().name() == "img" {
                            Some(node)
                        } else {
                            node.descendants().find(|c| c.is_element() && c.tag_name().name() == "img")
                        };

                        let svg_image = if node.tag_name().name() == "image" {
                            Some(node)
                        } else {
                            node.descendants().find(|c| c.is_element() && c.tag_name().name() == "image")
                        };

                        let bg_img_url = extract_bg_image_url(node_style);

                        if let Some(im) = img_node {
                            if let Some(src_attr) = im.attribute("src") {
                                let resolved = resolve_href(&doc_base, src_attr);
                                if let Some(rel) = lookup_asset(&asset_map, &resolved).or_else(|| lookup_asset(&asset_map, src_attr)) {
                                    // If rect has zero or tiny width/height, fallback to page_size or reasonable size
                                    if rect.w <= 10.0 { rect.w = page_size.w; }
                                    if rect.h <= 10.0 { rect.h = page_size.h; }
                                    let mut obj = Object::new(
                                        format!("o{next_obj_id}"),
                                        "Image",
                                        rect,
                                        Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(rel.clone()) }),
                                    );
                                    if let Some(alt) = im.attribute("alt").or_else(|| node.attribute("alt")) {
                                        obj.alt = alt.to_string();
                                    }
                                    next_obj_id += 1;
                                    objects.push(obj);
                                    continue;
                                }
                            }
                        }

                        if let Some(sim) = svg_image {
                            let href = sim.attribute(("http://www.w3.org/1999/xlink", "href")).or_else(|| sim.attribute("href")).unwrap_or("");
                            if !href.is_empty() {
                                let resolved = resolve_href(&doc_base, href);
                                if let Some(rel) = lookup_asset(&asset_map, &resolved).or_else(|| lookup_asset(&asset_map, href)) {
                                    if rect.w <= 10.0 { rect.w = page_size.w; }
                                    if rect.h <= 10.0 { rect.h = page_size.h; }
                                    let obj = Object::new(
                                        format!("o{next_obj_id}"),
                                        "Image",
                                        rect,
                                        Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(rel.clone()) }),
                                    );
                                    next_obj_id += 1;
                                    objects.push(obj);
                                    continue;
                                }
                            }
                        }

                        if let Some(bg_url) = bg_img_url {
                            let resolved = resolve_href(&doc_base, &bg_url);
                            if let Some(rel) = lookup_asset(&asset_map, &resolved).or_else(|| lookup_asset(&asset_map, &bg_url)) {
                                if rect.w <= 10.0 { rect.w = page_size.w; }
                                if rect.h <= 10.0 { rect.h = page_size.h; }
                                let obj = Object::new(
                                    format!("o{next_obj_id}"),
                                    "Image Box",
                                    rect,
                                    Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(rel.clone()) }),
                                );
                                next_obj_id += 1;
                                objects.push(obj);
                                continue;
                            }
                        }

                        // Check if node is a Colophon Quiz widget
                        let is_quiz = node.attribute("class").map(|c| c.contains("cl-quiz")).unwrap_or(false)
                            || node.descendants().any(|c| c.attribute("class").map(|cl| cl.contains("cl-quiz")).unwrap_or(false));
                        if is_quiz {
                            if let Some(quiz) = parse_epub_quiz(&node) {
                                let mut obj = Object::new(format!("o{next_obj_id}"), "Quiz", rect, Kind::Quiz(quiz));
                                obj.appearance = parse_appearance(node_style);
                                next_obj_id += 1;
                                objects.push(obj);
                                continue;
                            }
                        }

                        // Check text content
                        let text = text_of(node);
                        if !text.trim().is_empty() {
                            let inner_html = node_inner_html(node, &doc_base, &asset_map);
                            let mut tb = TextBox::new(inner_html);
                            tb.selectable = true;
                            let mut obj = Object::new(format!("o{next_obj_id}"), "Text Box", rect, Kind::Text(tb));
                            obj.appearance = parse_appearance(node_style);
                            next_obj_id += 1;
                            objects.push(obj);
                            continue;
                        }

                        // Check shape with background-color or border
                        let app = parse_appearance(node_style);
                        if app.fill.is_some() || app.border.is_some() || app.radius > 0.0 {
                            let shape = ShapeBox::default();
                            let mut o = Object::new(format!("o{next_obj_id}"), "Shape", rect, Kind::Shape(shape));
                            o.appearance = app;
                            next_obj_id += 1;
                            objects.push(o);
                        }
                    }
                }

                // If no objects extracted (reflowable or empty fixed-layout), extract full page flow text
                if objects.is_empty() {
                    let body_html = node_inner_html(body, &doc_base, &asset_map);
                    if !body_html.trim().is_empty() {
                        let mut tb = TextBox::new(body_html);
                        tb.padding = 40.0;
                        tb.selectable = true;
                        let obj = Object::new(
                            format!("o{next_obj_id}"),
                            "Page Content",
                            Rect::new(0.0, 0.0, page_size.w, page_size.h),
                            Kind::Text(tb),
                        );
                        next_obj_id += 1;
                        objects.push(obj);
                    }
                }
            }
        }
    }

        report.objects += objects.len();
        book.pages.push(Page {
            id: page_id,
            title: page_title,
            chapter: None,
            master: None,
            no_master: false,
            background: page_bg,
            objects,
        });
        report.pages += 1;
    }

    book.page_size = page_size;
    report.page_size = (page_size.w, page_size.h);
    book.next_id = next_obj_id.max(book.pages.len() as u64 + 10);

    project.book = book;
    project.save()?;
    Ok(report)
}

fn text_of(n: Node) -> String {
    n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect()
}

fn url_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn lookup_asset<'a>(map: &'a HashMap<String, String>, href: &str) -> Option<&'a String> {
    if let Some(r) = map.get(href) {
        return Some(r);
    }
    let clean = href.trim().trim_start_matches('/');
    if let Some(r) = map.get(clean) {
        return Some(r);
    }
    let decoded = url_decode(clean);
    if let Some(r) = map.get(&decoded) {
        return Some(r);
    }
    let filename = clean.rsplit('/').next().unwrap_or(clean);
    if let Some(r) = map.get(filename) {
        return Some(r);
    }
    let dec_filename = url_decode(filename);
    map.get(&dec_filename)
}

fn is_node_positioned(node: Node, css_map: &HashMap<String, Rect>) -> bool {
    let style = node.attribute("style").unwrap_or("");
    if style.contains("absolute") || (style.contains("left:") && style.contains("top:")) {
        return true;
    }
    if let Some(id) = node.attribute("id") {
        if css_map.contains_key(id) {
            return true;
        }
    }
    if let Some(cls) = node.attribute("class") {
        for c in cls.split_whitespace() {
            if css_map.contains_key(c) {
                return true;
            }
        }
    }
    false
}

fn collect_positioned_nodes<'a, 'input>(
    node: Node<'a, 'input>,
    css_map: &HashMap<String, Rect>,
    out: &mut Vec<Node<'a, 'input>>,
) {
    if is_node_positioned(node, css_map) {
        out.push(node);
        return;
    }
    for child in node.children().filter(|c| c.is_element()) {
        collect_positioned_nodes(child, css_map, out);
    }
}

fn extract_viewport(html: &str) -> Option<Size> {
    let lower = html.to_lowercase();
    let vp_idx = lower.find("viewport")?;
    let content_idx = lower[vp_idx..].find("content=\"")? + vp_idx + 9;
    let end_idx = lower[content_idx..].find('"')? + content_idx;
    let content = &html[content_idx..end_idx];

    let mut w = None;
    let mut h = None;
    for part in content.split([',', ';']) {
        let part = part.trim();
        if let Some(val) = part.strip_prefix("width=") {
            let num: String = val.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
            w = num.parse::<f32>().ok();
        } else if let Some(val) = part.strip_prefix("height=") {
            let num: String = val.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
            h = num.parse::<f32>().ok();
        }
    }

    match (w, h) {
        (Some(width), Some(height)) if width > 0.0 && height > 0.0 => Some(Size { w: width, h: height }),
        _ => None,
    }
}

fn extract_dimensions_from_style(style: &str) -> Option<Size> {
    let mut w = None;
    let mut h = None;
    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            let v = v.trim();
            let num: String = v.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
            if let Ok(val) = num.parse::<f32>() {
                if k == "width" && val > 0.0 {
                    w = Some(val);
                } else if k == "height" && val > 0.0 {
                    h = Some(val);
                }
            }
        }
    }
    match (w, h) {
        (Some(width), Some(height)) => Some(Size { w: width, h: height }),
        _ => None,
    }
}

fn parse_background_color(style: &str) -> Option<Color> {
    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            let v = v.trim().to_lowercase();
            if k == "background-color" || k == "background" {
                if v == "black" || v == "#000" || v == "#000000" {
                    return Some(Color::rgb(0, 0, 0));
                } else if v == "white" || v == "#fff" || v == "#ffffff" {
                    return Some(Color::WHITE);
                } else if let Some(c) = Color::parse(&v) {
                    return Some(c);
                } else if v.starts_with("rgb(") {
                    let inner = v.trim_start_matches("rgb(").trim_end_matches(')');
                    let nums: Vec<u8> = inner.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                    if nums.len() == 3 {
                        return Some(Color::rgb(nums[0], nums[1], nums[2]));
                    }
                }
            }
        }
    }
    None
}

fn parse_border_radius(style: &str) -> Option<f32> {
    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            let v = v.trim().to_lowercase();
            if k == "border-radius" || k == "-webkit-border-radius" || k == "border-top-left-radius" {
                let num_str: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                if let Ok(rad) = num_str.parse::<f32>() {
                    return Some(rad);
                }
            }
        }
    }
    None
}

fn parse_border(style: &str) -> Option<Border> {
    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            if k == "border" || k == "border-top" {
                let parts: Vec<&str> = v.split_whitespace().collect();
                let mut width = 1.0f32;
                let mut color = Color::rgb(0, 0, 0);
                for p in parts {
                    let p_clean: String = p.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                    if let Ok(w) = p_clean.parse::<f32>() {
                        width = w;
                    } else if let Some(c) = Color::parse(p) {
                        color = c;
                    }
                }
                return Some(Border { color, width, style: BorderStyle::Solid });
            }
        }
    }
    None
}

fn parse_box_shadow(style: &str) -> Option<Shadow> {
    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            if k == "box-shadow" && v != "none" {
                let parts: Vec<&str> = v.split_whitespace().collect();
                let nums: Vec<f32> = parts.iter().filter_map(|p| {
                    let num: String = p.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                    num.parse().ok()
                }).collect();
                let color = parts.iter().find_map(|p| Color::parse(p)).unwrap_or(Color::rgba(0, 0, 0, 40));
                if nums.len() >= 3 {
                    return Some(Shadow { color, dx: nums[0], dy: nums[1], blur: nums[2], spread: nums.get(3).copied().unwrap_or(0.0) });
                }
            }
        }
    }
    None
}

fn parse_appearance(style: &str) -> Appearance {
    let mut app = Appearance::default();
    app.fill = parse_background_color(style);
    app.border = parse_border(style);
    if let Some(rad) = parse_border_radius(style) {
        app.radius = rad;
    }
    app.shadow = parse_box_shadow(style);
    app
}

fn parse_epub_quiz(node: &roxmltree::Node) -> Option<Quiz> {
    let quiz_node = if node.attribute("class").map(|c| c.contains("cl-quiz")).unwrap_or(false) {
        *node
    } else {
        node.descendants().find(|c| c.attribute("class").map(|cl| cl.contains("cl-quiz")).unwrap_or(false))?
    };

    let title = quiz_node.descendants().find(|c| c.attribute("class").map(|cl| cl.contains("cl-q-title")).unwrap_or(false))
        .map(|c| text_of(c).trim().to_string()).unwrap_or_default();

    let is_scroll = quiz_node.attribute("data-layout") == Some("scroll") || quiz_node.attribute("class").map(|c| c.contains("cl-q-scroll")).unwrap_or(false);
    let layout = if is_scroll { QuizLayout::Scroll } else { QuizLayout::Paged };

    let mut questions = Vec::new();
    for (qi, q_sec) in quiz_node.descendants().filter(|c| c.tag_name().name() == "section" && c.attribute("class").map(|cl| cl.contains("cl-q")).unwrap_or(false)).enumerate() {
        let q_text = q_sec.descendants().find(|c| c.attribute("class").map(|cl| cl.contains("cl-q-text")).unwrap_or(false))
            .map(|c| c.children().filter(|ch| ch.is_element()).map(|ch| text_of(ch)).collect::<Vec<_>>().join(" "))
            .unwrap_or_else(|| text_of(q_sec));

        let expl = q_sec.descendants().find(|c| c.attribute("class").map(|cl| cl.contains("cl-q-expl")).unwrap_or(false))
            .map(|c| text_of(c).trim().to_string()).unwrap_or_default();

        let mut answers = Vec::new();
        for (ai, a_li) in q_sec.descendants().filter(|c| c.tag_name().name() == "li" && c.attribute("class").map(|cl| cl.contains("cl-a")).unwrap_or(false)).enumerate() {
            let correct = a_li.attribute("data-correct") == Some("1");
            let a_text = a_li.descendants().find(|c| c.attribute("class").map(|cl| cl.contains("cl-a-text")).unwrap_or(false))
                .map(|c| text_of(c).trim().to_string()).unwrap_or_default();
            let fb = a_li.descendants().find(|c| c.attribute("class").map(|cl| cl.contains("cl-a-fb")).unwrap_or(false))
                .map(|c| text_of(c).trim().to_string()).unwrap_or_default();

            answers.push(Answer {
                id: format!("q{}a{}", qi + 1, ai + 1),
                text: a_text,
                correct,
                feedback: fb,
            });
        }

        if !answers.is_empty() {
            questions.push(Question {
                id: format!("q{}", qi + 1),
                text: q_text,
                answers,
                explanation: expl,
            });
        }
    }

    if questions.is_empty() {
        return None;
    }

    Some(Quiz {
        title,
        layout,
        questions,
        ..Default::default()
    })
}

fn extract_bg_image_url(style: &str) -> Option<String> {
    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            if k == "background-image" || k == "background" {
                if let Some(start) = v.find("url(") {
                    let after = &v[start + 4..];
                    if let Some(end) = after.find(')') {
                        let u = after[..end].trim().trim_matches(['\'', '"']);
                        return Some(u.to_string());
                    }
                }
            }
        }
    }
    None
}

fn parse_css_rect(style: &str, page: Size) -> Rect {
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut w = page.w;
    let mut h = 100.0f32;
    let mut has_w = false;
    let mut has_h = false;

    for decl in style.split(';') {
        let decl = decl.trim();
        if let Some((k, v)) = decl.split_once(':') {
            let k = k.trim().to_lowercase();
            let v = v.trim();
            let num: String = v.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
            if let Ok(val) = num.parse::<f32>() {
                match k.as_str() {
                    "left" => x = val,
                    "top" => y = val,
                    "width" => { w = val; has_w = true; }
                    "height" => { h = val; has_h = true; }
                    _ => {}
                }
            }
            if (k == "transform" || k == "-webkit-transform") && v.contains("translate(") {
                if let Some(inner) = v.split("translate(").nth(1).and_then(|s| s.split(')').next()) {
                    let parts: Vec<&str> = inner.split(',').collect();
                    if let Some(p0) = parts.get(0) {
                        let n0: String = p0.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                        if let Ok(val) = n0.parse::<f32>() {
                            x += val;
                        }
                    }
                    if let Some(p1) = parts.get(1) {
                        let n1: String = p1.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                        if let Ok(val) = n1.parse::<f32>() {
                            y += val;
                        }
                    }
                }
            }
        }
    }
    if !has_w {
        w = page.w.min(400.0);
    }
    if !has_h {
        h = 100.0;
    }
    Rect::new(x, y, w.max(10.0), h.max(10.0))
}

fn parse_css_rules(css: &str, default_size: Size, map: &mut HashMap<String, Rect>) {
    for block in css.split('}') {
        if let Some((sel, body)) = block.split_once('{') {
            let sel = sel.trim();
            if sel.starts_with('#') || sel.starts_with('.') {
                let rect = parse_css_rect(body, default_size);
                if body.contains("absolute") || (rect.w > 0.0 && rect.h > 0.0 && (rect.x != 0.0 || rect.y != 0.0)) {
                    let key = sel.trim_start_matches(['#', '.']).trim().to_string();
                    map.insert(key, rect);
                }
            }
        }
    }
}

fn resolve_href(base: &str, href: &str) -> String {
    let href = href.trim();
    if href.starts_with('/') || base.is_empty() {
        return href.trim_start_matches('/').to_string();
    }
    let mut parts: Vec<&str> = base.split('/').collect();
    for seg in href.split('/') {
        if seg == "." {
            continue;
        } else if seg == ".." {
            parts.pop();
        } else {
            parts.push(seg);
        }
    }
    parts.join("/")
}

fn rewrite_style_urls(style: &str, doc_base: &str, asset_map: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = style;
    while let Some(start) = rest.find("url(") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        if let Some(end) = after.find(')') {
            let raw_url = after[..end].trim().trim_matches(['\'', '"']);
            let resolved = resolve_href(doc_base, raw_url);
            let final_url = if let Some(rel) = lookup_asset(asset_map, &resolved).or_else(|| lookup_asset(asset_map, raw_url)) {
                format!("assets/{rel}")
            } else {
                raw_url.to_string()
            };
            out.push_str(&format!("url('{final_url}')"));
            rest = &after[end + 1..];
        } else {
            out.push_str("url(");
            rest = after;
            break;
        }
    }
    out.push_str(rest);
    out
}

fn node_inner_html(node: Node, doc_base: &str, asset_map: &HashMap<String, String>) -> String {
    let mut out = String::new();
    for child in node.children() {
        write_node(child, doc_base, asset_map, &mut out);
    }
    out
}

fn write_node(n: Node, doc_base: &str, asset_map: &HashMap<String, String>, out: &mut String) {
    if n.is_text() {
        out.push_str(&colophon_core::xhtml::escape_text(n.text().unwrap_or("")));
        return;
    }
    if !n.is_element() {
        return;
    }
    let tag = n.tag_name().name();
    if tag == "script" || tag == "style" {
        return;
    }

    out.push('<');
    out.push_str(tag);
    for a in n.attributes() {
        let name = a.name();
        let mut val = a.value().to_string();
        if name == "src" || name == "href" || name == "poster" {
            let resolved = resolve_href(doc_base, &val);
            if let Some(rel) = lookup_asset(asset_map, &resolved).or_else(|| lookup_asset(asset_map, &val)) {
                val = format!("assets/{rel}");
            }
        } else if name == "style" && (val.contains("url(") || val.contains("url('") || val.contains("url(\"")) {
            val = rewrite_style_urls(&val, doc_base, asset_map);
        }
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        out.push_str(&colophon_core::xhtml::escape_attr(&val));
        out.push('"');
    }
    out.push('>');

    for c in n.children() {
        write_node(c, doc_base, asset_map, out);
    }

    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_test_epub(path: &Path) {
        let file = File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

        zip.start_file("mimetype", opts).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();

        zip.start_file("META-INF/container.xml", opts).unwrap();
        zip.write_all(br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#).unwrap();

        zip.start_file("OEBPS/content.opf", opts).unwrap();
        zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Test EPUB</dc:title>
    <dc:language>en</dc:language>
    <meta property="rendition:layout">pre-paginated</meta>
  </metadata>
  <manifest>
    <item id="p1" href="pages/p1.xhtml" media-type="application/xhtml+xml"/>
    <item id="p2" href="pages/p2.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="css/style.css" media-type="text/css"/>
    <item id="img1" href="images/cover.png" media-type="image/png"/>
    <item id="img2" href="images/diag.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="p1"/>
    <itemref idref="p2"/>
  </spine>
</package>"#).unwrap();

        zip.start_file("OEBPS/css/style.css", opts).unwrap();
        zip.write_all(b"#box1 { position: absolute; left: 50px; top: 80px; width: 300px; height: 120px; }").unwrap();

        // 1x1 png bytes
        let png_bytes = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        zip.start_file("OEBPS/images/cover.png", opts).unwrap();
        zip.write_all(&png_bytes).unwrap();

        zip.start_file("OEBPS/images/diag.png", opts).unwrap();
        zip.write_all(&png_bytes).unwrap();

        // Page 1: Cover with background image
        zip.start_file("OEBPS/pages/p1.xhtml", opts).unwrap();
        zip.write_all(br#"<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <meta name="viewport" content="width=1024,height=768"/>
  <title>Cover</title>
</head>
<body style="background-color: black;">
  <div id="cover-image" style="position:absolute;left:0px;top:0px;width:1024px;height:768px;background-image:url('../images/cover.png');background-size:contain;"/>
</body>
</html>"#).unwrap();

        // Page 2: Positioned elements (images, text)
        zip.start_file("OEBPS/pages/p2.xhtml", opts).unwrap();
        zip.write_all(br#"<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <meta name="viewport" content="width=1024,height=768"/>
  <link rel="stylesheet" href="../css/style.css" type="text/css"/>
  <title>Page 2</title>
</head>
<body>
  <div class="body">
    <p><span style="position:absolute;left:40px;top:50px;width:400px;height:300px;"><img src="../images/diag.png" alt="Brain Diagram"/></span></p>
    <div id="box1"><p>Introduction to Neuroanatomy</p></div>
  </div>
</body>
</html>"#).unwrap();

        zip.finish().unwrap();
    }

    #[test]
    fn test_epub_fixed_layout_import() {
        let dir = tempfile::tempdir().unwrap();
        let epub_path = dir.path().join("book.epub");
        let dest_path = dir.path().join("out.colophon");

        build_test_epub(&epub_path);

        let report = import(&epub_path, &dest_path).unwrap();
        assert_eq!(report.pages, 2);
        assert_eq!(report.assets, 3);
        assert!(report.objects >= 2, "report.objects = {}", report.objects);

        let project = Project::open(&dest_path).unwrap();
        assert_eq!(project.book.meta.title, "Test EPUB");
        assert_eq!(project.book.pages.len(), 2);

        // Page 1 has black background and cover image
        let p1 = &project.book.pages[0];
        assert_eq!(p1.background, Some(Color::rgb(0, 0, 0)));
        assert_eq!(p1.objects.len(), 1);
        assert_eq!(p1.objects[0].frame.w, 1024.0);
        assert_eq!(p1.objects[0].frame.h, 768.0);
        match &p1.objects[0].kind {
            Kind::Image(img) => assert!(img.src.contains("cover.png")),
            other => panic!("expected Image, got {:?}", other),
        }

        // Page 2 has image and text box
        let p2 = &project.book.pages[1];
        assert!(p2.objects.len() >= 2);
        let has_diag = p2.objects.iter().any(|o| match &o.kind {
            Kind::Image(img) => img.src.contains("diag.png") && o.alt == "Brain Diagram",
            _ => false,
        });
        assert!(has_diag, "expected diagram image object on page 2");

        let has_intro = p2.objects.iter().any(|o| match &o.kind {
            Kind::Text(t) => t.html.contains("Introduction to Neuroanatomy"),
            _ => false,
        });
        assert!(has_intro, "expected text object with introduction on page 2");
    }

    /// A fixed-layout EPUB whose only picture is an SVG (as Colophon's own exports often are).
    fn build_svg_epub(path: &Path) {
        let file = File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", opts).unwrap();
        zip.write_all(b"application/epub+zip").unwrap();
        zip.start_file("META-INF/container.xml", opts).unwrap();
        zip.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
        zip.start_file("OEBPS/content.opf", opts).unwrap();
        zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>SVG EPUB</dc:title><dc:language>en</dc:language><meta property="rendition:layout">pre-paginated</meta></metadata><manifest><item id="p1" href="pages/p1.xhtml" media-type="application/xhtml+xml"/><item id="logo" href="images/logo.svg" media-type="image/svg+xml"/></manifest><spine><itemref idref="p1"/></spine></package>"#).unwrap();
        zip.start_file("OEBPS/images/logo.svg", opts).unwrap();
        zip.write_all(b"<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'/>").unwrap();
        zip.start_file("OEBPS/pages/p1.xhtml", opts).unwrap();
        zip.write_all(br#"<!DOCTYPE html><html xmlns="http://www.w3.org/1999/xhtml"><head><meta name="viewport" content="width=1024,height=768"/><title>One</title></head><body><div style="position:absolute;left:40px;top:50px;width:200px;height:100px;"><img src="../images/logo.svg" alt="Logo"/></div></body></html>"#).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn svg_pictures_are_imported() {
        let dir = tempfile::tempdir().unwrap();
        let epub_path = dir.path().join("svg.epub");
        let dest = dir.path().join("out.colophon");
        build_svg_epub(&epub_path);

        let report = import(&epub_path, &dest).unwrap();
        assert_eq!(report.assets, 1, "the SVG is copied into the project");
        let project = Project::open(&dest).unwrap();
        let Kind::Image(img) = &project.book.pages[0].objects[0].kind else { panic!("the SVG should become an image object") };
        assert!(img.src.ends_with("logo.svg"), "{}", img.src);
        assert!(project.assets_dir().join(&img.src).is_file());
        assert_eq!(project.book.pages[0].objects[0].alt, "Logo");
    }

    #[test]
    fn test_url_decoding() {
        assert_eq!(url_decode("hello%20world"), "hello world");
        assert_eq!(url_decode("file%2Dname%2Epng"), "file-name.png");
    }

    #[test]
    fn test_parse_css_rect() {
        let size = Size { w: 1024.0, h: 768.0 };
        let r = parse_css_rect("position:absolute;left:10px;top:20px;width:100px;height:50px;", size);
        assert_eq!(r.x, 10.0);
        assert_eq!(r.y, 20.0);
        assert_eq!(r.w, 100.0);
        assert_eq!(r.h, 50.0);

        let r2 = parse_css_rect("position:absolute;left:0px;top:0px;transform:translate(40px,60px);width:80px;height:90px;", size);
        assert_eq!(r2.x, 40.0);
        assert_eq!(r2.y, 60.0);
    }
}
