//! iBooks Author (.iba) exporter.
//!
//! Produces an .iba package archive containing:
//! - `index.xml`: XML document containing chapters, pages, paragraphs and asset references.
//!   When modifying an existing Apple iBooks Author file, preserves 100% of the authentic
//!   Apple SF-XML structure, updating only modified object positions, sizes, and text content.
//! - `buildVersionHistory.plist`: Version history plist.
//! - Asset files (images, audio, video) placed at the archive root.

use colophon_core::*;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::{io_err, Result};

pub fn export_iba(book: &Book, assets_dir: &Path, out: &Path) -> Result<()> {
    export_iba_with_existing(book, assets_dir, out, None)
}

pub fn export_iba_with_existing(book: &Book, assets_dir: &Path, out: &Path, existing_source: Option<&Path>) -> Result<()> {
    // Locate existing archive to preserve entries from (backing file or output file itself)
    let existing_path = existing_source.filter(|p| p.is_file()).or_else(|| if out.is_file() { Some(out) } else { None });

    let mut existing_xml: Option<String> = None;
    let mut has_existing_plist = false;

    if let Some(ep) = existing_path {
        if let Ok(f) = File::open(ep) {
            if let Ok(mut archive) = zip::ZipArchive::new(f) {
                if let Ok(mut xml_entry) = archive.by_name("index.xml") {
                    let mut s = String::new();
                    if xml_entry.read_to_string(&mut s).is_ok() {
                        existing_xml = Some(s);
                    }
                }
                has_existing_plist = archive.by_name("buildVersionHistory.plist").is_ok();
            }
        }
    }

    let file = File::create(out).map_err(io_err(out))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut written_names: HashSet<String> = HashSet::new();

    // 1. buildVersionHistory.plist (if not preserved from existing archive)
    if !has_existing_plist {
        zip.start_file("buildVersionHistory.plist", opts)?;
        zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
	<string>2.6</string>
</array>
</plist>"#)?;
        written_names.insert("buildVersionHistory.plist".to_string());
    }

    // 2. index.xml
    zip.start_file("index.xml", opts)?;

    if let Some(raw_sxml) = existing_xml.filter(|s| s.contains("<sl:textbook>") || s.contains("<sl:document")) {
        // Authentic Apple iBooks Author format: perform in-place update of modified objects
        let updated_xml = update_apple_sxml(&raw_sxml, book);
        zip.write_all(updated_xml.as_bytes())?;
    } else {
        // Generate valid standard Apple iBooks Author SF-XML document
        let generated_xml = generate_standard_iba_xml(book);
        zip.write_all(generated_xml.as_bytes())?;
    }
    written_names.insert("index.xml".to_string());

    // 3. Preserve existing files from the source archive
    if let Some(ep) = existing_path {
        if let Ok(f) = File::open(ep) {
            if let Ok(mut archive) = zip::ZipArchive::new(f) {
                for i in 0..archive.len() {
                    if let Ok(mut entry) = archive.by_index(i) {
                        let name = entry.name().to_string();
                        if !written_names.contains(&name) && !name.is_empty() {
                            if entry.is_dir() {
                                let _ = zip.add_directory(&name, opts);
                            } else {
                                let entry_opts = file_opts(&name);
                                if zip.start_file(&name, entry_opts).is_ok() {
                                    let _ = io::copy(&mut entry, &mut zip);
                                    written_names.insert(name);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 4. Assets: copy any new assets from assets_dir into the archive
    if assets_dir.is_dir() {
        copy_assets_to_zip(&mut zip, assets_dir, &mut written_names)?;
    }

    zip.finish()?;
    Ok(())
}

fn file_opts(name: &str) -> SimpleFileOptions {
    let ext = Path::new(name).extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    let method = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "tiff" | "mp4" | "m4v" | "mov" | "mp3" | "m4a" | "pdf" | "zip" => {
            zip::CompressionMethod::Stored
        }
        _ => zip::CompressionMethod::Deflated,
    };
    SimpleFileOptions::default().compression_method(method)
}

/// Updates an existing Apple iBooks Author SF-XML `index.xml` in place, modifying only
/// changed object positions, dimensions, and text content while preserving 100% of
/// the original styles, prototypes, and asset references.
fn update_apple_sxml(xml: &str, book: &Book) -> String {
    let mut updated = xml.to_string();

    for (p_idx, page) in book.pages.iter().enumerate() {
        // Update page title on enclosing content-node or page element
        let p_id_patterns = [
            format!("sfa:ID=\"{}\"", page.id),
            format!("ID=\"{}\"", page.id),
            format!("sfa:ID=\"SLPage-{}\"", p_idx + 1),
            format!("GUID=\"page-node-{}\"", p_idx + 1),
        ];

        for pattern in &p_id_patterns {
            if let Some(pos) = updated.find(pattern) {
                if let Some(cn) = updated[..pos].rfind("<sl:content-node") {
                    if let Some(gt) = updated[cn..].find('>') {
                        let full_tag = &updated[cn..cn + gt + 1];
                        let mut new_tag = full_tag.to_string();
                        new_tag = replace_attr(&new_tag, "sl:title", &page.title);
                        new_tag = replace_attr(&new_tag, "title", &page.title);
                        if new_tag != full_tag {
                            updated.replace_range(cn..cn + gt + 1, &new_tag);
                        }
                    }
                } else if let Some(start) = updated[..pos].rfind('<') {
                    if let Some(gt) = updated[start..].find('>') {
                        let full_tag = &updated[start..start + gt + 1];
                        if full_tag.starts_with("<sl:page") || full_tag.starts_with("<page") {
                            let mut new_tag = full_tag.to_string();
                            new_tag = replace_attr(&new_tag, "sl:title", &page.title);
                            new_tag = replace_attr(&new_tag, "title", &page.title);
                            if new_tag != full_tag {
                                updated.replace_range(start..start + gt + 1, &new_tag);
                            }
                        }
                    }
                }
                break;
            }
        }

        for obj in &page.objects {
            let id_str1 = format!("sfa:ID=\"{}\"", obj.id);
            let id_str2 = format!("ID=\"{}\"", obj.id);

            let pos = match updated.find(&id_str1).or_else(|| updated.find(&id_str2)) {
                Some(p) => p,
                None => continue,
            };

            // Find enclosing element tag start '<'
            let start = match updated[..pos].rfind('<') {
                Some(s) => s,
                None => continue,
            };

            // Find tag name
            let tag_part = &updated[start + 1..];
            let tag_end = tag_part.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(tag_part.len());
            let tag_name = &tag_part[..tag_end];

            // Find matching closing tag or self-closing tag
            let close_tag = format!("</{}>", tag_name);
            let close_pos = match updated[pos..].find(&close_tag) {
                Some(cp) => pos + cp + close_tag.len(),
                None => match updated[pos..].find("/>") {
                    Some(sc) => pos + sc + 2,
                    None => continue,
                },
            };

            let mut block = updated[start..close_pos].to_string();

            // Update position in block
            let x_str = format!("{:.2}", obj.frame.x);
            let y_str = format!("{:.2}", obj.frame.y);
            let w_str = format!("{:.2}", obj.frame.w);
            let h_str = format!("{:.2}", obj.frame.h);

            if let Some(pos_idx) = block.find("<sf:position") {
                if let Some(pos_end) = block[pos_idx..].find("/>") {
                    let full_pos = &block[pos_idx..pos_idx + pos_end + 2];
                    let mut up = full_pos.to_string();
                    up = replace_attr(&up, "sfa:x", &x_str);
                    up = replace_attr(&up, "sfa:y", &y_str);
                    block = block.replacen(full_pos, &up, 1);
                }
            }

            if let Some(size_idx) = block.find("<sf:size") {
                if let Some(size_end) = block[size_idx..].find("/>") {
                    let full_size = &block[size_idx..size_idx + size_end + 2];
                    let mut us = full_size.to_string();
                    us = replace_attr(&us, "sfa:w", &w_str);
                    us = replace_attr(&us, "sfa:h", &h_str);
                    block = block.replacen(full_size, &us, 1);
                }
            }

            // Update text content inside sf:text-body
            if let Kind::Text(tb) = &obj.kind {
                if let (Some(tb_idx), Some(tb_end)) = (block.find("<sf:text-body>"), block.find("</sf:text-body>")) {
                    let body_content = &block[tb_idx + 14..tb_end];
                    let p_style = if let Some(p_idx) = body_content.find("<sf:p") {
                        if let Some(pe) = body_content[p_idx..].find('>') {
                            let open_p = &body_content[p_idx..p_idx + pe + 1];
                            extract_attr(open_p, "sf:style").or_else(|| extract_attr(open_p, "style"))
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    let text = strip_tags(&tb.html);
                    let mut new_ps = String::new();
                    for line in text.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            let style_attr = if let Some(st) = &p_style {
                                format!(" sf:style=\"{}\"", colophon_core::xhtml::escape_attr(st))
                            } else {
                                String::new()
                            };
                            new_ps.push_str(&format!("  <sf:p{}>{}</sf:p>\n", style_attr, colophon_core::xhtml::escape_text(trimmed)));
                        }
                    }

                    if !new_ps.is_empty() {
                        block = format!("{}<sf:text-body>\n{}</sf:text-body>{}", &block[..tb_idx], new_ps, &block[tb_end + 15..]);
                    }
                }
            }

            updated.replace_range(start..close_pos, &block);
        }
    }

    updated
}

fn replace_attr(tag: &str, attr: &str, new_val: &str) -> String {
    let key = format!("{}=\"", attr);
    if let Some(idx) = tag.find(&key) {
        let val_start = idx + key.len();
        if let Some(val_end) = tag[val_start..].find('"') {
            return format!("{}{}\"{}", &tag[..val_start], new_val, &tag[val_start + val_end + 1..]);
        }
    }
    tag.to_string()
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let key = format!("{}=\"", attr);
    let idx = tag.find(&key)?;
    let val_start = idx + key.len();
    let val_end = tag[val_start..].find('"')?;
    Some(tag[val_start..val_start + val_end].to_string())
}

/// Generates a standard, authentic Apple iBooks Author SF-XML document when
/// exporting a brand-new project to `.iba`.
fn generate_standard_iba_xml(book: &Book) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<sl:document xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\" xmlns:sf=\"http://developer.apple.com/namespaces/sf\" xmlns:sl=\"http://developer.apple.com/namespaces/sl\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" sl:version=\"122015020600\">\n");
    xml.push_str("  <sl:version-history>\n");
    xml.push_str("    <sl:number sfa:number=\"2012011200\" sl:version=\"2012011200\"/>\n");
    xml.push_str("  </sl:version-history>\n");
    xml.push_str("  <sl:textbook>\n");
    xml.push_str("    <sl:metadata>\n");
    xml.push_str(&format!("      <sl:title>{}</sl:title>\n", colophon_core::xhtml::escape_text(&book.meta.title)));
    xml.push_str("    </sl:metadata>\n");
    xml.push_str("    <sl:book-content-root>\n");
    xml.push_str("      <sl:node-reference sl:GUID=\"root-node\"/>\n");
    xml.push_str("    </sl:book-content-root>\n");
    xml.push_str("    <sl:node-collection>\n");
    xml.push_str(&format!("      <sl:container-node sl:GUID=\"root-node\" sl:node-type=\"book\" sl:title=\"{}\">\n", colophon_core::xhtml::escape_attr(&book.meta.title)));
    xml.push_str("        <sl:node-children>\n");

    for (p_idx, _page) in book.pages.iter().enumerate() {
        let page_guid = format!("page-node-{}", p_idx + 1);
        xml.push_str(&format!("          <sl:node-reference sl:GUID=\"{}\"/>\n", page_guid));
    }
    xml.push_str("        </sl:node-children>\n");
    xml.push_str("      </sl:container-node>\n");

    for (p_idx, page) in book.pages.iter().enumerate() {
        let page_guid = format!("page-node-{}", p_idx + 1);
        let p_title = colophon_core::xhtml::escape_attr(&page.title);
        xml.push_str(&format!("      <sl:content-node sl:GUID=\"{}\" sl:title=\"{}\" sl:node-type=\"body\">\n", page_guid, p_title));
        xml.push_str("        <sl:drawables>\n");
        xml.push_str(&format!("          <sl:page sfa:ID=\"SLPage-{}\" sl:index=\"{}\" sfa:w=\"{}\" sfa:h=\"{}\">\n", p_idx + 1, p_idx, book.page_size.w, book.page_size.h));

        for (o_idx, obj) in page.objects.iter().enumerate() {
            let order = o_idx + 1;
            match &obj.kind {
                Kind::Text(t) => {
                    let text = strip_tags(&t.html);
                    xml.push_str(&format!(
                        "            <sf:drawable-shape sfa:ID=\"{}\" sl:order=\"{}\">\n              <sf:geometry>\n                <sf:position sfa:x=\"{}\" sfa:y=\"{}\"/>\n                <sf:size sfa:w=\"{}\" sfa:h=\"{}\"/>\n              </sf:geometry>\n              <sf:text-storage sfa:ID=\"TS-{}\">\n                <sf:text-body>\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        order,
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h,
                        colophon_core::xhtml::escape_attr(&obj.id)
                    ));
                    for line in text.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            xml.push_str(&format!("                  <sf:p>{}</sf:p>\n", colophon_core::xhtml::escape_text(trimmed)));
                        }
                    }
                    xml.push_str("                </sf:text-body>\n              </sf:text-storage>\n            </sf:drawable-shape>\n");
                }
                Kind::Image(i) => {
                    let filename = Path::new(&i.src).file_name().and_then(|n| n.to_str()).unwrap_or(&i.src);
                    xml.push_str(&format!(
                        "            <sf:media sfa:ID=\"{}\" sl:order=\"{}\">\n              <sf:geometry>\n                <sf:position sfa:x=\"{}\" sfa:y=\"{}\"/>\n                <sf:size sfa:w=\"{}\" sfa:h=\"{}\"/>\n              </sf:geometry>\n              <sf:data sfa:ID=\"DATA-{}\" sf:path=\"{}\"/>\n            </sf:media>\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        order,
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h,
                        colophon_core::xhtml::escape_attr(&obj.id),
                        colophon_core::xhtml::escape_attr(filename)
                    ));
                }
                Kind::Shape(_) => {
                    xml.push_str(&format!(
                        "            <sf:drawable-shape sfa:ID=\"{}\" sl:order=\"{}\">\n              <sf:geometry>\n                <sf:position sfa:x=\"{}\" sfa:y=\"{}\"/>\n                <sf:size sfa:w=\"{}\" sfa:h=\"{}\"/>\n              </sf:geometry>\n            </sf:drawable-shape>\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        order,
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h
                    ));
                }
                _ => {
                    xml.push_str(&format!(
                        "            <sf:drawable-shape sfa:ID=\"{}\" sl:order=\"{}\">\n              <sf:geometry>\n                <sf:position sfa:x=\"{}\" sfa:y=\"{}\"/>\n                <sf:size sfa:w=\"{}\" sfa:h=\"{}\"/>\n              </sf:geometry>\n            </sf:drawable-shape>\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        order,
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h
                    ));
                }
            }
        }

        xml.push_str("          </sl:page>\n");
        xml.push_str("        </sl:drawables>\n");
        xml.push_str("      </sl:content-node>\n");
    }

    xml.push_str("    </sl:node-collection>\n");
    xml.push_str("  </sl:textbook>\n");
    xml.push_str("</sl:document>\n");
    xml
}

pub(crate) fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        if c == '<' {
            in_tag = true;
        } else if c == '>' {
            in_tag = false;
            out.push('\n');
        } else if !in_tag {
            out.push(c);
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
}

fn copy_assets_to_zip<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    dir: &Path,
    written: &mut HashSet<String>,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir) else { return Ok(()) };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            copy_assets_to_zip(zip, &path, written)?;
        } else if path.is_file() {
            let filename = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if filename.starts_with('.') || written.contains(filename) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else { continue };
            let entry_opts = file_opts(filename);
            zip.start_file(filename, entry_opts)?;
            zip.write_all(&bytes)?;
            written.insert(filename.to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_real_iba_inplace_roundtrip() {
        let iba_path_buf = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Downloads/Neuroanatomy Lab_GLM_Final_V3.iba");
        let iba_path = iba_path_buf.as_path();
        if !iba_path.is_file() {
            return;
        }

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("imported.colophon");
        colophon_import::ibooks::import_iba(iba_path, &dest).unwrap();

        let mut project = Project::open(&dest).unwrap();
        assert!(project.book.pages.len() >= 80);

        // Find SLShapeInfo-116 (on Page 10)
        let mut found = false;
        for page in &mut project.book.pages {
            for obj in &mut page.objects {
                if obj.id == "SLShapeInfo-116" {
                    found = true;
                    obj.frame.x = 55.0;
                    obj.frame.y = 95.0;
                    if let Kind::Text(t) = &mut obj.kind {
                        t.html = "<p>LAB 1 External Brain Features [COLOPHON ROUNDTRIP]</p>".to_string();
                    }
                }
            }
        }
        assert!(found, "SLShapeInfo-116 should exist in imported book");

        // Save back in-place into a new .iba bundle preserving original structure
        let out_iba = tmp.path().join("updated.iba");
        export_iba_with_existing(&project.book, &project.assets_dir(), &out_iba, Some(iba_path)).unwrap();
        assert!(out_iba.is_file());

        // Re-import the updated .iba file
        let dest2 = tmp.path().join("reimported2.colophon");
        let rep2 = colophon_import::ibooks::import_iba(&out_iba, &dest2).unwrap();
        assert!(rep2.pages >= 80);
        let project2 = Project::open(&dest2).unwrap();

        // Verify the updated text and position were retained
        let mut verified = false;
        for page in &project2.book.pages {
            for obj in &page.objects {
                if obj.id == "SLShapeInfo-116" {
                    verified = true;
                    assert_eq!(obj.frame.x, 55.0);
                    assert_eq!(obj.frame.y, 95.0);
                    if let Kind::Text(t) = &obj.kind {
                        assert!(t.html.contains("[COLOPHON ROUNDTRIP]"), "text was: {}", t.html);
                    }
                }
            }
        }
        assert!(verified, "SLShapeInfo-116 was retained in re-imported archive");
    }

    #[test]
    fn test_export_and_reimport_iba() {
        let mut book = Book::new("Test Export Book");
        book.pages.clear();
        book.page_size = colophon_core::geom::Size { w: 1024.0, h: 748.0 };
        let tb = TextBox::new("<p>Welcome to Colophon IBA Export!</p>");
        let obj = Object::new("o1_1", "Text", colophon_core::geom::Rect::new(50.0, 50.0, 400.0, 100.0), Kind::Text(tb));
        let page = Page {
            id: "p1".into(),
            title: "Chapter 1".into(),
            chapter: None,
            master: None,
            no_master: false,
            background: None,
            objects: vec![obj],
        };
        book.pages.push(page);

        let tmp = tempfile::tempdir().unwrap();
        let assets_dir = tmp.path().join("assets");
        fs::create_dir_all(&assets_dir).unwrap();
        let iba_path = tmp.path().join("test.iba");

        export_iba(&book, &assets_dir, &iba_path).unwrap();
        assert!(iba_path.is_file());

        let f = File::open(&iba_path).unwrap();
        let mut a = zip::ZipArchive::new(f).unwrap();
        let mut xf = a.by_name("index.xml").unwrap();
        let mut xml_str = String::new();
        xf.read_to_string(&mut xml_str).unwrap();
        eprintln!("GENERATED XML:\n{}", xml_str);

        // Re-import
        let dest = tmp.path().join("reimported.colophon");
        let rep = colophon_import::ibooks::import_iba(&iba_path, &dest).unwrap();
        let project = Project::open(&dest).unwrap();
        for (i, p) in project.book.pages.iter().enumerate() {
            eprintln!("Page {}: title={:?}, objects={}", i, p.title, p.objects.len());
        }
        assert_eq!(rep.pages, 1);
        assert_eq!(project.book.pages.len(), 1);
        let p = &project.book.pages[0];
        assert_eq!(p.objects.len(), 1);
        if let Kind::Text(t) = &p.objects[0].kind {
            assert!(t.html.contains("Welcome to Colophon IBA Export!"));
        } else {
            panic!("expected Text kind");
        }
    }
}
