//! PDF importer.
//!
//! `colophon import pdf book.pdf my-book.colophon [--mode image|text]`
//!
//! Every PDF page becomes one Colophon page, sized from the PDF page (points to pixels at 96 dpi, scaled
//! down when huge; a book has one page size, so pages of another size are scaled to fit and centered).
//!
//! * **Image mode** (default): the page is drawn by `hayro` at twice the page size and placed as a locked
//!   picture. The page's text goes over it as an invisible, selectable text layer (a locked group), so
//!   search, copy and screen readers work and the picture can not be nudged by accident.
//! * **Text mode**: the page is rebuilt from its parts. Text becomes text boxes (lines are regrouped into
//!   paragraphs), embedded images become image objects, rectangles/lines/ellipses become shapes. Vector
//!   artwork that has no editable form is cut out of a rendering of the page and placed as a picture.
//!
//! In both modes the document title, author and language become the book metadata, the outline
//! (bookmarks) becomes the chapters, and link annotations become tap targets (`go_to_page`, `open_url`)
//! over the link rectangle. See `docs/importers/pdf.md` for the details and the library decision.

mod catalog;
mod collect;
mod layout;
mod page;
mod raster;
#[cfg(test)]
mod tests;

use crate::ImportReport;
use catalog::Catalog;
use colophon_core::*;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};
use page::{PageOut, Plan, Shared, Worker, process_page};
use raster::Assets;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

/// How the pages are imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfMode {
    /// A picture of each page with an invisible text layer on top.
    #[default]
    Image,
    /// Editable text boxes, images and shapes.
    Text,
}

impl std::str::FromStr for PdfMode {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "image" => Ok(PdfMode::Image),
            "text" => Ok(PdfMode::Text),
            other => Err(format!("unknown mode \"{other}\" (use \"image\" or \"text\")")),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PdfOptions {
    pub mode: PdfMode,
    /// Password for an encrypted file (most "protected" files open with the empty password).
    pub password: Option<String>,
    /// Image mode: pixels drawn per page pixel (2 = twice the page size).
    pub scale: f32,
    /// Width of a book page in px; by default the PDF's width in points x 96/72 (at most 2048 on the long side).
    pub page_width: Option<f32>,
    /// JPEG quality (1-100) for photographic pictures.
    pub jpeg_quality: u8,
    /// Worker threads; 0 picks a number from the machine.
    pub threads: usize,
}

impl Default for PdfOptions {
    fn default() -> Self {
        PdfOptions { mode: PdfMode::Image, password: None, scale: 2.0, page_width: None, jpeg_quality: 85, threads: 0 }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{0}")]
    NotPdf(String),
    #[error("the PDF is password protected; give the password with --password")]
    PasswordRequired,
    #[error("the password is wrong")]
    WrongPassword,
    #[error("the PDF uses an encryption method that is not supported ({0})")]
    UnsupportedEncryption(&'static str),
    #[error("the PDF has no pages")]
    Empty,
    #[error("{0}")]
    Msg(String),
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// The bytes of the PDF: mapped from disk when possible so a huge file is paged in on demand.
enum Bytes {
    Map(memmap2::Mmap),
    Mem(Vec<u8>),
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            Bytes::Map(m) => m,
            Bytes::Mem(v) => v,
        }
    }
}

fn open(src: &Path) -> Result<PdfData> {
    let io_err = |source| Error::Io { path: src.to_path_buf(), source };
    let mut file = File::open(src).map_err(io_err)?;
    if file.metadata().map_err(io_err)?.len() == 0 {
        return Err(Error::NotPdf("the file is empty".into()));
    }
    // SAFETY: the file is opened read-only and only read through this mapping. The one hazard of a mapping is
    // another process truncating the file while we read it; importing assumes the source is left alone.
    let bytes = match unsafe { memmap2::Mmap::map(&file) } {
        Ok(m) => Bytes::Map(m),
        Err(_) => {
            // Some file systems (network drives, cloud placeholders) refuse mappings.
            let mut v = Vec::new();
            file.read_to_end(&mut v).map_err(io_err)?;
            Bytes::Mem(v)
        }
    };
    let head = &bytes.as_ref()[..bytes.as_ref().len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return Err(Error::NotPdf("this does not look like a PDF file (no %PDF header)".into()));
    }
    Ok(Arc::new(bytes).into())
}

fn load(data: &PdfData, password: Option<&str>) -> Result<Pdf> {
    Pdf::new_with_password(data.clone(), password.unwrap_or("")).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
            if password.is_some_and(|p| !p.is_empty()) {
                Error::WrongPassword
            } else {
                Error::PasswordRequired
            }
        }
        LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => Error::UnsupportedEncryption("unknown algorithm"),
        LoadPdfError::Decryption(DecryptionError::InvalidEncryption) => Error::NotPdf("the PDF's encryption data is damaged".into()),
        LoadPdfError::Decryption(DecryptionError::MissingIDEntry) => Error::NotPdf("the encrypted PDF has no file identifier".into()),
        LoadPdfError::Invalid => Error::NotPdf("the file could not be read as a PDF (it is damaged or not a PDF)".into()),
    })
}

