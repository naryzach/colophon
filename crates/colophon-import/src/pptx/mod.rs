//! PowerPoint (`.pptx`) importer.
//!
//! A `.pptx` is a zip of OOXML parts: `ppt/presentation.xml` (slide size and order), one
//! `ppt/slides/slideN.xml` per slide, the layouts and master they inherit from, the theme and the
//! media. This reads the real shapes, not pictures of the slides:
//!
//! * text boxes with their runs (bold, italic, underline, colour, size, font, alignment, bullets,
//!   spacing), placeholders resolved through layout and master, pictures (crop, rotation, flips),
//!   rectangles, rounded rectangles, ellipses, custom shapes and lines (as inline SVG), shadows,
//!   groups (flattened with their transforms), tables, video and audio, backgrounds;
//! * slide-jump hyperlinks (`ppaction://hlinksldjump`, next / previous / first / last slide) and
//!   web links, as tap actions.
//!
//! Two modes (see [`Options`]):
//!
//! * pages (default): one Colophon page per slide, links become go-to-page actions;
//! * deck: one page holding the whole interactive deck. Every slide's objects share the tags
//!   `dk-<key>` and `dk-<key>-sN`, only the first slide is visible, and a slide-jump link hides
//!   `dk-<key>` and shows `dk-<key>-sTARGET`.
//!
//! Charts, SmartArt, EMF/WMF pictures, animations, linked media and ink are reported in
//! [`ImportReport::unsupported`] and, where there is something to see, replaced by a placeholder.

mod color;
mod convert;
mod frame;
mod pkg;
mod text;
mod vector;
mod xml;

#[cfg(test)]
mod tests;

use crate::ImportReport;
use color::{ClrMap, Env, Fill, Theme};
use colophon_core::assets::{kind_of, sanitize_file_name};
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use convert::{PartCtx, Styles, page_id};
use pkg::{Package, Rels};
use roxmltree::{Document, Node};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use text::TextStyle;
use vector::{Affine, Placed};
use xml::{attr, attr_f64, child, children, elements, name, path, text_of};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("not a PowerPoint file: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{part}: {source}")]
    Xml { part: String, source: roxmltree::Error },
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// How to import.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Put the whole deck on one page (tagged objects, slide jumps show/hide) instead of one page per slide.
    pub deck: bool,
    /// Name used in the deck's tags (`dk-<key>`); defaults to the file name.
    pub key: Option<String>,
    /// Scale the page to this width in pixels (the slide's own size is 96 px per inch).
    pub width: Option<f32>,
}

/// Where a slide-jump link goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Slide(usize),
    Next,
    Prev,
    First,
    Last,
    Url(String),
}

#[derive(Debug, Clone)]
pub(crate) enum Mode {
    Pages,
    Deck { key: String },
}

pub(crate) struct Conv<R: Read + Seek> {
    pub pkg: Package<R>,
    pub report: ImportReport,
    /// Pixels per EMU.
    pub k: f64,
    pub mode: Mode,
    pub assets_dir: PathBuf,
    used: HashMap<String, String>,
    taken: HashSet<String>,
    next_id: u64,
    pub slide_parts: Vec<String>,
    pub cur_slide: usize,
    /// Text of the current slide's title placeholder.
    pub title: Option<String>,
    pub fonts: BTreeSet<String>,
}

impl<R: Read + Seek> Conv<R> {
    pub fn warn(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if !self.report.warnings.contains(&m) && self.report.warnings.len() < 200 {
            self.report.warnings.push(m);
        }
    }

    pub fn unsupported(&mut self, what: impl Into<String>) {
        *self.report.unsupported.entry(what.into()).or_default() += 1;
    }

    pub fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn object_id(&mut self) -> String {
        format!("o{}", self.take_id())
    }

    /// Copies a media part into the project the first time it is used; returns its asset path.
    pub fn asset(&mut self, part: &str) -> Option<String> {
        if let Some(p) = self.used.get(part) {
            return Some(p.clone());
        }
        let file = part.rsplit('/').next().unwrap_or(part);
        let name = sanitize_file_name(file);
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
        if let Some(parent) = target.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                self.warn(format!("cannot create {}: {e}", parent.display()));
                return None;
            }
        }
        let copied = File::create(&target).and_then(|mut out| self.pkg.copy_to(part, &mut out));
        match copied {
            Ok(bytes) => {
                self.report.assets += 1;
                self.report.asset_bytes += bytes;
            }
            Err(e) => {
                self.warn(format!("could not copy {part}: {e}"));
                let _ = fs::remove_file(&target);
                return None;
            }
        }
        self.taken.insert(rel.clone());
        self.used.insert(part.to_string(), rel.clone());
        Some(rel)
    }
}

