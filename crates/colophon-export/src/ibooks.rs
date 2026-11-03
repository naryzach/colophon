//! Apple iBooks (.ibooks) exporter.
//!
//! Produces an Apple Books (.ibooks) package containing:
//! - `mimetype`: `application/x-ibooks+zip` (stored uncompressed as the first entry).
//! - `META-INF/container.xml`: pointing to `EPUB/package.opf`.
//! - `META-INF/com.apple.ibooks.display-options.xml`: display options for Apple Books (fixed-layout, interactive, specified-fonts).
//! - `iTunesMetadata.plist`: metadata plist with book title, author, and book info.
//! - `iTunesArtwork`: cover image if book has a cover.
//! - The full EPUB fixed-layout package (pages, css, js runtime, assets).

use colophon_core::*;
use colophon_epub::{export, ExportOptions, ExportReport, Sink};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

use crate::{io_err, Result};

pub struct IbooksZipSink<W: Write + Seek> {
    zip: zip::ZipWriter<W>,
}

impl<W: Write + Seek> IbooksZipSink<W> {
    pub fn new(w: W) -> Result<Self> {
        let mut zip = zip::ZipWriter::new(w);
        let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored)?;
        zip.write_all(b"application/x-ibooks+zip")?;
        Ok(Self { zip })
    }

    pub fn finish(self) -> Result<W> {
        Ok(self.zip.finish()?)
    }
}

fn opts(compress: bool, size: u64) -> SimpleFileOptions {
    let method = if compress { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
    SimpleFileOptions::default().compression_method(method).large_file(size >= 0xFFFF_FFFF)
}

impl<W: Write + Seek> Sink for IbooksZipSink<W> {
    fn put_text(&mut self, path: &str, text: &str) -> colophon_epub::Result<()> {
        self.zip.start_file(path, opts(true, text.len() as u64)).map_err(colophon_epub::Error::Zip)?;
        self.zip.write_all(text.as_bytes()).map_err(|e| colophon_epub::Error::Io { path: PathBuf::from(path), source: e })
    }

    fn put_file(&mut self, path: &str, src: &Path, compress: bool) -> colophon_epub::Result<u64> {
        let mut f = File::open(src).map_err(|e| colophon_epub::Error::Io { path: src.to_path_buf(), source: e })?;
        let len = f.metadata().map_err(|e| colophon_epub::Error::Io { path: src.to_path_buf(), source: e })?.len();
        self.zip.start_file(path, opts(compress, len)).map_err(colophon_epub::Error::Zip)?;
        io::copy(&mut f, &mut self.zip).map_err(|e| colophon_epub::Error::Io { path: src.to_path_buf(), source: e })
    }
}

pub fn export_ibooks(book: &Book, assets_dir: &Path, out: &Path) -> Result<ExportReport> {
    export_ibooks_with_existing(book, assets_dir, out, None)
}

pub fn export_ibooks_with_existing(book: &Book, assets_dir: &Path, out: &Path, existing_source: Option<&Path>) -> Result<ExportReport> {
    // If output is specifically named .iba, export as iBooks Author authoring bundle
    if out.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("iba")) {
        crate::iba::export_iba_with_existing(book, assets_dir, out, existing_source)?;
        let mut rep = ExportReport::default();
        rep.pages = book.pages.len();
        return Ok(rep);
    }

    let existing_path = existing_source.filter(|p| p.is_file()).or_else(|| if out.is_file() { Some(out) } else { None });

    if let Some(ep) = existing_path {
        if is_authentic_ibooks_package(ep) {
            return update_ibooks_package(book, assets_dir, out, ep);
        }
    }

    let file = File::create(out).map_err(io_err(out))?;
    let mut sink = IbooksZipSink::new(file)?;

    // 1. Export the EPUB content package
    let options = ExportOptions::default();
    let report = export(book, assets_dir, &mut sink, &options)?;

    // 2. iTunesMetadata.plist
    let mut plist = String::new();
    plist.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    plist.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    plist.push_str("<plist version=\"1.0\">\n<dict>\n");
    plist.push_str(&format!("  <key>itemName</key>\n  <string>{}</string>\n", colophon_core::xhtml::escape_text(&book.meta.title)));
    plist.push_str(&format!("  <key>playlistName</key>\n  <string>{}</string>\n", colophon_core::xhtml::escape_text(&book.meta.title)));
    let authors = book.meta.authors.join(", ");
    if !authors.is_empty() {
        plist.push_str(&format!("  <key>artistName</key>\n  <string>{}</string>\n", colophon_core::xhtml::escape_text(&authors)));
    }
    plist.push_str("  <key>genre</key>\n  <string>Reference</string>\n");
    plist.push_str("  <key>book-info</key>\n  <dict>\n");
    plist.push_str("    <key>mime-type</key>\n    <string>application/x-ibooks+zip</string>\n");
    plist.push_str("  </dict>\n");
    plist.push_str("</dict>\n</plist>\n");
    sink.put_text("iTunesMetadata.plist", &plist).map_err(crate::Error::Epub)?;

    // 3. iTunesArtwork (cover)
    if let Some(cover_path) = &book.cover {
        let src = assets_dir.join(cover_path);
        if src.is_file() {
            let _ = sink.put_file("iTunesArtwork", &src, false);
        }
    }

    sink.finish()?;
    Ok(report)
}

