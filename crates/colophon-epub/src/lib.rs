//! EPUB 3 fixed-layout export.
//!
//! ```text
//! mimetype
//! META-INF/container.xml, com.apple.ibooks.display-options.xml
//! EPUB/package.opf, nav.xhtml
//! EPUB/pages/<page-id>.xhtml
//! EPUB/css/colophon.css, book.css      EPUB/js/colophon.js (only if a page needs it)
//! EPUB/assets/...                      only the assets the book actually uses
//! ```

pub mod package;
pub mod render;

use colophon_core::*;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Seek, Write};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
}

pub type Result<T> = std::result::Result<T, Error>;

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io { path: path.to_path_buf(), source }
}

#[derive(Debug, Default, Clone)]
pub struct ExportOptions {
    /// Fixed `dcterms:modified` value (for reproducible builds and tests).
    pub modified: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ExportReport {
    pub pages: usize,
    pub assets: usize,
    pub asset_bytes: u64,
    /// Problems that did not stop the export (missing assets, unsafe paths).
    pub warnings: Vec<String>,
}

/// Where exported files go.
pub trait Sink {
    fn put_text(&mut self, path: &str, text: &str) -> Result<()>;
    /// Copies a file; `compress` is false for formats that are already compressed.
    fn put_file(&mut self, path: &str, src: &Path, compress: bool) -> Result<u64>;
}

pub struct ZipSink<W: Write + Seek> {
    zip: zip::ZipWriter<W>,
}

impl<W: Write + Seek> ZipSink<W> {
    /// Starts an EPUB container (the `mimetype` entry must come first and be stored).
    pub fn new(w: W) -> Result<Self> {
        let mut zip = zip::ZipWriter::new(w);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored)?;
        zip.write_all(b"application/epub+zip").map_err(io_err(Path::new("mimetype")))?;
        Ok(Self { zip })
    }

    pub fn finish(self) -> Result<W> {
        Ok(self.zip.finish()?)
    }
}

fn opts(compress: bool, size: u64) -> zip::write::SimpleFileOptions {
    let method = if compress { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
    zip::write::SimpleFileOptions::default().compression_method(method).large_file(size >= 0xFFFF_FFFF)
}

impl<W: Write + Seek> Sink for ZipSink<W> {
    fn put_text(&mut self, path: &str, text: &str) -> Result<()> {
        self.zip.start_file(path, opts(true, text.len() as u64))?;
        self.zip.write_all(text.as_bytes()).map_err(io_err(Path::new(path)))
    }

    fn put_file(&mut self, path: &str, src: &Path, compress: bool) -> Result<u64> {
        let mut f = File::open(src).map_err(io_err(src))?;
        let len = f.metadata().map_err(io_err(src))?.len();
        self.zip.start_file(path, opts(compress, len))?;
        io::copy(&mut f, &mut self.zip).map_err(io_err(src))
    }
}

/// Writes the unpacked package to a folder (for previews and debugging).
pub struct DirSink {
    root: PathBuf,
}

impl DirSink {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn target(&self, path: &str) -> Result<PathBuf> {
        let t = self.root.join(path);
        if let Some(parent) = t.parent() {
            fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        Ok(t)
    }
}

impl Sink for DirSink {
    fn put_text(&mut self, path: &str, text: &str) -> Result<()> {
        let t = self.target(path)?;
        fs::write(&t, text).map_err(io_err(&t))
    }

    fn put_file(&mut self, path: &str, src: &Path, _compress: bool) -> Result<u64> {
        let t = self.target(path)?;
        fs::copy(src, &t).map_err(io_err(src))
    }
}

pub fn export_epub(book: &Book, assets_dir: &Path, out: &Path, options: &ExportOptions) -> Result<ExportReport> {
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let file = File::create(out).map_err(io_err(out))?;
    let mut sink = ZipSink::new(io::BufWriter::new(file))?;
    let report = export(book, assets_dir, &mut sink, options)?;
    sink.finish()?.flush().map_err(io_err(out))?;
    Ok(report)
}

pub fn export_dir(book: &Book, assets_dir: &Path, out_dir: &Path, options: &ExportOptions) -> Result<ExportReport> {
    let mut sink = DirSink::new(out_dir);
    sink.put_text("mimetype", "application/epub+zip")?;
    export(book, assets_dir, &mut sink, options)
}

/// A relative asset path is safe when it stays inside the assets folder.
fn safe_asset(p: &str) -> bool {
    !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)))
}

