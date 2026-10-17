//! DesignCraft (`.designcraft`) importer.
//!
//! DesignCraft (<https://github.com/storytold/designcraft>, MIT OR Apache-2.0) is an open-source
//! InDesign-style layout editor. Its native file is a zip holding `document.json` (the document
//! model), `assets/<id>.<ext>` (placed files), `meta.json` (format version) and an optional
//! `preview.png`. Its own fixed-layout EPUB export is page pictures only, so this importer is the
//! way to turn a DesignCraft layout into live, interactive Colophon pages.
//!
//! What is converted: spreads (each page becomes a Colophon page), parent pages (masters, with
//! page numbers, overrides and based-on chains), text frames (styles resolved into inline CSS,
//! threaded stories cut between their frames), graphic frames (crop and zoom), rectangles, ovals,
//! polygons, paths and lines, solid and gradient fills, strokes, rounded corners, drop shadows,
//! groups, rotation and mirroring, tables, footnotes, lists, hyperlinks, bookmarks, buttons and
//! multi-state objects. Everything else is counted in the report; nothing is dropped silently.
//! See `docs/importers/designcraft.md`.

mod assets;
mod geometry;
mod model;
mod objects;
mod paint;
mod svg;
#[cfg(test)]
mod tests;
mod text;

use crate::pubcoder::ImportReport;
use assets::AssetStore;
use colophon_core::{Action, Book, Master, Page as CcPage, Project, Size};
use geometry::{Bounds, IDENTITY, item_bounds, mul, place};
use model::{Content, Document, Item, Spread};
use paint::Paint;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use text::{FrameGeom, TextEngine, TextLink};
use zip::ZipArchive;

/// The newest `.designcraft` format version this importer was written against.
pub const SUPPORTED_FORMAT: u64 = 3;
/// The DesignCraft commit whose model the importer follows.
pub const DESIGNCRAFT_COMMIT: &str = "fc36957fe05f38a6976df4734d52b9250cd54a2c";

/// Pages larger than this (in pixels, longest side) are scaled down uniformly.
const MAX_PAGE_PX: f64 = 2048.0;
const MAX_JSON_BYTES: u64 = 256 << 20;
const MAX_ASSET_BYTES: u64 = 1 << 30;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("not a DesignCraft document: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("document.json: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Things the importer converted, could not convert, or wants the author to check.
#[derive(Debug, Default)]
struct Notes {
    unsupported: BTreeMap<String, usize>,
    converted: BTreeMap<String, usize>,
    warnings: Vec<String>,
}

impl Notes {
    fn unsupported(&mut self, what: &str) {
        *self.unsupported.entry(what.to_string()).or_default() += 1;
    }

    fn converted(&mut self, what: &str) {
        *self.converted.entry(what.to_string()).or_default() += 1;
    }

    fn warn(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if !self.warnings.contains(&m) && self.warnings.len() < 300 {
            self.warnings.push(m);
        }
    }
}

/// A text frame as the splitter and the object converter see it.
struct FrameInfo {
    story: u64,
    /// Position in the story's thread.
    index: usize,
    /// Absolute page the frame sits on (document frames only).
    page: Option<usize>,
    geom: FrameGeom,
}

/// Where an object is being placed.
struct PageCtx {
    /// Left edge of the page in spread coordinates (points).
    page_x: f64,
    /// Absolute page index; `None` while building a master.
    abs: Option<usize>,
    /// Prefix that keeps object ids unique across masters.
    id_prefix: String,
}

struct Importer<'d> {
    doc: &'d Document,
    paint: &'d Paint,
    text: TextEngine<'d>,
    zip: ZipArchive<BufReader<File>>,
    entries: HashMap<u64, String>,
    store: AssetStore,
    asset_paths: HashMap<u64, Option<(String, String)>>,
    /// Points to pixels.
    scale: f64,
    /// Book page size in pixels.
    page_px: (f64, f64),
    notes: Notes,
    frames: HashMap<u64, FrameInfo>,
    story_html: HashMap<u64, Vec<String>>,
    story_links: HashMap<u64, Vec<TextLink>>,
    item_actions: HashMap<u64, Vec<Action>>,
    page_ids: Vec<String>,
    page_names: Vec<String>,
    simple_numbering: bool,
    hidden_layers: std::collections::HashSet<u64>,
    layer_rank: HashMap<u64, usize>,
    used_ids: HashSet<String>,
    assigned: HashMap<u64, Vec<Vec<&'d Item>>>,
    master_ids: HashMap<(u64, usize, Vec<u64>), Option<String>>,
    masters: Vec<Master>,
    object_count: usize,
    svg_count: usize,
    cover: Option<String>,
    off_page: usize,
    hidden_layer_items: usize,
    empty_frames: usize,
    text_imported: bool,
}