fn is_authentic_ibooks_package(p: &Path) -> bool {
    let Ok(f) = File::open(p) else { return false };
    let Ok(mut zip) = zip::ZipArchive::new(f) else { return false };
    let has_ibooks_mime = if let Ok(mut m) = zip.by_name("mimetype") {
        let mut s = String::new();
        m.read_to_string(&mut s).is_ok() && s.contains("application/x-ibooks+zip")
    } else {
        false
    };
    let has_ops = zip.by_name("OPS/package.opf").is_ok() || zip.by_name("OPS/content1.xhtml").is_ok();
    has_ibooks_mime || has_ops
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

fn update_ibooks_package(book: &Book, assets_dir: &Path, out: &Path, existing_path: &Path) -> Result<ExportReport> {
    let f_in = File::open(existing_path).map_err(io_err(existing_path))?;
    let mut archive = zip::ZipArchive::new(f_in)?;

    let f_out = File::create(out).map_err(io_err(out))?;
    let mut zip = zip::ZipWriter::new(f_out);

    let mut written_names = HashSet::new();

    // 1. mimetype: MUST be first entry and stored uncompressed
    let stored_opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("mimetype", stored_opts)?;
    zip.write_all(b"application/x-ibooks+zip")?;
    written_names.insert("mimetype".to_string());

    // 2. Iterate through existing archive entries
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if written_names.contains(&name) || name.is_empty() {
            continue;
        }

        if entry.is_dir() {
            let _ = zip.add_directory(&name, SimpleFileOptions::default());
            continue;
        }

        if name.starts_with("OPS/content") && name.ends_with(".xhtml") {
            let mut xhtml = String::new();
            if entry.read_to_string(&mut xhtml).is_ok() {
                let updated = update_ibooks_xhtml(&xhtml, book);
                let deflated_opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
                zip.start_file(&name, deflated_opts)?;
                zip.write_all(updated.as_bytes())?;
                written_names.insert(name);
                continue;
            }
        } else if name.starts_with("OPS/assets/css/content") && name.ends_with("-paginated.css") {
            let mut css = String::new();
            if entry.read_to_string(&mut css).is_ok() {
                let updated = update_ibooks_paginated_css(&css, book);
                let deflated_opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
                zip.start_file(&name, deflated_opts)?;
                zip.write_all(updated.as_bytes())?;
                written_names.insert(name);
                continue;
            }
        }

        // Untouched entry: stream directly with appropriate compression method
        let entry_opts = file_opts(&name);
        zip.start_file(&name, entry_opts)?;
        io::copy(&mut entry, &mut zip)?;
        written_names.insert(name);
    }

    // 3. Copy any newly added assets from assets_dir into OPS/assets/images/
    if assets_dir.is_dir() {
        copy_new_ibooks_assets(&mut zip, assets_dir, &mut written_names)?;
    }

    zip.finish()?;

    let mut report = ExportReport::default();
    report.pages = book.pages.len();
    Ok(report)
}