pub fn export(book: &Book, assets_dir: &Path, sink: &mut dyn Sink, options: &ExportOptions) -> Result<ExportReport> {
    let mut report = ExportReport::default();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut scripted: BTreeSet<String> = BTreeSet::new();
    let mut uses_runtime = false;
    let ropts = render::RenderOptions::export();

    if let Some(c) = &book.cover {
        used.insert(c.clone());
    }
    for (i, page) in book.pages.iter().enumerate() {
        let body = render::render_page(book, page, &ropts);
        used.extend(body.collected.assets.iter().cloned());
        uses_runtime |= body.collected.runtime;
        // EPUB 3 requires the `scripted` property on every page that contains a <script>,
        // which includes the pages that load the Colophon runtime.
        if body.collected.scripted || body.collected.runtime {
            scripted.insert(page.id.clone());
        }
        let xhtml = package::page_xhtml(book, page, i, &body);
        sink.put_text(&format!("EPUB/pages/{}.xhtml", page.id), &xhtml)?;
        report.pages += 1;
    }

    let css = package::book_css(book, &mut used);

    // Copy every asset that is in use; anything missing or unsafe is reported, not fatal.
    let mut manifest = vec![];
    for (n, path) in used.iter().enumerate() {
        if !safe_asset(path) {
            report.warnings.push(format!("skipped asset with unsafe path: {path:?}"));
            continue;
        }
        let src = assets_dir.join(path);
        if !src.is_file() {
            report.warnings.push(format!("missing asset: {path}"));
            continue;
        }
        let compress = matches!(colophon_core::assets::kind_of(path), assets::AssetKind::Other)
            || path.to_ascii_lowercase().ends_with(".svg");
        report.asset_bytes += sink.put_file(&format!("EPUB/assets/{path}"), &src, compress)?;
        manifest.push(package::ManifestAsset { path: path.clone(), id: format!("a{n}") });
        report.assets += 1;
    }

    let modified = options.modified.clone().unwrap_or_else(package::iso_utc_now);
    sink.put_text("META-INF/container.xml", package::CONTAINER_XML)?;
    sink.put_text("META-INF/com.apple.ibooks.display-options.xml", package::APPLE_DISPLAY_OPTIONS)?;
    sink.put_text("EPUB/package.opf", &package::package_opf(book, &manifest, &scripted, &modified, uses_runtime))?;
    sink.put_text("EPUB/nav.xhtml", &package::nav_xhtml(book))?;
    sink.put_text("EPUB/css/colophon.css", package::CSS)?;
    sink.put_text("EPUB/css/book.css", &css)?;
    if uses_runtime || !book.js.is_empty() {
        sink.put_text("EPUB/js/colophon.js", package::JS)?;
    }
    if !book.js.is_empty() {
        sink.put_text("EPUB/js/book.js", &book.js)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};

    fn demo() -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::create(dir.path().join("b.colophon"), "Export Test").unwrap();
        p.book.meta.authors = vec!["A. Author".into()];
        let src = dir.path().join("pic.png");
        fs::write(&src, b"\x89PNG fake").unwrap();
        let asset = p.add_asset(&src).unwrap();
        let id = p.book.new_id("o");
        let mut img = Object::new(id, "img", Rect::new(0.0, 0.0, 100.0, 100.0), Kind::Image(ImageBox::new(asset)));
        img.alt = "A picture".into();
        p.book.pages[0].objects.push(img);
        p.book.pages[0].chapter = Some("Chapter One".into());
        p.save().unwrap();
        (dir, p)
    }

    #[test]
    fn epub_has_the_required_structure() {
        let (_dir, p) = demo();
        let mut buf = Cursor::new(Vec::new());
        let mut sink = ZipSink::new(&mut buf).unwrap();
        let rep = export(&p.book, &p.assets_dir(), &mut sink, &ExportOptions { modified: Some("2026-01-01T00:00:00Z".into()) }).unwrap();
        sink.finish().unwrap();
        assert_eq!(rep.pages, 1);
        assert_eq!(rep.assets, 1);
        assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);

        let mut z = zip::ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        assert_eq!(z.by_index(0).unwrap().name(), "mimetype");
        assert_eq!(z.by_index(0).unwrap().compression(), zip::CompressionMethod::Stored);
        let mut opf = String::new();
        z.by_name("EPUB/package.opf").unwrap().read_to_string(&mut opf).unwrap();
        assert!(opf.contains("pre-paginated"));
        assert!(opf.contains("assets/images/pic.png"));
        assert!(!opf.contains("js-colophon"), "static pages ship no script");
        let mut nav = String::new();
        z.by_name("EPUB/nav.xhtml").unwrap().read_to_string(&mut nav).unwrap();
        assert!(nav.contains("Chapter One"));
        let mut page = String::new();
        z.by_name(&format!("EPUB/pages/{}.xhtml", p.book.pages[0].id)).unwrap().read_to_string(&mut page).unwrap();
        assert!(page.contains("../assets/images/pic.png"));
        assert!(page.contains("width=1024, height=768"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn missing_assets_are_reported_not_fatal() {
        let (_dir, mut p) = demo();
        let id = p.book.new_id("o");
        p.book.pages[0].objects.push(Object::new(id, "x", Rect::new(0.0, 0.0, 10.0, 10.0), Kind::Image(ImageBox::new("images/ghost.png"))));
        let mut sink = DirSink::new(_dir.path().join("out"));
        let rep = export(&p.book, &p.assets_dir(), &mut sink, &ExportOptions::default()).unwrap();
        assert!(rep.warnings.iter().any(|w| w.contains("ghost.png")));
    }

    #[test]
    fn traversal_is_refused() {
        assert!(!safe_asset("../secret.txt"));
        assert!(!safe_asset("/etc/passwd"));
        assert!(safe_asset("images/a.png"));
    }

    #[test]
    fn book_js_is_exported() {
        let (_dir, mut p) = demo();
        p.book.js = "console.log('global book js');".into();
        let mut buf = Cursor::new(Vec::new());
        let mut sink = ZipSink::new(&mut buf).unwrap();
        let _ = export(&p.book, &p.assets_dir(), &mut sink, &ExportOptions::default()).unwrap();
        sink.finish().unwrap();

        let mut z = zip::ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        let mut book_js = String::new();
        z.by_name("EPUB/js/book.js").unwrap().read_to_string(&mut book_js).unwrap();
        assert!(book_js.contains("global book js"));

        let mut page = String::new();
        z.by_name(&format!("EPUB/pages/{}.xhtml", p.book.pages[0].id)).unwrap().read_to_string(&mut page).unwrap();
        assert!(page.contains("<script type=\"text/javascript\" src=\"../js/book.js\"></script>"));

        let mut opf = String::new();
        z.by_name("EPUB/package.opf").unwrap().read_to_string(&mut opf).unwrap();
        assert!(opf.contains("js-book"));
        assert!(opf.contains("properties=\"scripted\""));
    }
}
