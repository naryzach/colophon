//! EPUB 3 (and EPUB 2) importer.
//!
//! Imports standard fixed-layout and reflowable EPUB packages into a Colophon project:
//! - Reads package metadata (title, author, language, description).
//! - Extracts images, media, and embedded fonts into the project assets folder.
//! - For fixed-layout books, resolves page viewports and positioned objects.
//! - For reflowable books, converts each spine document into a formatted page.

use crate::report::ImportReport;
use colophon_core::assets::{kind_of, sanitize_file_name};
use colophon_core::geom::Rect;
use colophon_core::*;
use roxmltree::{Document, Node};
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
        let doc = Document::parse(&container)
            .map_err(|source| Error::Xml { file: "container.xml".into(), source })?;
        doc.descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "rootfile")
            .and_then(|n| n.attribute("full-path").map(String::from))
            .ok_or_else(|| Error::Msg("container.xml names no rootfile package document".into()))?
    };

    let opf_base = opf_path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let opf_text = pack.text(&opf_path)
        .ok_or_else(|| Error::Msg(format!("package document {opf_path} not found")))?;
    let opf_doc = Document::parse(&opf_text)
        .map_err(|source| Error::Xml { file: opf_path.clone(), source })?;

    // 2. Metadata
    let meta_node = opf_doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "metadata");
    let mut title = String::from("Untitled Book");
    let mut authors = Vec::new();
    let mut language = String::from("en");
    let mut description = String::new();
    let mut publisher = String::new();
    let mut rights = String::new();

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
                _ => {}
            }
        }
    }

    // 3. Manifest
    let mut manifest_items: HashMap<String, (String, String)> = HashMap::new(); // id -> (href, media_type)
    let manifest_node = opf_doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "manifest");
    if let Some(m) = manifest_node {
        for c in m.children().filter(|c| c.is_element() && c.tag_name().name() == "item") {
            if let (Some(id), Some(href)) = (c.attribute("id"), c.attribute("href")) {
                let media = c.attribute("media-type").unwrap_or("").to_string();
                manifest_items.insert(id.to_string(), (href.to_string(), media));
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
    let mut asset_map: HashMap<String, String> = HashMap::new(); // full zip path -> asset rel path
    let mut taken_assets: HashSet<String> = HashSet::new();

    let assets_dir = project.assets_dir();

    // Extract all manifest media/fonts/images
    for (_id, (href, media_type)) in &manifest_items {
        if media_type.contains("html") || media_type.contains("xml") || href.ends_with(".ncx") {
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
                asset_map.insert(full_zip_path, rel.clone());
                asset_map.insert(href.clone(), rel);
            }
        }
    }

    // Default dimensions
    let mut page_size = Size { w: 1024.0, h: 768.0 };
    let mut found_size = false;

    // Process pages from spine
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

        // Check viewport in HTML head
        if let Some(vp) = extract_viewport(&html_text) {
            if !found_size {
                page_size = vp;
                found_size = true;
            }
        }

        let page_title = format!("Page {}", page_idx + 1);
        let page_id = format!("p{}", page_idx + 1);
        let mut objects: Vec<Object> = Vec::new();

        // Convert elements from XHTML
        if let Ok(xhtml_doc) = Document::parse(&html_text) {
            if let Some(body) = xhtml_doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "body") {
                // Check if this is a single full-page image
                let images: Vec<Node> = body.descendants().filter(|n| n.is_element() && n.tag_name().name() == "img").collect();
                let text_nodes: Vec<Node> = body.descendants().filter(|n| n.is_text() && !n.text().unwrap_or("").trim().is_empty()).collect();

                if images.len() == 1 && text_nodes.is_empty() {
                    // Full-page image
                    let img_node = images[0];
                    if let Some(src_attr) = img_node.attribute("src") {
                        let resolved_src = resolve_href(&doc_base, src_attr);
                        if let Some(rel_asset) = asset_map.get(&resolved_src).or_else(|| asset_map.get(src_attr)) {
                            let obj = Object::new(
                                format!("o{next_obj_id}"),
                                "Page Image",
                                Rect::new(0.0, 0.0, page_size.w, page_size.h),
                                Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(rel_asset.clone()) }),
                            );
                            next_obj_id += 1;
                            objects.push(obj);
                        }
                    }
                } else {
                    // Rich content page: check if elements have absolute positioning
                    let mut has_absolute = false;
                    for child in body.children().filter(|c| c.is_element()) {
                        let style_str = child.attribute("style").unwrap_or("");
                        if style_str.contains("absolute") {
                            has_absolute = true;
                            let rect = parse_css_rect(style_str, page_size);
                            let tag = child.tag_name().name();
                            if tag == "img" {
                                if let Some(src_attr) = child.attribute("src") {
                                    let resolved_src = resolve_href(&doc_base, src_attr);
                                    if let Some(rel_asset) = asset_map.get(&resolved_src).or_else(|| asset_map.get(src_attr)) {
                                        let obj = Object::new(
                                            format!("o{next_obj_id}"),
                                            "Image",
                                            rect,
                                            Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(rel_asset.clone()) }),
                                        );
                                        next_obj_id += 1;
                                        objects.push(obj);
                                    }
                                }
                            } else {
                                let inner_html = node_inner_html(child, &doc_base, &asset_map);
                                let mut tb = TextBox::new(inner_html);
                                tb.selectable = true;
                                let obj = Object::new(format!("o{next_obj_id}"), "Text Box", rect, Kind::Text(tb));
                                next_obj_id += 1;
                                objects.push(obj);
                            }
                        }
                    }

                    if !has_absolute {
                        // Flow-based page: create full-page formatted text box
                        let body_html = node_inner_html(body, &doc_base, &asset_map);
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

        report.objects += objects.len();
        book.pages.push(Page {
            id: page_id,
            title: page_title,
            chapter: None,
            master: None,
            no_master: false,
            background: None,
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

fn parse_css_rect(style: &str, page: Size) -> Rect {
    let mut x = 0.0f32;
    let mut y = 0.0f32;
    let mut w = page.w;
    let mut h = 100.0f32;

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
                    "width" => w = val,
                    "height" => h = val,
                    _ => {}
                }
            }
        }
    }
    Rect::new(x, y, w.max(10.0), h.max(10.0))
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
        if name == "src" || name == "href" {
            let resolved = resolve_href(doc_base, &val);
            if let Some(rel) = asset_map.get(&resolved).or_else(|| asset_map.get(&val)) {
                val = rel.clone();
            }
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