fn read_entry(zip: &mut ZipArchive<BufReader<File>>, name: &str, limit: u64) -> Option<Vec<u8>> {
    let f = zip.by_name(name).ok()?;
    let mut v = Vec::new();
    f.take(limit + 1).read_to_end(&mut v).ok()?;
    (v.len() as u64 <= limit).then_some(v)
}

/// Imports `src` (a `.designcraft` file) into a new project folder `dest`.
pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    let io_err = |source| Error::Io { path: src.to_path_buf(), source };
    let file = File::open(src).map_err(io_err)?;
    let mut zip = ZipArchive::new(BufReader::new(file))?;

    let version = read_entry(&mut zip, "meta.json", MAX_JSON_BYTES)
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|m| m.get("version").and_then(Value::as_u64))
        .unwrap_or(1);
    if version > SUPPORTED_FORMAT {
        return Err(Error::Msg(format!(
            "{} was saved by a newer DesignCraft (file format {version}); this version of Colophon reads format {SUPPORTED_FORMAT} and older. Update Colophon, or re-save the document from an older DesignCraft",
            src.display()
        )));
    }
    let json = read_entry(&mut zip, "document.json", MAX_JSON_BYTES)
        .ok_or_else(|| Error::Msg("document.json is missing or too large; this does not look like a DesignCraft document".into()))?;
    let doc: Document = serde_json::from_slice(&json)?;
    drop(json);
    if doc.spreads.iter().all(|s| s.pages.is_empty()) {
        return Err(Error::Msg("the document has no pages".into()));
    }

    let title = if doc.title.trim().is_empty() { src.file_stem().map_or_else(|| "Imported book".to_string(), |s| s.to_string_lossy().to_string()) } else { doc.title.trim().to_string() };
    let mut project = Project::create(dest, &title)?;

    // Units: print documents are in points (1/72 in) and become CSS pixels (1/96 in); web and
    // mobile documents are already in pixels. Very large pages are scaled down to a sane size.
    let first = doc.spreads.iter().flat_map(|s| s.pages.iter()).next().ok_or_else(|| Error::Msg("the document has no pages".into()))?;
    let unit = if matches!(doc.settings.intent.as_str(), "web" | "mobile") { 1.0 } else { 96.0 / 72.0 };
    let longest = (first.width.max(first.height) * unit).max(1.0);
    let shrink = (MAX_PAGE_PX / longest).min(1.0);
    let scale = unit * shrink;
    let page_px = ((first.width * scale).round().max(1.0), (first.height * scale).round().max(1.0));

    let mut entries = HashMap::new();
    for name in zip.file_names() {
        if let Some(stem) = name.strip_prefix("assets/") {
            if let Some(id) = stem.split('.').next().and_then(|s| s.parse::<u64>().ok()) {
                entries.insert(id, name.to_string());
            }
        }
    }

    let paint = Paint::new(doc.swatches.clone());
    let mut notes = Notes::default();
    if shrink < 1.0 {
        notes.warn(format!("the pages are very large ({} x {} pt), so everything was scaled to {:.0}% to fit {MAX_PAGE_PX:.0} px", first.width, first.height, shrink * 100.0));
    }
    let sizes: Vec<(i64, i64)> = doc.spreads.iter().flat_map(|s| s.pages.iter()).map(|p| ((p.width * 10.0).round() as i64, (p.height * 10.0).round() as i64)).collect();
    let distinct: HashSet<&(i64, i64)> = sizes.iter().collect();
    if distinct.len() > 1 {
        let odd = sizes.iter().filter(|s| **s != sizes[0]).count();
        notes.warn(format!(
            "the pages have {} different sizes; a Colophon book has one page size ({} x {} px, the first page's), so {odd} page(s) of another size keep their positions and are cropped or padded",
            distinct.len(),
            page_px.0,
            page_px.1
        ));
    }

    let total_pages: usize = doc.spreads.iter().map(|s| s.pages.len()).sum();
    let page_names = page_names(&doc, total_pages);
    let simple_numbering = page_names.iter().enumerate().all(|(i, n)| *n == (i + 1).to_string());
    let page_ids: Vec<String> = doc.spreads.iter().flat_map(|s| s.pages.iter()).map(|p| format!("p{}", p.id)).collect();
    if page_ids.iter().collect::<HashSet<_>>().len() != page_ids.len() {
        return Err(Error::Msg("the document reuses page ids; it cannot be imported".into()));
    }

    let mut imp = Importer {
        doc: &doc,
        paint: &paint,
        text: TextEngine::new(&doc, &paint, scale),
        zip,
        entries,
        store: AssetStore::new(project.assets_dir()),
        asset_paths: HashMap::new(),
        scale,
        page_px,
        notes,
        frames: HashMap::new(),
        story_html: HashMap::new(),
        story_links: HashMap::new(),
        item_actions: HashMap::new(),
        page_ids,
        page_names,
        simple_numbering,
        hidden_layers: doc.layers.iter().filter(|l| !l.visible).map(|l| l.id).collect(),
        layer_rank: doc.layers.iter().enumerate().map(|(i, l)| (l.id, doc.layers.len() - 1 - i)).collect(),
        used_ids: HashSet::new(),
        assigned: HashMap::new(),
        master_ids: HashMap::new(),
        masters: vec![],
        object_count: 0,
        svg_count: 0,
        cover: None,
        off_page: 0,
        hidden_layer_items: 0,
        empty_frames: 0,
        text_imported: false,
    };
    imp.index_frames();
    imp.build_links();
    let pages = imp.build_pages();
    if pages.is_empty() {
        return Err(Error::Msg("the document has no pages".into()));
    }
    imp.summarise();

    let mut book = Book::new(&title);
    book.pages.clear();
    book.page_size = Size { w: page_px.0 as f32, h: page_px.1 as f32 };
    book.meta.title = title.clone();
    book.meta.language = imp.text.default_language_tag().unwrap_or_else(|| "en".into());
    book.masters = std::mem::take(&mut imp.masters);
    book.pages = pages;
    book.cover = imp.cover.take();
    book.sync_next_id();

    let mut report = ImportReport::default();
    report.title = title;
    report.pages = book.pages.len();
    report.objects = imp.object_count;
    report.assets = imp.store.copied;
    report.asset_bytes = imp.store.bytes;
    report.page_size = page_px_f32(page_px);
    report.unsupported = std::mem::take(&mut imp.notes.unsupported);
    report.warnings = std::mem::take(&mut imp.notes.warnings);
    drop(imp);

    project.book = book;
    project.save()?;
    Ok(report)
}