/// What the slide's background turned out to be.
enum Bg {
    Color(Color),
    /// A picture or gradient, as a full-page object.
    Object(Box<Object>),
}

struct SlideSrc {
    part: String,
    xml: String,
    rels: Rels,
}

/// Imports `src` (a `.pptx` file) into a new project folder `dest`, one page per slide.
pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    import_with(src, dest, &Options::default())
}

fn key_from(stem: &str) -> String {
    let mut key = String::new();
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() {
            key.push(c.to_ascii_lowercase());
        } else if !key.ends_with('-') {
            key.push('-');
        }
    }
    let key = key.trim_matches('-').to_string();
    if key.is_empty() { "deck".into() } else { key }
}

pub fn import_with(src: &Path, dest: &Path, opts: &Options) -> Result<ImportReport> {
    let file = File::open(src).map_err(|source| Error::Io { path: src.to_path_buf(), source })?;
    let mut pkg = Package::open(BufReader::new(file))?;

    // The presentation and its slides.
    let root_rels = pkg.rels("");
    let pres_part = root_rels.first_of("officeDocument").map_or_else(|| "ppt/presentation.xml".to_string(), |r| r.target.clone());
    let pres_xml = pkg.require_text(&pres_part)?;
    let pres_rels = pkg.rels(&pres_part);
    let pres_doc = Document::parse(&pres_xml).map_err(|source| Error::Xml { part: pres_part.clone(), source })?;
    let pres = pres_doc.root_element();
    let size_node = child(pres, "sldSz").ok_or_else(|| Error::Msg("presentation.xml has no slide size".into()))?;
    let (cx_emu, cy_emu) = (attr_f64(size_node, "cx").unwrap_or(9144000.0), attr_f64(size_node, "cy").unwrap_or(6858000.0));
    let scale = opts.width.filter(|w| *w > 0.0).map_or(1.0, |w| f64::from(w) / (cx_emu / 9525.0));
    let k = scale / 9525.0;
    let page_w = (cx_emu * k) as f32;
    let page_h = (cy_emu * k) as f32;

    let mut slide_parts: Vec<String> = vec![];
    if let Some(list) = child(pres, "sldIdLst") {
        for s in children(list, "sldId") {
            let rid = s.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value());
            if let Some(rel) = rid.and_then(|r| pres_rels.get(r)) {
                slide_parts.push(rel.target.clone());
            }
        }
    }
    if slide_parts.is_empty() {
        return Err(Error::Msg("the presentation has no slides".into()));
    }

    // Read every part the slides need before parsing (documents borrow their text).
    let mut slides: Vec<SlideSrc> = vec![];
    for part in &slide_parts {
        let xml = pkg.require_text(part)?;
        let rels = pkg.rels(part);
        slides.push(SlideSrc { part: part.clone(), xml, rels });
    }
    let mut xml_by_part: HashMap<String, String> = HashMap::new();
    let mut rels_by_part: HashMap<String, Rels> = HashMap::new();
    let mut themes: HashMap<String, Theme> = HashMap::new();
    let mut notes_slides = 0usize;
    for s in &slides {
        if let Some(layout) = s.rels.first_of("slideLayout").map(|r| r.target.clone()) {
            if !xml_by_part.contains_key(&layout) {
                if let Some(x) = pkg.text(&layout) {
                    xml_by_part.insert(layout.clone(), x);
                    rels_by_part.insert(layout.clone(), pkg.rels(&layout));
                }
            }
            let master = rels_by_part.get(&layout).and_then(|r| r.first_of("slideMaster")).map(|r| r.target.clone());
            if let Some(master) = master {
                if !xml_by_part.contains_key(&master) {
                    if let Some(x) = pkg.text(&master) {
                        xml_by_part.insert(master.clone(), x);
                        let mr = pkg.rels(&master);
                        if let Some(theme) = mr.first_of("theme").and_then(|t| pkg.text(&t.target)) {
                            themes.insert(master.clone(), Theme::parse(&theme));
                        }
                        rels_by_part.insert(master.clone(), mr);
                    }
                }
            }
        }
        if let Some(n) = s.rels.first_of("notesSlide") {
            if let Some(x) = pkg.text(&n.target) {
                if let Ok(d) = Document::parse(&x) {
                    // Notes pages repeat the slide number and the slide image; look for real text.
                    let words: String = d.descendants().filter(|n| n.is_element() && name(*n) == "sp").filter(|sp| !sp.descendants().any(|d| d.is_element() && name(d) == "ph" && matches!(attr(d, "type"), Some("sldNum" | "sldImg" | "hdr" | "ftr" | "dt")))).map(text_of).collect();
                    if words.chars().any(|c| c.is_alphabetic()) {
                        notes_slides += 1;
                    }
                }
            }
        }
    }
    let layout_docs: HashMap<&str, Document> = xml_by_part.iter().filter_map(|(k, v)| Document::parse(v).ok().map(|d| (k.as_str(), d))).collect();
    let slide_docs: Vec<Document> = slides
        .iter()
        .map(|s| Document::parse(&s.xml).map_err(|source| Error::Xml { part: s.part.clone(), source }))
        .collect::<Result<_>>()?;
    let default_theme = Theme::default();

    // Metadata.
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Presentation".into());
    let core = pkg.text("docProps/core.xml");
    let core_doc = core.as_deref().and_then(|c| Document::parse(c).ok());
    let core_text = |tag: &str| core_doc.as_ref().and_then(|d| d.descendants().find(|n| n.is_element() && name(*n) == tag).map(text_of)).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let generic = |t: &str| {
        let t = t.trim().to_ascii_lowercase();
        t.is_empty() || t == "powerpoint presentation" || t.starts_with("presentation") || t == "untitled" || t.starts_with("slide")
    };
    let title = core_text("title").filter(|t| !generic(t)).unwrap_or_else(|| stem.clone());

    let mode = if opts.deck { Mode::Deck { key: opts.key.as_deref().map_or_else(|| key_from(&stem), key_from) } } else { Mode::Pages };

    // Project folder.
    let mut project = Project::create(dest, &title)?;
    let mut book = Book::new(&title);
    book.pages.clear();
    book.page_size = Size { w: page_w, h: page_h };
    book.meta.title = title.clone();
    if let Some(a) = core_text("creator") {
        book.meta.authors = vec![a];
    }
    if let Some(d) = core_text("description") {
        book.meta.description = d;
    }
    if let Some(l) = core_text("language") {
        book.meta.language = l;
    }

    let mut conv = Conv {
        pkg,
        report: ImportReport::default(),
        k,
        mode: mode.clone(),
        assets_dir: project.assets_dir(),
        used: HashMap::new(),
        taken: HashSet::new(),
        next_id: 0,
        slide_parts: slide_parts.clone(),
        cur_slide: 0,
        title: None,
        fonts: BTreeSet::new(),
    };
    conv.report.title = title.clone();
    conv.report.page_size = (page_w, page_h);

    let page_placed = Placed { x: 0.0, y: 0.0, w: f64::from(page_w), h: f64::from(page_h), rot: 0.0, flip: false };
    let m0 = Affine::scale(k, k);
    let mut hidden_slides = 0usize;

    // Colophon masters made from layouts (pages mode), by layout part.
    let mut layout_masters: HashMap<String, Option<String>> = HashMap::new();
    let mut deck_objects: Vec<Object> = vec![];
    let mut deck_bg: Option<Color> = None;

    for (i, s) in slides.iter().enumerate() {
        conv.cur_slide = i;
        conv.title = None;
        let sdoc = &slide_docs[i];
        let sroot = sdoc.root_element();
        if attr(sroot, "show") == Some("0") {
            hidden_slides += 1;
        }

        let layout_part = s.rels.first_of("slideLayout").map(|r| r.target.clone());
        let master_part = layout_part.as_ref().and_then(|l| rels_by_part.get(l)).and_then(|r| r.first_of("slideMaster")).map(|r| r.target.clone());
        let layout_doc = layout_part.as_ref().and_then(|l| layout_docs.get(l.as_str()));
        let master_doc = master_part.as_ref().and_then(|m| layout_docs.get(m.as_str()));
        let theme = master_part.as_ref().and_then(|m| themes.get(m)).unwrap_or(&default_theme);

        let mut clr = ClrMap::default();
        if let Some(c) = master_doc.and_then(|d| child(d.root_element(), "clrMap")) {
            clr.overlay(c);
        }
        for root in [layout_doc.map(|d| d.root_element()), Some(sroot)].into_iter().flatten() {
            if let Some(o) = child(root, "clrMapOvr").and_then(|c| child(c, "overrideClrMapping")) {
                clr.overlay(o);
            }
        }
        let env = Env { theme, map: &clr };

        let mut styles = Styles::default();
        if let Some(d) = child(pres, "defaultTextStyle") {
            styles.default = TextStyle::parse(d, env);
        }
        if let Some(tx) = master_doc.and_then(|d| child(d.root_element(), "txStyles")) {
            let parse = |n: &str| child(tx, n).map(|s| TextStyle::parse(s, env)).unwrap_or_default();
            styles.title = parse("titleStyle");
            styles.body = parse("bodyStyle");
            styles.other = parse("otherStyle");
        }

        let empty_rels = Rels::default();
        let layout_rels = layout_part.as_ref().and_then(|l| rels_by_part.get(l)).unwrap_or(&empty_rels);
        let master_rels = master_part.as_ref().and_then(|m| rels_by_part.get(m)).unwrap_or(&empty_rels);
        let slide_cx = PartCtx { part: &s.part, rels: &s.rels, env, layout: layout_doc, master: master_doc, styles: &styles, template: false };
        let layout_cx = layout_part.as_ref().zip(layout_doc).map(|(p, _)| PartCtx { part: p, rels: layout_rels, env, layout: None, master: None, styles: &styles, template: true });
        let master_cx = master_part.as_ref().zip(master_doc).map(|(p, _)| PartCtx { part: p, rels: master_rels, env, layout: None, master: None, styles: &styles, template: true });

        // Backgrounds: the slide's own, else the layout's, else the master's.
        let own_bg = conv.background(&slide_cx, sroot, page_placed);
        let inherited_bg = match (&layout_cx, layout_doc) {
            (Some(c), Some(d)) => conv.background(c, d.root_element(), page_placed),
            _ => None,
        }
        .or_else(|| match (&master_cx, master_doc) {
            (Some(c), Some(d)) => conv.background(c, d.root_element(), page_placed),
            _ => None,
        });

        // Layout and master shapes (logos, footers, rules).
        let show_master = attr(sroot, "showMasterSp") != Some("0");
        let layout_hides_master = layout_doc.is_some_and(|d| attr(d.root_element(), "showMasterSp") == Some("0"));
        let decor = |conv: &mut Conv<_>| -> Vec<Object> {
            let mut v = vec![];
            if show_master && !layout_hides_master {
                if let (Some(c), Some(d)) = (&master_cx, master_doc) {
                    if let Some(t) = path(d.root_element(), &["cSld", "spTree"]) {
                        conv.tree(c, t, &m0, &mut v);
                    }
                }
            }
            if show_master {
                if let (Some(c), Some(d)) = (&layout_cx, layout_doc) {
                    if let Some(t) = path(d.root_element(), &["cSld", "spTree"]) {
                        conv.tree(c, t, &m0, &mut v);
                    }
                }
            }
            v
        };

        // Animations and transitions are not carried over.
        if sroot.descendants().any(|n| n.is_element() && name(n) == "timing") {
            conv.unsupported("animation (slides)");
        }
        if sroot.descendants().any(|n| n.is_element() && name(n) == "transition" && elements(n).next().is_some()) {
            conv.unsupported("slide transition (slides)");
        }

        let mut objects: Vec<Object> = vec![];
        if let Some(tree) = path(sroot, &["cSld", "spTree"]) {
            conv.tree(&slide_cx, tree, &m0, &mut objects);
        }

        match &mode {
            Mode::Pages => {
                let mut page = Page { id: page_id(i), title: conv.title.take().filter(|t| !t.is_empty()).unwrap_or_else(|| format!("Slide {}", i + 1)), chapter: None, master: None, no_master: !show_master, background: None, objects: vec![] };
                match own_bg {
                    Some(Bg::Color(c)) => page.background = Some(c),
                    Some(Bg::Object(o)) => page.objects.push(*o),
                    None => {}
                }
                // The layout becomes a Colophon master (shared by every slide that uses it).
                if show_master {
                    if let Some(lp) = &layout_part {
                        if !layout_masters.contains_key(lp) {
                            let below = decor(&mut conv);
                            let mut bg_color = None;
                            let mut below = below;
                            match inherited_bg {
                                Some(Bg::Color(c)) => bg_color = Some(c),
                                Some(Bg::Object(o)) => below.insert(0, *o),
                                None => {}
                            }
                            let id = if below.is_empty() && bg_color.is_none() {
                                None
                            } else {
                                let id = format!("m{}", book.masters.len() + 1);
                                let name = layout_doc.and_then(|d| path(d.root_element(), &["cSld"])).and_then(|c| attr(c, "name")).filter(|n| !n.is_empty()).map_or_else(|| format!("Layout {}", book.masters.len() + 1), String::from);
                                book.masters.push(Master { id: id.clone(), name, background: bg_color, below, above: vec![] });
                                Some(id)
                            };
                            layout_masters.insert(lp.clone(), id);
                        }
                        page.master = layout_masters.get(lp).cloned().flatten();
                    }
                }
                page.objects.extend(objects);
                book.pages.push(page);
                conv.report.pages += 1;
            }
            Mode::Deck { key } => {
                let mut slide_objs: Vec<Object> = vec![];
                match own_bg.or(inherited_bg) {
                    Some(Bg::Color(c)) => {
                        if i == 0 {
                            deck_bg = Some(c);
                        } else if deck_bg != Some(c) {
                            let mut o = Object::new(conv.object_id(), "Background", Rect::new(0.0, 0.0, page_w, page_h), Kind::Shape(ShapeBox::default()));
                            o.appearance.fill = Some(c);
                            o.locked = true;
                            slide_objs.push(o);
                        }
                    }
                    Some(Bg::Object(o)) => slide_objs.push(*o),
                    None => {}
                }
                slide_objs.extend(decor(&mut conv));
                slide_objs.extend(objects);
                let n = i + 1;
                for mut o in slide_objs {
                    if !o.hidden {
                        o.tags = vec![format!("dk-{key}"), format!("dk-{key}-s{n}")];
                        o.hidden = i > 0;
                    }
                    if i > 0 || o.name.is_empty() {
                        o.name = format!("s{n} {}", o.name).trim().to_string();
                    }
                    deck_objects.push(o);
                }
            }
        }
    }

    if let Mode::Deck { key } = &mode {
        conv.report.pages = 1;
        book.pages.push(Page { id: page_id(0), title: title.clone(), chapter: None, master: None, no_master: false, background: deck_bg, objects: deck_objects });
        let _ = key;
    }

    // Report.
    let mut objects = 0usize;
    for p in &book.pages {
        walk_all(&p.objects, &mut |_| objects += 1);
    }
    for m in &book.masters {
        walk_all(&m.below, &mut |_| objects += 1);
    }
    conv.report.objects = objects;
    if hidden_slides > 0 {
        conv.warn(format!("{hidden_slides} slide(s) are hidden in the slide show; they were imported and can be reached by links"));
    }
    if notes_slides > 0 {
        conv.warn(format!("speaker notes on {notes_slides} slide(s) were not imported"));
    }
    if matches!(mode, Mode::Deck { .. }) {
        conv.warn(format!("deck mode: all {} slides are on one page; only the first starts visible", slides.len()));
    }
    if !conv.fonts.is_empty() {
        let list: Vec<String> = conv.fonts.iter().take(25).cloned().collect();
        conv.warn(format!("fonts used by the deck (not embedded; add them to the book or readers will substitute): {}", list.join(", ")));
    }

    book.sync_next_id();
    book.next_id = book.next_id.max(conv.next_id);
    let report = conv.report;
    project.book = book;
    project.save()?;
    Ok(report)
}