fn strip_pdf_suffix(t: &str) -> String {
    let t = t.trim();
    match t.len().checked_sub(4).and_then(|i| t.get(i..)) {
        Some(ext) if ext.eq_ignore_ascii_case(".pdf") => t[..t.len() - 4].trim_end().to_string(),
        _ => t.to_string(),
    }
}

fn warn(r: &mut ImportReport, msg: impl Into<String>) {
    let m = msg.into();
    if !r.warnings.contains(&m) && r.warnings.len() < 200 {
        r.warnings.push(m);
    }
}

fn count_objects(objs: &[Object]) -> usize {
    let mut n = 0;
    walk_all(objs, &mut |_| n += 1);
    n
}

fn assign_ids(objs: &mut [Object], counter: &mut u64) {
    for o in objs {
        *counter += 1;
        o.id = format!("o{counter}");
        if let Kind::Group(g) = &mut o.kind {
            assign_ids(&mut g.children, counter);
        }
    }
}

/// Imports `src` with the default options (image mode).
pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    import_with(src, dest, &PdfOptions::default())
}

/// Imports the PDF `src` into a new project folder `dest`.
pub fn import_with(src: &Path, dest: &Path, opts: &PdfOptions) -> Result<ImportReport> {
    let data = open(src)?;
    let pdf = load(&data, opts.password.as_deref())?;
    if pdf.pages().is_empty() {
        return Err(Error::Empty);
    }
    let created = !dest.exists();
    let result = run(src, dest, opts, &data, &pdf);
    if result.is_err() && created {
        // Leave nothing behind when the import fails half-way.
        let _ = fs::remove_dir_all(dest);
    }
    result
}