fn page_px_f32(p: (f64, f64)) -> (f32, f32) {
    (p.0 as f32, p.1 as f32)
}

/// The displayed page names ("1", "iv", "A-3"...) in document order, following the sections.
fn page_names(doc: &Document, total: usize) -> Vec<String> {
    let mut sections: Vec<&model::Section> = doc.sections.iter().collect();
    sections.sort_by_key(|s| s.start);
    let mut numbers: Vec<u32> = Vec::with_capacity(total);
    let mut names = Vec::with_capacity(total);
    for abs in 0..total {
        let sec = sections.iter().rev().find(|s| s.start <= abs).copied();
        let n = match sec {
            None => abs as u32 + 1,
            Some(s) => match s.start_number {
                Some(n) => n.saturating_add((abs - s.start) as u32),
                None if abs == 0 => 1,
                None => numbers[abs - 1].saturating_add(1),
            },
        };
        numbers.push(n);
        names.push(match sec {
            None => n.to_string(),
            Some(s) => {
                let style = if s.style.is_empty() { "arabic" } else { s.style.as_str() };
                let label = text::number_label(style, n);
                if s.include_prefix { format!("{}{label}", s.prefix) } else { label }
            }
        });
    }
    names
}

/// Index of the parent page that sits behind a document page on `side`.
fn parent_page_index(ps: &Spread, side: &str) -> Option<usize> {
    if ps.pages.is_empty() {
        return None;
    }
    let by = |better: fn(f64, f64) -> bool| {
        let mut best = 0;
        for (i, p) in ps.pages.iter().enumerate() {
            if better(p.x, ps.pages[best].x) {
                best = i;
            }
        }
        best
    };
    let (left, right) = (by(|a, b| a < b), by(|a, b| a > b));
    if ps.pages.len() < 2 {
        return Some(left);
    }
    Some(match side {
        "left" => left,
        "right" => right,
        _ => 0,
    })
}