impl<R: Read + Seek> Conv<R> {
    /// The background defined by a slide, layout or master (`p:cSld/p:bg`).
    fn background(&mut self, cx: &PartCtx, root: Node, page: Placed) -> Option<Bg> {
        let bg = path(root, &["cSld", "bg"])?;
        let (fill, ph) = if let Some(pr) = child(bg, "bgPr") {
            (Fill::parse_in(pr)?, None)
        } else if let Some(r) = child(bg, "bgRef") {
            let idx = attr_f64(r, "idx")? as usize;
            let ph = color::ColorSpec::in_parent(r).map(|c| c.resolve(cx.env, None));
            let f = if idx >= 1001 { cx.env.theme.bg_fills.get(idx - 1001) } else { cx.env.theme.fills.get(idx.checked_sub(1)?) };
            (f.cloned()?, ph)
        } else {
            return None;
        };
        match &fill {
            Fill::None => None,
            Fill::Solid(_) | Fill::Patt(_) => fill.flat(cx.env, ph).map(Bg::Color),
            Fill::Grad(g) => {
                let frame = Rect::new(0.0, 0.0, page.w as f32, page.h as f32);
                let mut o = Object::new(self.object_id(), "Background", frame, Kind::Shape(ShapeBox::default()));
                o.css = Self::gradient_style(g, cx.env, ph);
                o.locked = true;
                Some(Bg::Object(Box::new(o)))
            }
            Fill::Blip(b) => {
                let mut o = self.blip_object(cx, b, page, "Background", "", b.crop)?;
                o.locked = true;
                o.decorative = true;
                Some(Bg::Object(Box::new(o)))
            }
        }
    }
}
