//! iBooks Author (.iba) exporter.
//!
//! Produces an .iba package archive containing:
//! - `index.xml`: XML document containing chapters, pages, paragraphs and asset references.
//! - `buildVersionHistory.plist`: Version history plist.
//! - Asset files (images, audio, video) placed at the archive root.

use colophon_core::*;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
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

    let has_existing_plist = if let Some(ep) = existing_path {
        if let Ok(f) = File::open(ep) {
            zip::ZipArchive::new(f).map(|mut a| a.by_name("buildVersionHistory.plist").is_ok()).unwrap_or(false)
        } else {
            false
        }
    } else {
        false
    };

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
                    xml.push_str(&format!(
                        "      <sl:text id=\"{}\" name=\"{}\" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\">\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        colophon_core::xhtml::escape_attr(&obj.name),
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h
                    ));
                    for line in text.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            xml.push_str(&format!("        <p>{}</p>\n", colophon_core::xhtml::escape_text(trimmed)));
                        }
                    }
                    xml.push_str("      </sl:text>\n");
                }
                Kind::Image(i) => {
                    let filename = Path::new(&i.src).file_name().and_then(|n| n.to_str()).unwrap_or(&i.src);
                    xml.push_str(&format!(
                        "      <sl:image id=\"{}\" name=\"{}\" src=\"{}\" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\"/>\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        colophon_core::xhtml::escape_attr(&obj.name),
                        colophon_core::xhtml::escape_attr(filename),
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h
                    ));
                }
                Kind::Shape(_) => {
                    xml.push_str(&format!(
                        "      <sl:shape id=\"{}\" name=\"{}\" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\"/>\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        colophon_core::xhtml::escape_attr(&obj.name),
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h
                    ));
                }
                other => {
                    let kind_name = other.label().to_ascii_lowercase();
                    xml.push_str(&format!(
                        "      <sl:object id=\"{}\" name=\"{}\" kind=\"{}\" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\"/>\n",
                        colophon_core::xhtml::escape_attr(&obj.id),
                        colophon_core::xhtml::escape_attr(&obj.name),
                        kind_name,
                        obj.frame.x, obj.frame.y, obj.frame.w, obj.frame.h
                    ));
                }
            }
        }
        xml.push_str("    </sl:page>\n");
    }

    xml.push_str("  </sl:body>\n");
    xml.push_str("</sl:document>\n");
    zip.write_all(xml.as_bytes())?;
    written_names.insert("index.xml".to_string());

    // 3. Assets: copy assets from assets_dir into root of the zip (or relative path)
    if assets_dir.is_dir() {
        copy_assets_to_zip(&mut zip, assets_dir, &mut written_names, opts)?;
    }

    // 4. Preserve any other existing files from the source archive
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
                                if zip.start_file(&name, opts).is_ok() {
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