fn has_text(it: &Item) -> bool {
    matches!(it.content, Content::Text(_)) || it.children().iter().any(has_text)
}

impl<'d> Importer<'d> {
    fn page_bounds(p: &model::Page) -> Bounds {
        Bounds { x0: p.x, y0: 0.0, x1: p.x + p.width, y1: p.height }
    }

    /// Indexes every text frame (sizes for the story splitter, pages for page-number jumps).
    fn index_frames(&mut self) {
        let doc = self.doc;
        let mut abs = 0usize;
        for spread in &doc.spreads {
            for it in &spread.items {
                self.index_item(it, &IDENTITY, spread, Some(abs));
            }
            abs += spread.pages.len();
        }
        for spread in &doc.parents {
            for it in &spread.items {
                self.index_item(it, &IDENTITY, spread, None);
            }
        }
    }

    fn index_item(&mut self, it: &'d Item, parent: &geometry::Affine, spread: &'d Spread, first_abs: Option<usize>) {
        let full = mul(parent, &it.xf);
        if let Content::Text(tf) = &it.content {
            let story = self.doc.stories.get(&tf.story.to_string());
            let index = story.and_then(|s| s.frames.iter().position(|f| *f == it.id));
            let inner = geometry::path_bounds(&it.path, &IDENTITY);
            if let (Some(index), Some(inner)) = (index, inner) {
                if let Some(plc) = place(&full, &inner) {
                    let page = first_abs.and_then(|fa| {
                        let b = item_bounds(it, parent)?;
                        let mut best: Option<(usize, f64)> = None;
                        for (i, p) in spread.pages.iter().enumerate() {
                            let a = b.intersect_area(&Self::page_bounds(p));
                            if best.is_none_or(|(_, ba)| a > ba) {
                                best = Some((i, a));
                            }
                        }
                        best.map(|(i, _)| fa + i)
                    });
                    self.frames.insert(
                        it.id,
                        FrameInfo {
                            story: tf.story,
                            index,
                            page,
                            geom: FrameGeom {
                                width: plc.width,
                                height: plc.height,
                                columns: tf.options.columns.max(1),
                                gutter: tf.options.gutter,
                                inset: tf.options.inset,
                            },
                        },
                    );
                }
            }
        }
        for c in it.children() {
            self.index_item(c, &full, spread, first_abs);
        }
    }

    /// Turns hyperlinks into actions on items and `<a>` links in text.
    fn build_links(&mut self) {
        let doc = self.doc;
        for h in &doc.hyperlinks {
            // (action for items, href for text)
            let dest: Option<(Action, String)> = match &h.dest {
                model::HyperlinkDest::Url(u) if !u.trim().is_empty() => Some((Action::OpenUrl { url: u.clone() }, u.clone())),
                model::HyperlinkDest::Email(e) if !e.trim().is_empty() => Some((Action::OpenUrl { url: format!("mailto:{e}") }, format!("mailto:{e}"))),
                model::HyperlinkDest::Page(i) => match self.page_ids.get(*i) {
                    Some(id) => Some((Action::GoToPage { page: id.clone() }, format!("{id}.xhtml"))),
                    None => {
                        self.notes.warn(format!("hyperlink \"{}\" goes to page {}, which does not exist; it was skipped", h.name, i + 1));
                        None
                    }
                },
                _ => {
                    self.notes.unsupported("hyperlink destinations other than URL, e-mail and page");
                    None
                }
            };
            let Some((action, href)) = dest else { continue };
            match &h.source {
                model::HyperlinkSource::Item { id } => self.item_actions.entry(*id).or_default().push(action),
                model::HyperlinkSource::Text { story, start, end } if start < end => {
                    self.story_links.entry(*story).or_default().push(TextLink { start: *start, end: *end, href });
                }
                _ => self.notes.unsupported("hyperlinks with an unknown source"),
            }
        }
    }

