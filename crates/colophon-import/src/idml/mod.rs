//! InDesign IDML (`.idml`) importer.
//!
//! IDML is InDesign's open interchange format: a zip of XML parts (`designmap.xml`, one file
//! per spread and story, `Resources/Graphic.xml` for swatches and `Resources/Styles.xml` for
//! styles). Each page of each spread becomes a Colophon page; frames and shapes become
//! absolutely positioned objects in the same stacking order; text keeps its paragraph and
//! character styling as inline CSS; master spreads become masters (page-number markers become
//! the page-number field); hyperlinks, buttons and show/hide behaviours become actions.
//!
//! What is *not* reproduced (effects other than drop shadows, text on a path, text wrap,
//! tab stops, drop caps, exact line breaking, ...) is counted in the report's `unsupported`
//! list, and approximations are listed in its warnings. See `docs/importers/idml.md`.

mod affine;
mod color;
mod items;
mod package;
mod spread;
mod styles;
mod text;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_more;

use crate::ImportReport;
use color::Swatches;
use colophon_core::assets::{kind_of, sanitize_file_name};
use colophon_core::*;
use items::{Ctx, FrameRec};
use package::Package;
use roxmltree::{Document, Node};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use styles::{StyleSheet, props_of};
use text::{Block, LinkTarget, Resolver, Slot, Story};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: std::io::Error },
    #[error("not an IDML package: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{0}: {1}")]
    Xml(String, roxmltree::Error),
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A text frame and the id of the page it sits on (none on a master or off the pages).
type FrameAt = (FrameRec, Option<String>);

/// Read-only knowledge gathered before any object is built.
pub(crate) struct Shared {
    pub styles: StyleSheet,
    pub swatches: Swatches,
    /// Hyperlink source (text or cross-reference) Self -> where it goes.
    pub links: HashMap<String, LinkTarget>,
    /// Page items that are hyperlink sources, by item Self.
    pub item_links: HashMap<String, LinkTarget>,
    pub layers: HashMap<String, bool>,
    /// Points -> px.
    pub k: f64,
    pub section_marker: String,
    /// IDML page Self -> Colophon page id.
    pub page_ids: HashMap<String, String>,
    /// Text destination Self -> Colophon page id.
    pub dest_pages: HashMap<String, String>,
    /// Text frame Self -> rendered HTML.
    pub chunks: HashMap<String, String>,
}

impl Shared {
    pub fn action_for(&self, t: &LinkTarget) -> Option<Action> {
        match t {
            LinkTarget::Url(u) => safe_url(u).map(|url| Action::OpenUrl { url }),
            LinkTarget::Page(p) => self.page_ids.get(p).map(|id| Action::GoToPage { page: id.clone() }),
            LinkTarget::Dest(d) => self.dest_pages.get(d).map(|id| Action::GoToPage { page: id.clone() }),
        }
    }

    fn href(&self, t: &LinkTarget) -> Option<String> {
        match t {
            LinkTarget::Url(u) => safe_url(u),
            LinkTarget::Page(p) => self.page_ids.get(p).map(|id| format!("{id}.xhtml")),
            LinkTarget::Dest(d) => self.dest_pages.get(d).map(|id| format!("{id}.xhtml")),
        }
    }
}