fn run(src: &Path, dest: &Path, opts: &PdfOptions, data: &PdfData, pdf: &Pdf) -> Result<ImportReport> {
    let mut report = ImportReport::default();
    let pages = pdf.pages();
    let n_pages = pages.len();
    let cat = Catalog::new(pdf);
    let info = cat.info(pdf);

    // ---- page size ----
    let mut sizes: BTreeMap<(i32, i32), (usize, usize)> = BTreeMap::new();
    for (i, p) in pages.iter().enumerate() {
        let (w, h) = p.render_dimensions();
        sizes.entry(((w * 2.0).round() as i32, (h * 2.0).round() as i32)).or_insert((0, i)).0 += 1;
    }
    // The most common size wins; ties go to the earliest page.
    let ((cw2, ch2), (_, _)) = sizes.iter().max_by(|a, b| a.1.0.cmp(&b.1.0).then(b.1.1.cmp(&a.1.1))).map(|(k, v)| (*k, *v)).unwrap_or(((1224, 1584), (0, 0)));
    let canon = (cw2 as f32 / 2.0, ch2 as f32 / 2.0);
    let mut px_per_pt = match opts.page_width {
        Some(w) if w >= 100.0 => w / canon.0,
        _ => 96.0 / 72.0,
    };
    let mut capped = false;
    if opts.page_width.is_none() && canon.0.max(canon.1) * px_per_pt > 2048.0 {
        px_per_pt = 2048.0 / canon.0.max(canon.1);
        capped = true;
    }
    let book = ((canon.0 * px_per_pt).round().max(1.0), (canon.1 * px_per_pt).round().max(1.0));
    let different = pages.iter().filter(|p| {
        let (w, h) = p.render_dimensions();
        (w - canon.0).abs() >= 0.75 || (h - canon.1).abs() >= 0.75
    });
    let n_different = different.count();
    if n_different > 0 {
        warn(&mut report, format!("{n_different} of {n_pages} pages are not {}x{} points like most of the book; they were scaled to fit the page and centered", canon.0, canon.1));
    }
    if capped {
        warn(&mut report, format!("the PDF pages are large ({}x{} points); the book page size was scaled down to {}x{} px", canon.0, canon.1, book.0, book.1));
    }

    let page_ids: Vec<String> = (1..=n_pages).map(|i| format!("p{i}")).collect();
    let plan = Plan { mode: opts.mode, book, canon, px_per_pt, scale: opts.scale.clamp(0.5, 4.0), jpeg_quality: opts.jpeg_quality.clamp(30, 100), page_ids: page_ids.clone() };

    // ---- project ----
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Imported PDF".into());
    // Some writers store the file name as the title.
    let title = info.title.clone().map(|t| strip_pdf_suffix(&t)).filter(|t| !t.is_empty()).unwrap_or(stem);
    let mut project = Project::create(dest, &title)?;
    let assets = Assets::new(project.assets_dir());
    let known: Mutex<HashMap<String, (String, bool)>> = Mutex::new(HashMap::new());
    let shared = Shared { plan: &plan, assets: &assets, known: &known };

    // ---- pages, in parallel ----
    let mut threads = if opts.threads > 0 { opts.threads } else { std::thread::available_parallelism().map_or(2, |n| n.get()).min(8) };
    // Every worker parses the file's cross-reference table again; keep that bounded for very large files.
    if opts.threads == 0 && data.as_ref().len() > 512 << 20 {
        threads = threads.min(3);
    }
    let threads = threads.min(n_pages).max(1);
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<PageOut>> = (0..n_pages).map(|_| None).collect();
    let password = opts.password.clone();
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel::<(usize, PageOut)>();
        for _ in 0..threads {
            let tx = tx.clone();
            let (next, shared, data, password) = (&next, &shared, data, &password);
            scope.spawn(move || {
                // `hayro` documents are not shared between threads: each worker opens its own view of the same bytes.
                let Ok(pdf) = load(data, password.as_deref()) else { return };
                let cat = Catalog::new(&pdf);
                let pages = pdf.pages();
                let mut wk = Worker::new();
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= pages.len() {
                        break;
                    }
                    let out = process_page(shared, &mut wk, &cat, &pages[i], i);
                    if tx.send((i, out)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, out) in rx {
            results[i] = Some(out);
        }
    });

    // ---- assemble ----
    let mut book_out = Book::new(&title);
    book_out.pages.clear();
    book_out.page_size = Size { w: book.0, h: book.1 };
    book_out.meta.title = title.clone();
    book_out.meta.authors = info.author.iter().flat_map(|a| a.split(';')).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    book_out.meta.description = info.subject.clone().unwrap_or_default();
    if let Some(l) = &info.language {
        book_out.meta.language = l.clone();
    }

    let mut counter = 0u64;
    let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
    let mut total_chars = 0usize;
    let mut warnings: Vec<String> = vec![];
    for (i, res) in results.into_iter().enumerate() {
        let n = i + 1;
        let mut out = res.unwrap_or_else(|| {
            warnings.push(format!("page {n}: could not be processed (a worker stopped unexpectedly); it was left blank"));
            PageOut::default()
        });
        total_chars += out.text_chars;
        assign_ids(&mut out.objects, &mut counter);
        report.objects += count_objects(&out.objects);
        for (k, c) in out.unsupported {
            *unsupported.entry(k).or_default() += c;
        }
        warnings.append(&mut out.warnings);
        if i == 0 && book_out.cover.is_none() {
            book_out.cover = out.image.clone();
        }
        book_out.pages.push(Page { id: plan.page_ids[i].clone(), title: format!("Page {n}"), chapter: None, master: None, no_master: false, background: out.background, objects: out.objects });
    }

    // ---- bookmarks: chapters and page titles ----
    let marks = cat.bookmarks();
    let mut without_target = 0usize;
    if !marks.is_empty() {
        let top = marks.iter().filter(|b| b.depth == 0).count();
        // A single root entry (the document title) holds the real chapters one level down.
        let chapter_depth = if top == 1 && marks.iter().any(|b| b.depth == 1) { 1 } else { 0 };
        let mut titled = vec![false; n_pages];
        for b in &marks {
            let Some(p) = b.page.filter(|p| *p < n_pages) else {
                without_target += 1;
                continue;
            };
            if b.title.is_empty() {
                continue;
            }
            if !titled[p] {
                titled[p] = true;
                book_out.pages[p].title = b.title.clone();
            }
            if b.depth == chapter_depth && book_out.pages[p].chapter.is_none() {
                book_out.pages[p].chapter = Some(b.title.clone());
            }
        }
        if without_target > 0 {
            warnings.push(format!("{without_target} bookmarks point nowhere (or to a page that does not exist) and were skipped"));
        }
        if marks.iter().any(|b| b.depth > chapter_depth) {
            warnings.push("the bookmarks are nested: only the top level became chapters; deeper levels are used as page titles".to_string());
        }
    }

    if opts.mode == PdfMode::Image && total_chars == 0 {
        warnings.push("no text was found in the PDF (a scan?): the pages are pictures only, so search and screen readers have nothing to read".to_string());
    }
    if warnings.len() > 150 {
        let more = warnings.len() - 150;
        warnings.truncate(150);
        warnings.push(format!("... and {more} more warnings"));
    }
    for w in warnings {
        warn(&mut report, w);
    }

    report.title = title;
    report.pages = n_pages;
    report.assets = assets.count.load(Ordering::Relaxed);
    report.asset_bytes = assets.bytes.load(Ordering::Relaxed);
    report.page_size = book;
    report.unsupported = unsupported;

    book_out.sync_next_id();
    project.book = book_out;
    project.save()?;
    Ok(report)
}
