//! iBooks Author (.iba) exporter.
//!
//! Produces an .iba package archive containing:
//! - `index.xml`: XML document containing chapters, pages, paragraphs and asset references.
//! - `buildVersionHistory.plist`: Version history plist.
//! - Asset files (images, audio, video) placed at the archive root.

use colophon_core::*;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::{io_err, Result};

pub fn export_iba(book: &Book, assets_dir: &Path, out: &Path) -> Result<()> {
    // If output file exists, we can read any existing non-index.xml files to preserve them
    let mut existing_files: Vec<(String, Vec<u8>)> = Vec::new();
    if out.is_file() {
        if let Ok(f) = File::open(out) {
            if let Ok(mut archive) = zip::ZipArchive::new(f) {
                for i in 0..archive.len() {
                    if let Ok(mut entry) = archive.by_index(i) {
                        let name = entry.name().to_string();
                        if name != "index.xml" && !name.is_empty() {
                            let mut buf = Vec::new();
                            if std::io::Read::read_to_end(&mut entry, &mut buf).is_ok() {
                                existing_files.push((name, buf));
                            }
                        }
                    }
                }
            }
        }
    }

    let file = File::create(out).map_err(io_err(out))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    // 1. buildVersionHistory.plist (if not already preserved)
    let has_plist = existing_files.iter().any(|(n, _)| n == "buildVersionHistory.plist");
    if !has_plist {
        zip.start_file("buildVersionHistory.plist", opts)?;
        zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
	<string>2.6</string>
</array>
</plist>"#)?;
    }

    // 2. index.xml
    zip.start_file("index.xml", opts)?;
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<sl:document xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\" xmlns:sf=\"http://developer.apple.com/namespaces/sf\" xmlns:sl=\"http://developer.apple.com/namespaces/sl\">\n");
    xml.push_str("  <sl:metadata>\n");
    xml.push_str(&format!("    <sl:title>{}</sl:title>\n", colophon_core::xhtml::escape_text(&book.meta.title)));
    xml.push_str("  </sl:metadata>\n");
    xml.push_str("  <sl:body>\n");

    for page in &book.pages {
        xml.push_str(&format!("    <sl:page id=\"{}\" title=\"{}\">\n", colophon_core::xhtml::escape_attr(&page.id), colophon_core::xhtml::escape_attr(&page.title)));
        for obj in &page.objects {
            match &obj.kind {
                Kind::Text(t) => {
                    let text = strip_tags(&t.html);
                    for line in text.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            xml.push_str(&format!("      <p>{}</p>\n", colophon_core::xhtml::escape_text(trimmed)));
                        }
                    }
                }
                Kind::Image(i) => {
                    let filename = Path::new(&i.src).file_name().and_then(|n| n.to_str()).unwrap_or(&i.src);
                    xml.push_str(&format!("      <sl:image src=\"{}\"/>\n", colophon_core::xhtml::escape_attr(filename)));
                }
                _ => {}
            }
        }
        xml.push_str("    </sl:page>\n");
    }

    xml.push_str("  </sl:body>\n");
    xml.push_str("</sl:document>\n");
    zip.write_all(xml.as_bytes())?;

    // 3. Write preserved existing files
    let mut written_names: HashSet<String> = HashSet::new();
    written_names.insert("index.xml".to_string());
    if !has_plist {
        written_names.insert("buildVersionHistory.plist".to_string());
    }

    for (name, data) in existing_files {
        if !written_names.contains(&name) {
            zip.start_file(&name, opts)?;
            zip.write_all(&data)?;
            written_names.insert(name);
        }
    }

    // 4. Assets: copy assets from assets_dir into root of the zip (or relative path)
    if assets_dir.is_dir() {
        copy_assets_to_zip(&mut zip, assets_dir, &mut written_names, opts)?;
    }

    zip.finish()?;
    Ok(())
}

fn strip_tags(html: &str) -> String {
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
    opts: SimpleFileOptions,
) -> Result<()> {
    let Ok(entries) = fs::read_dir(dir) else { return Ok(()) };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            copy_assets_to_zip(zip, &path, written, opts)?;
        } else if path.is_file() {
            let filename = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if filename.starts_with('.') || written.contains(filename) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else { continue };
            zip.start_file(filename, opts)?;
            zip.write_all(&bytes)?;
            written.insert(filename.to_string());
        }
    }
    Ok(())
}