fn safe_url(u: &str) -> Option<String> {
    let u = u.trim();
    let l = u.to_ascii_lowercase();
    (l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:")).then(|| u.to_string())
}

/// What a button should do, before its targets are resolved to Colophon objects.
#[derive(Debug, Clone)]
pub(crate) enum Behavior {
    Url(String),
    Next,
    Prev,
    First,
    Last,
    Page(String),
    Show(Vec<String>),
    Hide(Vec<String>),
    Toggle(Vec<String>),
    Unsupported(String),
}

pub(crate) struct State {
    pub pkg: Package,
    pub report: ImportReport,
    pub assets_dir: PathBuf,
    /// Source key (link URI or content hash) -> asset path.
    pub assets: HashMap<String, String>,
    taken: HashSet<String>,
    pub fonts_used: BTreeSet<String>,
    next_obj: u64,
    next_master: u64,
    /// IDML item Self -> what an action must address to reach it.
    pub targets: HashMap<String, Target>,
    /// Buttons: object id and the behaviours to turn into actions.
    pub pending: Vec<(String, Vec<Behavior>)>,
    pub off_page: usize,
    /// IDML picture Self -> index into `preview_data` (InDesign's stored preview of a linked picture).
    pub previews: HashMap<String, usize>,
    pub preview_data: Vec<Vec<u8>>,
}

impl State {
    pub fn warn(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if !self.report.warnings.contains(&m) && self.report.warnings.len() < 200 {
            self.report.warnings.push(m);
        }
    }

    pub fn unsupported(&mut self, what: impl Into<String>) {
        *self.report.unsupported.entry(what.into()).or_default() += 1;
    }

    pub fn id(&mut self) -> String {
        self.next_obj += 1;
        format!("o{}", self.next_obj)
    }

    pub fn master_id(&mut self) -> String {
        self.next_master += 1;
        format!("m{}", self.next_master)
    }

    /// Writes an asset (once per `key`) and returns its asset path.
    pub fn add_asset(&mut self, key: &str, name: &str, bytes: &[u8]) -> Option<String> {
        if let Some(p) = self.assets.get(key) {
            return Some(p.clone());
        }
        let name = sanitize_file_name(name);
        let dir = kind_of(&name).dir();
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        let mut rel = format!("{dir}/{name}");
        let mut n = 1;
        while self.taken.contains(&rel) {
            n += 1;
            rel = format!("{dir}/{stem}-{n}{ext}");
        }
        let target = self.assets_dir.join(&rel);
        if let Err(e) = target.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&target, bytes)) {
            self.warn(format!("could not write {rel}: {e}"));
            return None;
        }
        self.report.assets += 1;
        self.report.asset_bytes += bytes.len() as u64;
        self.taken.insert(rel.clone());
        self.assets.insert(key.to_string(), rel.clone());
        Some(rel)
    }
}

fn parse_xml<'a>(name: &str, text: &'a str) -> Result<Document<'a>> {
    Document::parse(text).map_err(|e| Error::Xml(name.to_string(), e))
}

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

/// Imports `src` (an `.idml` file) into a new project folder `dest`.
pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    let pkg = Package::open(src)?;
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Imported book".into());
    run(pkg, dest, &stem, vec![])
}

/// Imports an IDML package held in memory (the output of the binary `.indd` converter).
/// `base_dir` is where a `Links` folder next to the original document may be found.
/// `previews` are InDesign's stored screen previews of linked pictures (the IDML `Self` of each
/// picture they stand for, and the image file); they are used when a link cannot be found.
pub fn import_bytes(bytes: Vec<u8>, base_dir: Option<PathBuf>, name: &str, previews: Vec<(Vec<String>, Vec<u8>)>, dest: &Path) -> Result<ImportReport> {
    run(Package::from_bytes(bytes, base_dir)?, dest, name, previews)
}