    /// Items of a spread grouped by the page they belong to, in stacking order.
    fn assign(&mut self, spread: &'d Spread) -> Vec<Vec<&'d Item>> {
        if let Some(a) = self.assigned.get(&spread.id) {
            return a.clone();
        }
        let mut per_page: Vec<Vec<&'d Item>> = vec![vec![]; spread.pages.len()];
        let mut order: Vec<&'d Item> = spread.items.iter().collect();
        order.sort_by_key(|it| self.layer_rank.get(&it.layer).copied().unwrap_or(0));
        for it in order {
            if self.hidden_layers.contains(&it.layer) {
                self.hidden_layer_items += 1;
                continue;
            }
            let Some(b) = item_bounds(it, &IDENTITY) else { continue };
            // Lines have no area; give every item at least a hair of it.
            let b = Bounds { x0: b.x0 - 0.5, y0: b.y0 - 0.5, x1: b.x1 + 0.5, y1: b.y1 + 0.5 };
            let hits: Vec<(usize, f64)> = spread.pages.iter().enumerate().map(|(i, p)| (i, b.intersect_area(&Self::page_bounds(p)))).filter(|(_, a)| *a >= 1.0).collect();
            match hits.len() {
                0 => self.off_page += 1,
                1 => per_page[hits[0].0].push(it),
                _ if has_text(it) => {
                    let (best, _) = hits.iter().copied().fold((hits[0].0, 0.0), |acc, h| if h.1 > acc.1 { h } else { acc });
                    self.notes.warn(format!("object {} holds text and crosses the spine of its spread; it was kept on one page only", it.id));
                    per_page[best].push(it);
                }
                // Pictures and shapes that span the spine show their own half on each page.
                _ => {
                    for (i, _) in hits {
                        per_page[i].push(it);
                    }
                }
            }
        }
        self.assigned.insert(spread.id, per_page.clone());
        per_page
    }

    /// Items of a parent page (and of the parents it is based on), bottom first.
    fn master_items(&mut self, ps: &'d Spread, idx: usize, depth: usize) -> Vec<(&'d Item, f64)> {
        let doc = self.doc;
        let mut out = vec![];
        if depth < 8 {
            if let Some(base) = ps.parent.as_ref().and_then(|p| p.based_on).and_then(|id| doc.parents.iter().find(|s| s.id == id)) {
                if !std::ptr::eq(base, ps) {
                    let bi = if base.pages.len() > idx { idx } else { 0 };
                    out.extend(self.master_items(base, bi, depth + 1));
                }
            }
        }
        let per_page = self.assign(ps);
        if let (Some(items), Some(page)) = (per_page.get(idx), ps.pages.get(idx)) {
            out.extend(items.iter().map(|it| (*it, page.x)));
        }
        out
    }

    /// The Colophon master for a document page's parent page (built on first use).
    fn master_for(&mut self, page: &model::Page) -> Option<String> {
        let doc = self.doc;
        let pid = page.parent?;
        let ps = doc.parents.iter().find(|s| s.id == pid)?;
        let idx = parent_page_index(ps, &page.side)?;
        let mut overridden = page.overridden.clone();
        overridden.sort_unstable();
        overridden.dedup();
        let key = (pid, idx, overridden.clone());
        if let Some(id) = self.master_ids.get(&key) {
            return id.clone();
        }
        let side = if ps.pages.len() > 1 { if idx == 0 { "-a" } else { "-b" } } else { "" };
        let mut id = format!("m{pid}{side}");
        let mut n = 1;
        while self.masters.iter().any(|m| m.id == id) {
            n += 1;
            id = format!("m{pid}{side}-v{n}");
        }
        let items = self.master_items(ps, idx, 0);
        let mut objects = vec![];
        for (it, page_x) in items {
            if overridden.contains(&it.id) {
                continue;
            }
            let cx = PageCtx { page_x, abs: None, id_prefix: format!("{id}-") };
            self.convert_item(it, &IDENTITY, &objects::Inherited::default(), &cx, &mut objects);
        }
        if objects.is_empty() {
            // A parent page with nothing on it needs no master.
            self.master_ids.insert(key, None);
            return None;
        }
        let label = ps.parent.as_ref().map(|p| format!("{}-{}", p.prefix, p.name)).unwrap_or_else(|| format!("Parent {pid}"));
        let mut name = if ps.pages.len() > 1 { format!("{label} ({})", if idx == 0 { "first page" } else { "second page" }) } else { label };
        if !overridden.is_empty() {
            name.push_str(" (some items overridden)");
        }
        self.masters.push(Master { id: id.clone(), name, background: None, below: objects, above: vec![] });
        self.master_ids.insert(key, Some(id.clone()));
        Some(id)
    }

    fn build_pages(&mut self) -> Vec<CcPage> {
        let doc = self.doc;
        // Bookmarks name the page they point at.
        let mut chapter: HashMap<usize, String> = HashMap::new();
        fn walk(bs: &[model::Bookmark], out: &mut HashMap<usize, String>) {
            for b in bs {
                if !b.name.trim().is_empty() {
                    out.entry(b.page).or_insert_with(|| b.name.trim().to_string());
                }
                walk(&b.children, out);
            }
        }
        walk(&doc.bookmarks, &mut chapter);
        let total = self.page_ids.len();
        for (p, name) in chapter.iter().filter(|(p, _)| **p >= total) {
            self.notes.warn(format!("bookmark \"{name}\" points at page {}, which does not exist", p + 1));
        }

        let mut pages = vec![];
        let mut abs = 0usize;
        for spread in &doc.spreads {
            let per_page = self.assign(spread);
            for (pi, page) in spread.pages.iter().enumerate() {
                let cx = PageCtx { page_x: page.x, abs: Some(abs), id_prefix: String::new() };
                let mut objects = vec![];
                for it in &per_page[pi] {
                    self.convert_item(it, &IDENTITY, &objects::Inherited::default(), &cx, &mut objects);
                }
                let master = if page.show_parent_items { self.master_for(page) } else { None };
                let title = chapter.get(&abs).cloned().unwrap_or_else(|| format!("Page {}", self.page_names[abs]));
                pages.push(CcPage {
                    id: self.page_ids[abs].clone(),
                    title,
                    chapter: chapter.get(&abs).cloned(),
                    no_master: master.is_none(),
                    master,
                    background: None,
                    objects,
                });
                abs += 1;
            }
        }
        pages
    }

    /// End-of-import notes that are about the whole document.
    fn summarise(&mut self) {
        let doc = self.doc;
        if self.off_page > 0 {
            self.notes.warn(format!("{} object(s) lie completely outside the pages (on the pasteboard) and were not imported", self.off_page));
        }
        if self.hidden_layer_items > 0 {
            self.notes.warn(format!("{} object(s) on hidden layers were not imported", self.hidden_layer_items));
        }
        if self.empty_frames > 0 {
            self.notes.warn(format!("{} empty frame(s) with no fill or stroke were not imported", self.empty_frames));
        }
        if !self.simple_numbering {
            self.notes.warn("the document numbers its pages in sections (Roman numerals, restarts or prefixes); page numbers in text frames on pages were written out literally, but a page-number field on a parent page counts 1, 2, 3... in Colophon");
        }
        if self.text_imported {
            self.notes.warn("text was re-set by the browser: DesignCraft's own composer (optical margins, Knuth-Plass line breaking, its hyphenation) breaks lines differently, so line breaks, hyphenation and overflow can differ; check text-heavy pages");
            let mut fonts: Vec<String> = vec![];
            let mut add = |f: &Option<String>| {
                if let Some(f) = f.as_ref().filter(|f| !f.trim().is_empty()) {
                    if !fonts.contains(f) {
                        fonts.push(f.clone());
                    }
                }
            };
            add(&Some(model::CharProps::default().font_family));
            for s in &doc.styles.paragraph {
                add(&s.chars.font_family);
            }
            for s in &doc.styles.character {
                add(&s.chars.font_family);
            }
            for st in doc.stories.values() {
                for r in &st.chars {
                    add(&r.over.font_family);
                }
                for p in &st.paras {
                    add(&p.chars.font_family);
                }
            }
            fonts.sort();
            if !fonts.is_empty() {
                self.notes.warn(format!(
                    "fonts are referenced by name only (a .designcraft file does not embed them): {}. Install them, or add font files to the book, or the reader's fallback fonts are used",
                    fonts.join(", ")
                ));
            }
        }
        let cmyk = doc.swatches.iter().any(|s| self.paint.is_cmyk(&s.name));
        if cmyk {
            self.notes.warn("CMYK colours were converted to sRGB with a table measured from DesignCraft's default colour settings; if the document uses other colour settings, or another reading system manages colour differently, inks will look slightly different");
        }
    }
}
