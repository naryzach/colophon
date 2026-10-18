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
use std::fs::File;
use std::io::{self, Seek, Write};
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
    // If output is specifically named .iba, export as iBooks Author authoring bundle
    if out.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("iba")) {
        crate::iba::export_iba(book, assets_dir, out)?;
        let mut rep = ExportReport::default();
        rep.pages = book.pages.len();
        return Ok(rep);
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