fn run(mut pkg: Package, dest: &Path, name_hint: &str, previews: Vec<(Vec<String>, Vec<u8>)>) -> Result<ImportReport> {
    let dm_text = pkg.text("designmap.xml").ok_or_else(|| Error::Msg("designmap.xml is missing; this is not an IDML package".into()))?;
    let dm_doc = parse_xml("designmap.xml", &dm_text)?;
    let dm = dm_doc.root_element();
    let srcs = |tag: &str| -> Vec<String> { dm.children().filter(|c| c.is_element() && c.tag_name().name() == tag).filter_map(|c| c.attribute("src")).map(String::from).collect() };
    let spread_paths = srcs("Spread");
    let master_paths = srcs("MasterSpread");
    let story_paths = srcs("Story");
    if spread_paths.is_empty() {
        return Err(Error::Msg("the document has no spreads".into()));
    }
    let read = |pkg: &mut Package, paths: &[String]| -> Vec<(String, String)> { paths.iter().filter_map(|p| pkg.text(p).map(|t| (p.clone(), t))).collect() };
    let spread_texts = read(&mut pkg, &spread_paths);
    let master_texts = read(&mut pkg, &master_paths);
    if spread_texts.is_empty() {
        return Err(Error::Msg("the spread files listed in designmap.xml are missing".into()));
    }

    // Page size and scale from the first page.
    let (w_pt, h_pt) = spread_texts
        .iter()
        .find_map(|(n, t)| {
            let doc = Document::parse(t).ok()?;
            let sp = child(doc.root_element(), "Spread")?;
            let _ = n;
            let page = child(sp, "Page")?;
            let v: Vec<f64> = page.attribute("GeometricBounds")?.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            let [t, l, b, r] = v.as_slice() else { return None };
            Some(((r - l).abs(), (b - t).abs()))
        })
        .unwrap_or((612.0, 792.0));
    let mut k = 4.0 / 3.0;
    let long_px = w_pt.max(h_pt) * k;
    let mut scale_note = None;
    if long_px > 2400.0 {
        let s = 2400.0 / long_px;
        k *= s;
        scale_note = Some(s);
    }
    let page_size = (((w_pt * k).round()) as f32, ((h_pt * k).round()) as f32);

    // Resources.
    let mut res = |tag: &str, default: &str| -> Option<String> {
        let p = dm.children().find(|c| c.is_element() && c.tag_name().name() == tag).and_then(|c| c.attribute("src")).unwrap_or(default).to_string();
        pkg.text(&p)
    };
    let graphic = res("Graphic", "Resources/Graphic.xml");
    let styles_xml = res("Styles", "Resources/Styles.xml");
    let layers: HashMap<String, bool> = dm.children().filter(|c| c.is_element() && c.tag_name().name() == "Layer").filter_map(|l| Some((l.attribute("Self")?.to_string(), l.attribute("Visible") != Some("false")))).collect();
    let sections: Vec<Node> = dm.children().filter(|c| c.is_element() && c.tag_name().name() == "Section").collect();
    let section_marker = sections.first().and_then(|s| s.attribute("Marker")).unwrap_or("").to_string();

    let (links, item_links) = read_hyperlinks(dm);

    let mut sh = Shared {
        styles: StyleSheet::parse(styles_xml.as_deref()),
        swatches: Swatches::from_graphic(graphic.as_deref()),
        links,
        item_links,
        layers,
        k,
        section_marker,
        page_ids: HashMap::new(),
        dest_pages: HashMap::new(),
        chunks: HashMap::new(),
    };

    let created = !dest.exists();
    let mut project = Project::create(dest, name_hint)?;
    let assets_dir = project.assets_dir();
    let mut st = State {
        pkg,
        report: ImportReport::default(),
        assets_dir,
        assets: HashMap::new(),
        taken: HashSet::new(),
        fonts_used: BTreeSet::new(),
        next_obj: 0,
        next_master: 0,
        targets: HashMap::new(),
        pending: vec![],
        off_page: 0,
        previews: previews.iter().enumerate().flat_map(|(i, (ids, _))| ids.iter().map(move |id| (id.clone(), i))).collect(),
        preview_data: previews.into_iter().map(|(_, d)| d).collect(),
    };
    let result = convert(&mut sh, &mut st, &spread_texts, &master_texts, &story_paths, &sections, name_hint, dm.attribute("Name"), page_size, scale_note, &mut project);
    match result {
        Ok(()) => Ok(st.report),
        Err(e) => {
            if created {
                let _ = std::fs::remove_dir_all(dest);
            }
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn convert(sh: &mut Shared, st: &mut State, spread_texts: &[(String, String)], master_texts: &[(String, String)], story_paths: &[String], sections: &[Node], name_hint: &str, doc_name: Option<&str>, page_size: (f32, f32), scale_note: Option<f64>, project: &mut Project) -> Result<()> {
    if let Some(s) = scale_note {
        st.warn(format!("the pages are very large; everything was scaled to {:.0} % so the long edge is 2400 px", s * 100.0));
    }
    let title = doc_name.map(|n| n.rsplit_once('.').map_or(n, |(s, _)| s).trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| name_hint.to_string());
    let mut book = Book::new(&title);
    book.pages.clear();
    book.page_size = Size { w: page_size.0, h: page_size.1 };

    // Pass 0: page ids, in document order.
    let mut docs: Vec<Document> = vec![];
    for (name, text) in spread_texts {
        docs.push(parse_xml(name, text)?);
    }
    let mut mdocs: Vec<Document> = vec![];
    for (name, text) in master_texts {
        mdocs.push(parse_xml(name, text)?);
    }
    let mut n_pages = 0usize;
    let mut size_mismatch = 0usize;
    for d in &docs {
        let Some(sp) = child(d.root_element(), "Spread") else { continue };
        let geom = spread::geometry(sh, sp);
        for p in &geom.pages {
            n_pages += 1;
            sh.page_ids.insert(p.self_id.clone(), format!("p{n_pages}"));
            let (w, h) = (p.rect.w() as f32, p.rect.h() as f32);
            if (w - page_size.0).abs() > 2.0 || (h - page_size.1).abs() > 2.0 {
                size_mismatch += 1;
            }
        }
    }
    if size_mismatch > 0 {
        st.warn(format!("{size_mismatch} page(s) have a different size from the first page; objects keep their positions on the book's single page size"));
    }
    if sections.len() > 1 || sections.iter().any(|s| s.attribute("PageNumberStart").is_some_and(|v| v != "1") && s.attribute("ContinueNumbering") != Some("true")) {
        st.warn("the document restarts page numbering or uses sections; page-number fields count pages from 1 across the whole book");
    }

    // Pass 1: where every text frame is, then flow stories across their frames.
    let mut frames: Vec<FrameAt> = vec![];
    for d in &docs {
        let Some(sp) = child(d.root_element(), "Spread") else { continue };
        let geom = spread::geometry(sh, sp);
        collect_frames(sh, st, sp, &Ctx::root(), &mut |rec: FrameRec| {
            let page = geom.page_for(&rec.bounds).and_then(|i| sh.page_ids.get(&geom.pages[i].self_id).cloned());
            frames.push((rec, page));
        });
    }
    for d in &mdocs {
        let Some(sp) = child(d.root_element(), "MasterSpread") else { continue };
        collect_frames(sh, st, sp, &Ctx::root(), &mut |rec: FrameRec| frames.push((rec, None)));
    }
    flow_stories(sh, st, story_paths, frames);

    // Pass 2: master spreads.
    let mut masters = spread::Masters::default();
    for d in &mdocs {
        let Some(sp) = child(d.root_element(), "MasterSpread") else { continue };
        let geom = spread::geometry(sh, sp);
        let placed = spread::collect(sh, st, sp);
        let per_page = spread::assign(st, placed, &geom);
        let pages = geom.pages.iter().zip(per_page).map(|(g, items)| spread::MasterPage { parent: g.master.clone(), items }).collect();
        let self_id = sp.attribute("Self").unwrap_or("").to_string();
        let name = sp.attribute("Name").filter(|n| !n.is_empty()).unwrap_or(&self_id).to_string();
        masters.add(&self_id, &name, pages);
    }

    // Pass 3: the pages.
    let mut used_masters: HashMap<String, usize> = HashMap::new();
    for d in &docs {
        let Some(sp) = child(d.root_element(), "Spread") else { continue };
        let geom = spread::geometry(sh, sp);
        let placed = spread::collect(sh, st, sp);
        let per_page = spread::assign(st, placed, &geom);
        for (pg, items) in geom.pages.iter().zip(per_page) {
            let master = if geom.show_master { pg.master.as_ref().and_then(|m| masters.resolve(st, m, pg.right_side, &pg.overrides)) } else { None };
            if let Some(m) = &master {
                *used_masters.entry(m.clone()).or_default() += 1;
            }
            let objects: Vec<Object> = items.into_iter().map(|(_, o)| o).collect();
            let title = heading_title(&objects).unwrap_or_else(|| format!("Page {}", pg.name));
            book.pages.push(Page {
                id: sh.page_ids.get(&pg.self_id).cloned().unwrap_or_else(|| format!("p{}", book.pages.len() + 1)),
                title,
                chapter: None,
                no_master: master.is_none(),
                master,
                background: None,
                objects,
            });
        }
    }
    if book.pages.is_empty() {
        return Err(Error::Msg("the document has no pages".into()));
    }
    book.masters = std::mem::take(&mut masters.out);
    book.default_master = used_masters.into_iter().max_by_key(|(_, n)| *n).map(|(m, _)| m);

    resolve_behaviors(sh, st, &mut book);

    if st.off_page > 0 {
        let n = st.off_page;
        st.warn(format!("{n} object(s) sitting entirely on the pasteboard, outside every page, were left out"));
    }
    if !st.fonts_used.is_empty() {
        let list: Vec<&str> = st.fonts_used.iter().map(String::as_str).collect();
        st.warn(format!("fonts are not embedded; readers substitute these unless installed: {}", list.join(", ")));
    }
    let unsupported_swatches: Vec<String> = sh.swatches.unsupported.borrow().clone();
    if !unsupported_swatches.is_empty() {
        st.warn(format!("colours that could not be read (mixed inks or unknown swatches) were dropped: {}", unsupported_swatches.join(", ")));
    }

    book.meta.title = title.clone();
    book.sync_next_id();
    st.report.title = title;
    st.report.pages = book.pages.len();
    st.report.page_size = page_size;
    project.book = book;
    project.save()?;
    Ok(())
}

/// A readable title for a page: its first level 1-2 heading.
fn heading_title(objects: &[Object]) -> Option<String> {
    for o in objects {
        let Kind::Text(t) = &o.kind else { continue };
        let pos = ["<h1", "<h2"].iter().filter_map(|h| t.html.find(h)).min()?;
        let tag = &t.html[pos + 1..pos + 3];
        let close = format!("</{tag}>");
        let end = t.html[pos..].find(&close)? + pos;
        let text = colophon_core::xhtml::plain_text(&t.html[pos..end]);
        if !text.is_empty() {
            return Some(text.chars().take(100).collect());
        }
    }
    None
}

// ---------------------------------------------------------------------------------------
// Hyperlinks
// ---------------------------------------------------------------------------------------

/// Hyperlink sources -> targets. The second map holds page items that are hyperlink sources,
/// by item Self, for documents that record that relation at the `designmap.xml` level.
fn read_hyperlinks(dm: Node) -> (HashMap<String, LinkTarget>, HashMap<String, LinkTarget>) {
    let mut dests: HashMap<String, LinkTarget> = HashMap::new();
    for n in dm.children().filter(|c| c.is_element()) {
        let Some(id) = n.attribute("Self") else { continue };
        let p = props_of(n);
        match n.tag_name().name() {
            "HyperlinkURLDestination" => {
                if let Some(u) = p.get("DestinationURL") {
                    dests.insert(id.to_string(), LinkTarget::Url(u.clone()));
                }
            }
            "HyperlinkPageDestination" => {
                if let Some(pg) = p.get("DestinationPage").and_then(|v| spread::norm_ref(v)) {
                    dests.insert(id.to_string(), LinkTarget::Page(pg));
                }
            }
            "HyperlinkTextDestination" | "ParagraphDestination" => {
                dests.insert(id.to_string(), LinkTarget::Dest(id.to_string()));
            }
            _ => {}
        }
    }
    let mut links = HashMap::new();
    for h in dm.children().filter(|c| c.is_element() && c.tag_name().name() == "Hyperlink") {
        let p = props_of(h);
        let (Some(src), Some(dest)) = (p.get("Source"), p.get("Destination")) else { continue };
        let target = dests.get(dest).cloned().or_else(|| {
            // A URL destination names its own address: `HyperlinkURLDestination/<escaped url>`.
            dest.strip_prefix("HyperlinkURLDestination/").map(|u| LinkTarget::Url(package::percent_decode(u)))
        }).or_else(|| {
            let d = dest.as_str();
            (d.starts_with("HyperlinkTextDestination/") || d.starts_with("ParagraphDestination/")).then(|| LinkTarget::Dest(d.to_string()))
        });
        if let Some(t) = target {
            links.insert(src.clone(), t);
        }
    }
    // Page items as hyperlink sources: `HyperlinkPageItemSource` -> the item it sits on.
    let mut item_links = HashMap::new();
    for s in dm.children().filter(|c| c.is_element() && c.tag_name().name() == "HyperlinkPageItemSource") {
        let p = props_of(s);
        let item = p.get("SourcePageItem").and_then(|v| spread::norm_ref(v));
        if let (Some(item), Some(sid)) = (item, s.attribute("Self"))
            && let Some(t) = links.get(sid)
        {
            item_links.insert(item, t.clone());
        }
    }
    (links, item_links)
}

// ---------------------------------------------------------------------------------------
// Stories
// ---------------------------------------------------------------------------------------

fn collect_frames(sh: &Shared, st: &mut State, parent: Node, ctx: &Ctx, found: &mut dyn FnMut(FrameRec)) {
    items::walk_items(sh, st, parent, ctx, &mut |st, n, c| match n.tag_name().name() {
        "TextFrame" => {
            if let Some(rec) = items::frame_rec(sh, n, c) {
                found(rec);
            }
        }
        "Button" => {
            let inner = n.descendants().find(|d| d.is_element() && d.tag_name().name() == "State").unwrap_or(n);
            collect_frames(sh, st, inner, c, found);
        }
        _ => {}
    });
}

/// Parses every story that sits in a frame, splits it across its frames, and renders each
/// frame's HTML into `sh.chunks` (and the text destinations' pages into `sh.dest_pages`).
fn flow_stories(sh: &mut Shared, st: &mut State, story_paths: &[String], frames: Vec<FrameAt>) {
    let mut by_story: Vec<(String, Vec<FrameAt>)> = vec![];
    for f in frames {
        match by_story.iter_mut().find(|(s, _)| *s == f.0.story) {
            Some((_, v)) => v.push(f),
            None => by_story.push((f.0.story.clone(), vec![f])),
        }
    }
    let path_of: HashMap<String, &String> = story_paths.iter().filter_map(|p| Some((p.rsplit('/').next()?.strip_prefix("Story_")?.strip_suffix(".xml")?.to_string(), p))).collect();

    struct Flowed {
        story: Story,
        frames: Vec<(String, Vec<Block>)>,
    }
    let mut flowed: Vec<Flowed> = vec![];
    for (story_id, fs) in by_story {
        let Some(path) = path_of.get(&story_id) else {
            st.warn(format!("story {story_id} is missing from the package; its frames are empty"));
            continue;
        };
        let Some(xml) = st.pkg.text(path) else { continue };
        let doc = match Document::parse(&xml) {
            Ok(d) => d,
            Err(e) => {
                st.warn(format!("{path}: {e}; its text was left out"));
                continue;
            }
        };
        let mut story = text::parse_story(sh, st, doc.root_element());
        // Thread order: follow `next` from the head.
        let ordered = thread_order(fs);
        let slots: Vec<Slot> = ordered.iter().map(|(f, _)| f.slot.clone()).collect();
        if slots.len() > 1 {
            st.warn(format!("story {story_id} runs through {} linked frames; its text was divided between them by an estimate of line breaks, so check where each frame's text ends", slots.len()));
        }
        let blocks = std::mem::take(&mut story.blocks);
        let parts = text::distribute(blocks, &slots);
        let frames: Vec<(String, Vec<Block>)> = ordered.iter().zip(parts).map(|((f, page), b)| {
            for d in text::dests(&b) {
                if let Some(p) = page {
                    sh.dest_pages.insert(d, p.clone());
                }
            }
            (f.id.clone(), b)
        }).collect();
        flowed.push(Flowed { story, frames });
    }
    let chunks: HashMap<String, String> = {
        let href = |t: &LinkTarget| sh.href(t);
        let r = Resolver { href: Some(&href) };
        let mut out = HashMap::new();
        for fl in &flowed {
            for (fid, blocks) in &fl.frames {
                if blocks.is_empty() {
                    continue;
                }
                out.insert(fid.clone(), text::render_frame(blocks, &fl.story, &r));
            }
        }
        out
    };
    sh.chunks = chunks;
}

fn thread_order(frames: Vec<FrameAt>) -> Vec<FrameAt> {
    let ids: HashSet<&str> = frames.iter().map(|(f, _)| f.id.as_str()).collect();
    let mut order: Vec<usize> = vec![];
    let mut seen: HashSet<usize> = HashSet::new();
    let by_id: HashMap<&str, usize> = frames.iter().enumerate().map(|(i, (f, _))| (f.id.as_str(), i)).collect();
    for (i, (f, _)) in frames.iter().enumerate() {
        let is_head = f.prev.as_deref().is_none_or(|p| !ids.contains(p));
        if !is_head || seen.contains(&i) {
            continue;
        }
        let mut cur = Some(i);
        while let Some(c) = cur {
            if !seen.insert(c) {
                break;
            }
            order.push(c);
            cur = frames[c].0.next.as_deref().and_then(|n| by_id.get(n)).copied();
        }
    }
    for i in 0..frames.len() {
        if seen.insert(i) {
            order.push(i);
        }
    }
    let mut slots: Vec<Option<FrameAt>> = frames.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

// ---------------------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------------------

fn find_object<'a>(book: &'a mut Book, id: &str) -> Option<&'a mut Object> {
    fn in_list<'a>(list: &'a mut [Object], id: &str) -> Option<&'a mut Object> {
        list.iter_mut().find(|o| o.id == id)
    }
    for p in &mut book.pages {
        if let Some(o) = in_list(&mut p.objects, id) {
            return Some(o);
        }
    }
    for m in &mut book.masters {
        if let Some(o) = in_list(&mut m.below, id) {
            return Some(o);
        }
        if let Some(o) = in_list(&mut m.above, id) {
            return Some(o);
        }
    }
    None
}