fn update_ibooks_xhtml(xhtml: &str, book: &Book) -> String {
    let mut updated = xhtml.to_string();

    for page in &book.pages {
        for obj in &page.objects {
            let slot_id = obj.tags.iter().find_map(|t| t.strip_prefix("slot:")).unwrap_or(&obj.id);
            if let Kind::Text(tb) = &obj.kind {
                let div_pattern = format!("id=\"{slot_id}-div\"");
                let id_pattern = format!("id=\"{slot_id}\"");
                if let Some(pos) = updated.find(&div_pattern).or_else(|| updated.find(&id_pattern)) {
                    if let Some(p_rel) = updated[pos..].find("<p") {
                        let p_start = pos + p_rel;
                        if let Some(gt) = updated[p_start..].find('>') {
                            let content_start = p_start + gt + 1;
                            if let Some(p_end) = updated[content_start..].find("</p>") {
                                let actual_end = content_start + p_end;
                                let plain = crate::iba::strip_tags(&tb.html);
                                let trimmed = plain.trim();
                                if !trimmed.is_empty() {
                                    let escaped = colophon_core::xhtml::escape_text(trimmed);
                                    updated.replace_range(content_start..actual_end, &escaped);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    updated
}

fn update_ibooks_paginated_css(css: &str, book: &Book) -> String {
    let mut updated = css.to_string();
    for page in &book.pages {
        for obj in &page.objects {
            let slot_id = obj.tags.iter().find_map(|t| t.strip_prefix("slot:")).unwrap_or(&obj.id);
            let slot_marker = format!("::slot({slot_id})");
            if let Some(pos) = updated.find(&slot_marker) {
                if let Some(brace_start) = updated[pos..].find('{') {
                    if let Some(brace_end) = updated[pos + brace_start..].find('}') {
                        let full_start = pos;
                        let full_end = pos + brace_start + brace_end + 1;
                        let mut block = updated[full_start..full_end].to_string();
                        block = replace_css_prop(&block, "left", &format!("{:.3}pt", obj.frame.x));
                        block = replace_css_prop(&block, "top", &format!("{:.3}pt", obj.frame.y));
                        block = replace_css_prop(&block, "width", &format!("{:.3}pt", obj.frame.w));
                        block = replace_css_prop(&block, "height", &format!("{:.3}pt", obj.frame.h));
                        updated.replace_range(full_start..full_end, &block);
                    }
                }
            }
        }
    }
    updated
}

fn replace_css_prop(block: &str, prop: &str, new_val: &str) -> String {
    let target = format!("{prop}:");
    if let Some(pos) = block.find(&target) {
        if let Some(semi) = block[pos..].find(';') {
            let mut out = block[..pos + target.len()].to_string();
            out.push(' ');
            out.push_str(new_val);
            out.push_str(&block[pos + semi..]);
            return out;
        }
    }
    block.to_string()
}

fn copy_new_ibooks_assets<W: Write + Seek>(zip: &mut zip::ZipWriter<W>, assets_dir: &Path, written_names: &mut HashSet<String>) -> Result<()> {
    fn walk_dir<W: Write + Seek>(zip: &mut zip::ZipWriter<W>, dir: &Path, base: &Path, written: &mut HashSet<String>) -> Result<()> {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk_dir(zip, &p, base, written)?;
                } else if p.is_file() {
                    if let Ok(rel) = p.strip_prefix(base) {
                        let rel_str = rel.to_string_lossy().replace('\\', "/");
                        let dest_name = if rel_str.starts_with("OPS/") {
                            rel_str
                        } else {
                            format!("OPS/assets/images/{rel_str}")
                        };
                        if !written.contains(&dest_name) {
                            let opts = file_opts(&dest_name);
                            if zip.start_file(&dest_name, opts).is_ok() {
                                if let Ok(mut f) = File::open(&p) {
                                    let _ = io::copy(&mut f, zip);
                                    written.insert(dest_name);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
    walk_dir(zip, assets_dir, assets_dir, written_names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn test_export_ibooks_package() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("test.ibooks");
        let assets_dir = dir.path().join("assets");
        std::fs::create_dir_all(&assets_dir).unwrap();

        let mut book = Book::new("Test iBook");
        book.meta.authors = vec!["Jane Doe".into()];

        let rep = export_ibooks(&book, &assets_dir, &out).unwrap();
        assert_eq!(rep.pages, 1);

        let file = File::open(&out).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();

        // 1. mimetype is stored and is application/x-ibooks+zip
        {
            let mut mime = zip.by_index(0).unwrap();
            assert_eq!(mime.name(), "mimetype");
            assert_eq!(mime.compression(), zip::CompressionMethod::Stored);
            let mut mime_str = String::new();
            mime.read_to_string(&mut mime_str).unwrap();
            assert_eq!(mime_str, "application/x-ibooks+zip");
        }

        // 2. iTunesMetadata.plist
        {
            let mut plist = zip.by_name("iTunesMetadata.plist").unwrap();
            let mut plist_str = String::new();
            plist.read_to_string(&mut plist_str).unwrap();
            assert!(plist_str.contains("Test iBook"));
            assert!(plist_str.contains("Jane Doe"));
            assert!(plist_str.contains("application/x-ibooks+zip"));
        }

        // 3. display-options.xml
        {
            let mut disp = zip.by_name("META-INF/com.apple.ibooks.display-options.xml").unwrap();
            let mut disp_str = String::new();
            disp.read_to_string(&mut disp_str).unwrap();
            assert!(disp_str.contains("fixed-layout"));
        }
    }
}