fn resolve_behaviors(sh: &Shared, st: &mut State, book: &mut Book) {
    let first = book.pages.first().map(|p| p.id.clone());
    let last = book.pages.last().map(|p| p.id.clone());
    let pending = std::mem::take(&mut st.pending);
    for (oid, behaviors) in pending {
        let mut actions = vec![];
        for b in behaviors {
            let targets = |refs: &[String], st: &State| -> Vec<Target> { refs.iter().filter_map(|r| st.targets.get(r).cloned()).collect() };
            match b {
                Behavior::Url(u) => match safe_url(&u) {
                    Some(url) => actions.push(Action::OpenUrl { url }),
                    None => st.warn(format!("a button's link {u} is not a web address and was skipped")),
                },
                Behavior::Next => actions.push(Action::NextPage),
                Behavior::Prev => actions.push(Action::PrevPage),
                Behavior::First => actions.extend(first.clone().map(|page| Action::GoToPage { page })),
                Behavior::Last => actions.extend(last.clone().map(|page| Action::GoToPage { page })),
                Behavior::Page(p) => match sh.page_ids.get(&p) {
                    Some(id) => actions.push(Action::GoToPage { page: id.clone() }),
                    None => st.warn(format!("a button goes to page {p}, which is not in the book")),
                },
                Behavior::Show(r) | Behavior::Hide(r) | Behavior::Toggle(r) if targets(&r, st).is_empty() => {
                    st.warn("a show/hide button points at objects that were not imported".to_string());
                }
                Behavior::Show(r) => actions.push(Action::Show { targets: targets(&r, st), effect: Effect::default() }),
                Behavior::Hide(r) => actions.push(Action::Hide { targets: targets(&r, st), effect: Effect::default() }),
                Behavior::Toggle(r) => actions.push(Action::Toggle { targets: targets(&r, st), effect: Effect::default() }),
                Behavior::Unsupported(name) => st.unsupported(format!("button action {name}")),
            }
        }
        if actions.is_empty() {
            continue;
        }
        // Objects that start hidden because a button reveals them stay as authored (Visible=false).
        if let Some(o) = find_object(book, &oid) {
            o.bindings.push(Binding { on: Trigger::Tap, actions });
        }
    }
}
