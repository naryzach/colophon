//! iBooks Author (`.ibooks`) importer.
//!
//! Source choice: the **exported `.ibooks`**, not the `.iba` authoring bundle. An `.ibooks` file is a
//! zip of XHTML + CSS (EPUB 2 with Apple extensions): every text style is already resolved into CSS
//! classes, every page of the landscape layout lists its objects with exact positions
//! (`@page ::nth-instance { ::slot(id) { left; top; width; height; z-index } }`), widgets carry their
//! data in plain attributes (gallery items, review questions with answer weights, pop-over text) and
//! the body text marks each page break with an `<a class="pageShape">` anchor. The `.iba` index.xml
//! (SF-XML with thousands of cross-referenced styles) holds the same content in a private
//! serialisation that would have to be re-implemented style by style; see docs/DESIGN.md.
//!
//! What is converted: pages (the landscape/paginated layout), text with its styles (the body text
//! cut into one text box per page, wrapped around images), shapes, images, tables, galleries, review
//! widgets (multiple choice -> quiz; drag-the-label questions -> tap-to-reveal labels), pop-overs
//! (hidden cards shown by their trigger), interactive images (tap a label to read its description),
//! frames with video, the glossary (as pages, with links), chapters and metadata. Keynote (`.kpf`)
//! widgets become decks: every slide is drawn to a picture (`keynote.rs`) with transparent buttons on
//! its tap rectangles; a deck that cannot be drawn falls back to its cover picture.

mod css;
mod keynote;
mod pack;
mod text;
mod widgets;

use crate::report::ImportReport;
use colophon_core::assets::{kind_of, sanitize_file_name};
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use css::{Decls, PageTemplate, Sheet, Slot};
use pack::{Pack, resolve};
use roxmltree::{Document, Node};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use text::{HtmlWriter, LinkMap, css_color};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("not an .ibooks file: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{file}: {source}")]
    Xml { file: String, source: roxmltree::Error },
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

const XLINK: &str = "http://www.w3.org/1999/xlink";
const OPS: &str = "http://www.idpf.org/2007/ops";
const DC: &str = "http://purl.org/dc/elements/1.1/";

// ---------------------------------------------------------------------------------------
// small XML helpers
// ---------------------------------------------------------------------------------------

pub(crate) fn el<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == tag)
}

pub(crate) fn els<'a, 'i>(n: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == tag)
}

/// First descendant element with this tag name.
pub(crate) fn find<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.descendants().find(|c| c.is_element() && c.tag_name().name() == tag)
}

pub(crate) fn attr<'a>(n: Node<'a, '_>, name: &str) -> &'a str {
    n.attribute(name).unwrap_or("")
}

fn text_of(n: Node) -> String {
    n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect()
}

/// `affineGeometry(w,h,a,b,c,d,tx,ty)` -> (w, h, tx, ty)
pub(crate) fn geometry(v: &str) -> Option<(f32, f32, f32, f32)> {
    let inner = v.trim().strip_prefix("affineGeometry(")?.strip_suffix(')')?;
    let n: Vec<f32> = inner.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    (n.len() == 8).then(|| (n[0], n[1], n[6], n[7]))
}

/// `"M 0 0 L 668 0.00002"` -> all coordinate pairs (curves contribute their control points).
fn path_points(d: &str) -> Vec<(f32, f32)> {
    let nums: Vec<f32> = d
        .split(|c: char| c.is_alphabetic() || c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect();
    nums.chunks_exact(2).map(|c| (c[0], c[1])).collect()
}

fn bbox(points: &[(f32, f32)]) -> Option<Rect> {
    let first = points.first()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.0, first.1, first.0, first.1);
    for (x, y) in points {
        x0 = x0.min(*x);
        y0 = y0.min(*y);
        x1 = x1.max(*x);
        y1 = y1.max(*y);
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

// ---------------------------------------------------------------------------------------
// one content file
// ---------------------------------------------------------------------------------------

/// Everything needed to read one `contentN.xhtml`.
pub(crate) struct Doc<'a, 'i> {
    pub ids: HashMap<&'a str, Node<'a, 'i>>,
    pub sheet: Sheet,
    /// Average colour of each SVG gradient (`url(#SVG_DEF_3)` fills).
    pub paints: HashMap<String, Color>,
    pub clips: HashMap<String, Rect>,
}

impl Doc<'_, '_> {
    pub fn paint(&self, v: &str) -> Option<Color> {
        let v = v.trim();
        if let Some(id) = v.strip_prefix("url(#").and_then(|s| s.strip_suffix(')')) {
            return self.paints.get(id).copied();
        }
        css_color(v)
    }

    /// Fill, outline and shadow from a class set (`fill`, `stroke`, `stroke-width`, `box-shadow`).
    pub fn appearance(&self, d: &Decls, radius: f32) -> Appearance {
        let mut a = Appearance { radius, ..Default::default() };
        a.fill = d.get("fill").and_then(|f| self.paint(f));
        if let (Some(c), Some(w)) = (d.get("stroke").and_then(|s| self.paint(s)), d.len("stroke-width")) {
            if w > 0.0 {
                a.border = Some(Border { color: c, width: w, style: BorderStyle::Solid });
            }
        }
        if let Some(s) = d.get("box-shadow").filter(|s| *s != "none") {
            a.shadow = parse_shadow(s);
        }
        a
    }
}

/// `0.0pt 1.0pt 3.0pt rgba(0,0,0,0.700000)`
fn parse_shadow(s: &str) -> Option<Shadow> {
    let split = s.find("rgb").or_else(|| s.find('#'))?;
    let color = css_color(s[split..].trim())?;
    let n: Vec<f32> = s[..split].split_whitespace().filter_map(css::length).collect();
    (n.len() >= 3).then(|| Shadow { color, dx: n[0], dy: n[1], blur: n[2], spread: n.get(3).copied().unwrap_or(0.0) })
}

fn read_svg_defs(xml: &str) -> (HashMap<String, Color>, HashMap<String, Rect>) {
    let mut paints = HashMap::new();
    let mut clips = HashMap::new();
    let Ok(doc) = Document::parse_with_options(xml, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }) else {
        return (paints, clips);
    };
    for n in doc.descendants().filter(|n| n.is_element()) {
        let id = attr(n, "id");
        match n.tag_name().name() {
            "linearGradient" | "radialGradient" if !id.is_empty() => {
                let mut sum = [0f32; 4];
                let mut count = 0f32;
                for stop in n.children().filter(|c| c.is_element() && c.tag_name().name() == "stop") {
                    // Colour and opacity are attributes or a `style` string.
                    let style = attr(stop, "style");
                    let get = |name: &str| -> Option<String> {
                        stop.attribute(name).map(String::from).or_else(|| {
                            style.split(';').find_map(|p| p.split_once(':').filter(|(k, _)| k.trim() == name).map(|(_, v)| v.trim().to_string()))
                        })
                    };
                    let c = get("stop-color").and_then(|c| css_color(&c)).unwrap_or(Color::WHITE);
                    let o = get("stop-opacity").and_then(|o| o.parse::<f32>().ok()).unwrap_or(1.0);
                    sum[0] += f32::from(c.r);
                    sum[1] += f32::from(c.g);
                    sum[2] += f32::from(c.b);
                    sum[3] += f32::from(c.a) * o;
                    count += 1.0;
                }
                if count > 0.0 {
                    paints.insert(id.to_string(), Color::rgba((sum[0] / count) as u8, (sum[1] / count) as u8, (sum[2] / count) as u8, (sum[3] / count) as u8));
                }
            }
            "clipPath" if !id.is_empty() => {
                let pts: Vec<(f32, f32)> = n.descendants().filter(|d| d.is_element() && d.tag_name().name() == "path").flat_map(|p| path_points(attr(p, "d"))).collect();
                if let Some(b) = bbox(&pts) {
                    clips.insert(id.to_string(), b);
                }
            }
            _ => {}
        }
    }
    (paints, clips)
}

// ---------------------------------------------------------------------------------------
// the importer
// ---------------------------------------------------------------------------------------

pub(crate) struct Importer {
    pub pack: Pack,
    pub report: ImportReport,
    assets_dir: PathBuf,
    used: HashMap<String, String>,
    taken: HashSet<String>,
    next: u64,
    pub links: LinkMap,
    /// pop-over widget id -> the object id of its card (so triggers and cards agree)
    pub popovers: HashMap<String, String>,
    /// pop-over widget ids whose card was created / that some trigger opens (per content file)
    pub popover_made: Vec<String>,
    popover_triggered: HashSet<String>,
    /// directory of the OPF inside the zip, e.g. `OPS`
    pub base: String,
}

impl Importer {
    pub fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    /// Reserves a unique asset path for a file called `file` and makes sure its folder exists.
    fn asset_target(&mut self, file: &str) -> Option<(String, PathBuf)> {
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
                self.report.warn(format!("cannot create {}: {e}", parent.display()));
                return None;
            }
        }
        self.taken.insert(rel.clone());
        Some((rel, target))
    }

    /// Stores a file the importer made itself (a rendered Keynote slide); returns its asset path.
    pub fn write_asset(&mut self, file: &str, bytes: &[u8]) -> Option<String> {
        let (rel, target) = self.asset_target(file)?;
        if let Err(e) = fs::write(&target, bytes) {
            self.report.warn(format!("could not write {}: {e}", target.display()));
            return None;
        }
        self.report.assets += 1;
        self.report.asset_bytes += bytes.len() as u64;
        Some(rel)
    }

    /// Copies a file out of the package the first time it is used; returns its asset path.
    pub fn asset(&mut self, zip_path: &str) -> Option<String> {
        if let Some(p) = self.used.get(zip_path) {
            return Some(p.clone());
        }
        if !self.pack.has(zip_path) {
            self.report.warn(format!("{zip_path} is missing from the package"));
            return None;
        }
        let file = zip_path.rsplit('/').next().unwrap_or(zip_path);
        let (rel, target) = self.asset_target(file)?;
        match self.pack.copy_to(zip_path, &target) {
            Ok(bytes) => {
                self.report.assets += 1;
                self.report.asset_bytes += bytes;
            }
            Err(e) => {
                self.report.warn(format!("could not copy {zip_path}: {e}"));
                return None;
            }
        }
        self.used.insert(zip_path.to_string(), rel.clone());
        Some(rel)
    }

    /// An asset referenced from a content file (`assets/images/a%20b.jpg`).
    pub fn asset_href(&mut self, href: &str) -> Option<String> {
        let path = resolve(&self.base.clone(), href);
        self.asset(&path)
    }

    pub fn object(&mut self, name: impl Into<String>, frame: Rect, kind: Kind) -> Object {
        let id = self.id("o");
        Object::new(id, name, frame, kind)
    }

    /// A visible placeholder for something that could not be converted.
    pub fn placeholder(&mut self, what: &str, label: &str, frame: Rect) -> Object {
        self.report.unsupported(what.to_string());
        self.report.warn(format!("{what} {label:?} is not supported; a placeholder was added"));
        let mut t = TextBox::new(format!(
            "<p style=\"margin:0;color:#b3261e\"><b>Not imported:</b> iBooks {}{}</p>",
            colophon_core::xhtml::escape_text(what),
            if label.is_empty() { String::new() } else { format!(" “{}”", colophon_core::xhtml::escape_text(label)) }
        ));
        t.padding = 8.0;
        let mut o = self.object(format!("Not imported: {what}"), frame, Kind::Text(t));
        o.appearance.border = Some(Border { color: Color::rgba(179, 38, 30, 160), width: 1.0, style: BorderStyle::Dashed });
        o
    }

    // -----------------------------------------------------------------------------------
    // pages
    // -----------------------------------------------------------------------------------

    /// Converts one `contentN.xhtml` into its pages.
    fn content_pages(&mut self, file: &str, page_ids: &[String], label: &str, size: (f32, f32)) -> Result<Vec<Page>> {
        let path = format!("{}/{file}", self.base);
        let xml_text = self.pack.text(&path).ok_or_else(|| Error::Msg(format!("{path} is missing")))?;
        let stem = file.trim_end_matches(".xhtml");
        let css_dir = format!("{}/assets/css", self.base);
        let sheet = css::parse(&self.pack.text(&format!("{css_dir}/{stem}.css")).unwrap_or_default());
        let paginated = css::parse(&self.pack.text(&format!("{css_dir}/{stem}-paginated.css")).unwrap_or_default());
        let (paints, clips) = read_svg_defs(&self.pack.text(&format!("{}/assets/svg/{stem}.svg", self.base)).unwrap_or_default());
        let xml = Document::parse_with_options(&xml_text, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).map_err(|source| Error::Xml { file: file.to_string(), source })?;
        let mut ids = HashMap::new();
        for n in xml.descendants().filter(|n| n.is_element()) {
            if let Some(i) = n.attribute("id") {
                ids.entry(i).or_insert(n);
            }
        }
        let doc = Doc { ids, sheet, paints, clips };
        self.popovers.clear();
        self.popover_made.clear();
        self.popover_triggered.clear();

        // The flowing body text, cut at its page markers.
        let body = xml.descendants().find(|n| n.is_element() && n.tag_name().name() == "body");
        let mut by_page: HashMap<usize, String> = HashMap::new();
        let mut inline_notes = 0;
        if let Some(body) = body {
            let mut w = HtmlWriter::new(&doc.sheet, &self.links);
            for c in body.children().filter(|c| c.is_element() && matches!(c.tag_name().name(), "p" | "ul" | "ol")) {
                w.write(c);
            }
            inline_notes = w.note_refs.len();
            let html = w.finish();
            let mut page_no = 1;
            for (marker, chunk) in text::split_at_markers(&html) {
                if let Some(n) = marker.as_deref().and_then(|m| m.strip_prefix("page")).and_then(|n| n.parse::<usize>().ok()) {
                    page_no = n;
                }
                by_page.entry(page_no).or_default().push_str(&chunk);
            }
        }
        if inline_notes > 0 {
            self.report.warn(format!("{file}: {inline_notes} pop-over link(s) sit inside body text; the pop-over card was kept but the text link does not open it"));
        }

        let mut pages = vec![];
        let count = paginated.pages.len().max(1);
        for (i, tpl) in paginated.pages.iter().enumerate() {
            let flow = by_page.remove(&(i + 1));
            let objects = self.page_objects(&doc, tpl, flow.as_deref(), file, size);
            let Some(pid) = page_ids.get(i) else { break };
            let title = if count > 1 { format!("{label} ({}/{count})", i + 1) } else { label.to_string() };
            pages.push(Page { id: pid.clone(), title, chapter: (i == 0 && !label.trim().is_empty()).then(|| label.trim().to_string()), master: None, no_master: false, background: None, objects });
        }
        for key in std::mem::take(&mut self.popover_made) {
            if !self.popover_triggered.contains(&key) {
                self.report.warn(format!("{file}: pop-over {key} has no trigger in the book (nothing opens it); its card was imported hidden"));
            }
        }
        for (n, left) in by_page {
            if !text::is_blank(&left) {
                self.report.warn(format!("{file}: text for page {n} has no text frame on that page and was dropped"));
            }
        }
        Ok(pages)
    }

    fn page_objects(&mut self, doc: &Doc, tpl: &PageTemplate, flow: Option<&str>, file: &str, size: (f32, f32)) -> Vec<Object> {
        let mut order: Vec<(i32, usize, &String)> = tpl.order.iter().enumerate().filter_map(|(i, id)| tpl.slots.get(id).map(|s| (s.z, i, id))).collect();
        order.sort_by_key(|(z, i, _)| (*z, *i));
        let mut out: Vec<Object> = vec![];
        let mut triggers: Vec<(String, String)> = vec![];
        for (_, _, id) in order {
            let slot = &tpl.slots[id];
            // Placeholders that iBooks parks far off the page (the "missing image" icon). Pop-overs are
            // parked there too, on purpose: iBooks shows them next to their trigger.
            let popover = doc.ids.get(id.as_str()).is_some_and(|n| attr(*n, "data-widget-type") == "viewport");
            if !popover && (slot.left > size.0 + 200.0 || slot.left + slot.width < -200.0 || slot.top > size.1 + 200.0 || slot.top + slot.height < -200.0) {
                continue;
            }
            let frame = Rect::new(slot.left, slot.top, slot.width.max(1.0), slot.height.max(1.0));
            if tpl.body.as_deref() == Some(id.as_str()) {
                if let Some(html) = flow.map(|f| text::zero_leading_margin(&text::trim_blank_tail(f))).filter(|f| !text::is_blank(f)) {
                    let html = format!("{}{}", self.wrap_spacers(doc, tpl, slot), html);
                    // A text box's own `columns` balance the text; iBooks fills the first column to the
                    // bottom before starting the next, so the columns are written out explicitly.
                    let html = if slot.columns > 1 {
                        format!("<div data-cl=\"columns\" style=\"height:{}px;column-count:{};column-gap:{}px;column-fill:auto;\">{html}</div>", colophon_core::geom::fmt_num(slot.height), slot.columns, colophon_core::geom::fmt_num(slot.column_gap))
                    } else {
                        html
                    };
                    let o = self.object("Body text", frame, Kind::Text(TextBox::new(html)));
                    out.push(o);
                }
                continue;
            }
            let Some(&node) = doc.ids.get(id.as_str()) else {
                self.report.warn(format!("{file}: slot {id} has no element and was skipped"));
                continue;
            };
            let before = out.len();
            self.convert(doc, node, frame, &mut out);
            // A pop-over trigger: the picture or shape wrapped in `<a epub:type="noteref" href="#...-aside">`.
            if let Some(href) = node.parent().filter(|p| p.is_element() && p.tag_name().name() == "a" && (p.attribute((OPS, "type")) == Some("noteref") || p.attribute("epub:type") == Some("noteref"))).map(|p| attr(p, "href").to_string()) {
                let key = href.trim_start_matches('#').trim_end_matches("-aside").to_string();
                let card = self.popover_id(&key);
                if let Some(first) = out.get_mut(before) {
                    first.bindings.push(Binding { on: Trigger::Tap, actions: vec![Action::Show { targets: vec![Target::Object(card.clone())], effect: Effect { kind: EffectKind::Fade, duration_ms: 200 } }] });
                    triggers.push((first.id.clone(), card));
                    self.popover_triggered.insert(key.clone());
                    self.report.converted("pop-over trigger");
                }
            }
        }
        // iBooks opens a pop-over beside its trigger; the card's own position in the file is parked off-page.
        for (trigger, card) in triggers {
            let Some(t) = out.iter().find(|o| o.id == trigger).map(|o| o.frame) else { continue };
            if let Some(c) = out.iter_mut().find(|o| o.id == card) {
                let (w, h) = (c.frame.w, c.frame.h);
                let above = t.y - h - 10.0;
                let y = if above >= 10.0 { above } else if t.bottom() + 10.0 + h <= size.1 - 10.0 { t.bottom() + 10.0 } else { (size.1 - h - 10.0).max(10.0) };
                let x = (t.x + t.w / 2.0 - w / 2.0).clamp(10.0, (size.0 - w - 10.0).max(10.0));
                c.frame = Rect::new(x, y, w, h);
            }
        }
        self.report.objects += out.len();
        out
    }

    pub fn popover_id(&mut self, key: &str) -> String {
        if let Some(id) = self.popovers.get(key) {
            return id.clone();
        }
        let id = self.id("o");
        self.popovers.insert(key.to_string(), id.clone());
        id
    }

    /// Invisible floats that make the body text flow around images, galleries and other widgets,
    /// the way iBooks wraps it (`-ibooks-box-wrap-exterior-path`). Only the first column is handled.
    ///
    /// A float cannot start part-way down a text frame, so each blocker is preceded by a one pixel
    /// wide "gap" float of the right height; the blocker then `clear`s it and lands at its own top.
    fn wrap_spacers(&mut self, doc: &Doc, tpl: &PageTemplate, body: &Slot) -> String {
        let margin = 12.0;
        let col_w = ((body.width - body.column_gap * f32::from(body.columns - 1)) / f32::from(body.columns)).max(1.0);
        // (float left?, top, width, height) relative to the column
        let mut items: Vec<(bool, f32, f32, f32)> = vec![];
        let mut slots: Vec<(&String, &Slot)> = tpl.slots.iter().filter(|(id, s)| s.wrap && tpl.body.as_deref() != Some(id.as_str()) && !id.starts_with("viewport-popup") && doc.ids.contains_key(id.as_str())).collect();
        slots.sort_by(|a, b| a.1.top.partial_cmp(&b.1.top).unwrap_or(std::cmp::Ordering::Equal));
        for (_, s) in slots {
            let (l, t, r, b) = (s.left - margin, s.top - margin, s.left + s.width + margin, s.top + s.height + margin);
            let (cl, cr) = (body.left, body.left + col_w);
            if r <= cl || l >= cr || b <= body.top || t >= body.top + body.height {
                continue;
            }
            let covers_left = l <= cl + 1.0;
            let covers_right = r >= cr - 1.0;
            let top = (t - body.top).max(0.0);
            let h = b - body.top - top;
            // a sliver of overlap with the column edge is not a wrap
            if (covers_left && !covers_right && r - cl < 24.0) || (covers_right && !covers_left && cr - l < 24.0) || h < 10.0 {
                continue;
            }
            if covers_left && covers_right {
                items.push((true, top, col_w, h));
            } else if covers_left {
                items.push((true, top, r - cl, h));
            } else if covers_right {
                items.push((false, top, cr - l, h));
            }
            // objects floating in the middle of the column are left alone
        }
        let mut out = String::new();
        let mut cursor = [0.0f32, 0.0f32]; // bottom of the last float on each side
        for (left, top, w, h) in items {
            let side = if left { 0 } else { 1 };
            let name = if left { "left" } else { "right" };
            if top > cursor[side] + 2.0 {
                out.push_str(&format!("<div data-cl=\"wrap\" style=\"float:{name};clear:{name};width:1px;height:{}px;\"></div>", colophon_core::geom::fmt_num(top - cursor[side])));
            }
            out.push_str(&format!("<div data-cl=\"wrap\" style=\"float:{name};clear:{name};width:{}px;height:{}px;\"></div>", colophon_core::geom::fmt_num(w), colophon_core::geom::fmt_num(h)));
            cursor[side] = top + h;
        }
        out
    }

    // -----------------------------------------------------------------------------------
    // one slot -> objects
    // -----------------------------------------------------------------------------------

    fn convert(&mut self, doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        match node.tag_name().name() {
            "svg" => self.svg(doc, node, frame, out),
            "table" => self.table(doc, node, frame, out),
            "video" => self.video(doc, node, frame, out),
            "object" => match attr(node, "type") {
                "application/x-ibooks+shape" => self.shape(doc, node, frame, out),
                "application/x-ibooks+widget" => self.widget(doc, node, frame, out),
                "application/x-ibooks+group" => self.group(doc, node, frame, out),
                other => {
                    let o = self.placeholder(other, attr(node, "id"), frame);
                    out.push(o);
                }
            },
            other => {
                let o = self.placeholder(&format!("<{other}>"), attr(node, "id"), frame);
                out.push(o);
            }
        }
    }

    /// A drawing: a picture, a rectangle, an ellipse, a line.
    fn svg(&mut self, doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        let alt = text_of(el(node, "title").unwrap_or(node)).trim().to_string();
        if let Some(img) = find(node, "image") {
            let href = img.attribute((XLINK, "href")).or_else(|| img.attribute("href")).unwrap_or("");
            let Some(src) = self.asset_href(href) else { return };
            let d = doc.sheet.classes_of(attr(img, "class"));
            let mut frame = frame;
            // A mask smaller than the picture crops it: show just that part of the picture's box.
            let vb = viewbox(node);
            if let (Some(clip), Some((vw, vh))) = (img.attribute("clip-path").and_then(|c| c.strip_prefix("url(#")).and_then(|c| c.strip_suffix(')')).and_then(|c| doc.clips.get(c)), vb) {
                if clip.w < vw * 0.98 || clip.h < vh * 0.98 {
                    let (sx, sy) = (frame.w / vw, frame.h / vh);
                    frame = Rect::new(frame.x + clip.x * sx, frame.y + clip.y * sy, clip.w * sx, clip.h * sy);
                    self.report.warn("an image mask was applied as a plain crop rectangle (the mask's shape is not kept)".to_string());
                }
            }
            let mut i = ImageBox::new(src.clone());
            i.fit = Fit::Fill;
            let name = src.rsplit('/').next().unwrap_or("image").to_string();
            let mut o = self.object(name, frame, Kind::Image(i));
            o.alt = alt;
            o.appearance = doc.appearance(&d, 0.0);
            // `fill` on an <image> class is meaningless for the picture itself, and thin default strokes
            // (the grey 1 pt line every iBooks style carries) are not drawn around pictures.
            o.appearance.fill = None;
            if o.appearance.border.as_ref().is_some_and(|b| b.width < 2.0) {
                o.appearance.border = None;
            }
            o.opacity = d.get("opacity").and_then(|v| v.parse::<f32>().ok()).filter(|v| (0.0..1.0).contains(v)).unwrap_or(1.0);
            out.push(o);
            self.report.converted("image");
            return;
        }
        // Plain drawing: rect / ellipse / path / line.
        if let Some(o) = self.drawing(doc, node, frame, "Shape") {
            out.push(o);
        }
    }

    /// A rectangle, ellipse or line from an `<svg>`; `None` when it draws nothing visible.
    pub fn drawing(&mut self, doc: &Doc, svg: Node, frame: Rect, name: &str) -> Option<Object> {
        let shape = svg.children().find(|c| c.is_element() && matches!(c.tag_name().name(), "rect" | "ellipse" | "circle" | "path" | "line" | "polygon"))?;
        let d = doc.sheet.classes_of(attr(shape, "class"));
        let mut app = doc.appearance(&d, shape.attribute("rx").and_then(|r| r.parse().ok()).unwrap_or(0.0));
        let mut frame = frame;
        let mut geometry = ShapeGeometry::Rect;
        match shape.tag_name().name() {
            "ellipse" | "circle" => geometry = ShapeGeometry::Ellipse,
            "path" | "line" | "polygon" => {
                let pts = path_points(attr(shape, "d"));
                let b = bbox(&pts).unwrap_or(Rect::new(0.0, 0.0, frame.w, frame.h));
                let (vw, vh) = viewbox(svg).unwrap_or((frame.w.max(1.0), frame.h.max(1.0)));
                let line = b.w < 0.5 || b.h < 0.5;
                if line {
                    // A straight line becomes a thin filled rectangle in the stroke colour.
                    let w = app.border.as_ref().map_or(1.0, |b| b.width).max(1.0);
                    let color = app.border.as_ref().map(|b| b.color).or(app.fill)?;
                    app = Appearance { fill: Some(color), ..Default::default() };
                    let (sx, sy) = (frame.w / vw.max(0.001), frame.h / vh.max(0.001));
                    frame = if b.w >= b.h { Rect::new(frame.x + b.x * sx, frame.y + b.y * sy - w / 2.0, (b.w * sx).max(1.0), w) } else { Rect::new(frame.x + b.x * sx - w / 2.0, frame.y + b.y * sy, w, (b.h * sy).max(1.0)) };
                } else if !attr(shape, "d").to_ascii_uppercase().contains('Z') {
                    // An open curve: nothing to fill; keep nothing rather than a wrong box.
                    self.report.unsupported("freeform line".to_string());
                    return None;
                } else if !is_rect_path(attr(shape, "d")) {
                    self.report.unsupported("freeform shape (drawn as its bounding box)".to_string());
                }
            }
            _ => {}
        }
        if app.fill.is_none() && app.border.is_none() {
            return None;
        }
        let mut o = self.object(name.to_string(), frame, Kind::Shape(ShapeBox { geometry, pattern: None }));
        o.appearance = app;
        o.opacity = d.get("opacity").and_then(|v| v.parse::<f32>().ok()).filter(|v| (0.0..1.0).contains(v)).unwrap_or(1.0);
        o.decorative = true;
        Some(o)
    }

    /// An `application/x-ibooks+shape`: a text box (with fill/outline) or a plain shape.
    fn shape(&mut self, doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        let svg = el(node, "svg");
        let div = el(node, "div");
        let html = div.map(|div| self.paragraphs(doc, div)).unwrap_or_default();
        let has_text = !text::is_blank(&html);
        let mut base = svg.and_then(|s| self.drawing(doc, s, frame, "Shape"));
        if !has_text {
            if let Some(o) = base {
                out.push(o);
            }
            return;
        }
        let dd = div.map(|d| doc.sheet.classes_of(attr(d, "class"))).unwrap_or_default();
        let mut t = TextBox::new(html);
        let pads = [dd.len("padding-top"), dd.len("padding-right"), dd.len("padding-bottom"), dd.len("padding-left")];
        let (sum, n) = pads.iter().flatten().fold((0.0, 0.0), |(s, n), p| (s + p, n + 1.0));
        t.padding = if n > 0.0 { sum / n } else { 0.0 };
        t.valign = match dd.get("vertical-align") {
            Some("middle") => VAlign::Middle,
            Some("bottom") => VAlign::Bottom,
            _ => VAlign::Top,
        };
        t.columns = dd.get("-ibooks-column-count").and_then(|c| c.parse::<u8>().ok()).unwrap_or(1).max(1);
        // A page number: a lone number in a text shape near the foot of the page.
        let plain = text::plain_text(&t.html).trim().to_string();
        let name = if !plain.is_empty() && plain.chars().all(|c| c.is_ascii_digit()) && frame.y > 600.0 && plain.len() <= 3 {
            // replace the digits in the text, never in an attribute
            t.html = t.html.replacen(&format!(">{plain}<"), ">{PAGE}<", 1).replace("{PAGE}", "<span data-field=\"page\">#</span>");
            t.selectable = false;
            "Page number".to_string()
        } else {
            plain.chars().take(30).collect::<String>()
        };
        let mut o = self.object(if name.is_empty() { "Text".to_string() } else { name }, frame, Kind::Text(t));
        if let Some(b) = base.take() {
            o.appearance = b.appearance;
            o.opacity = b.opacity;
            if let Kind::Shape(ShapeBox { geometry: ShapeGeometry::Ellipse, .. }) = b.kind {
                self.report.warn("a text shape with an elliptical outline was imported as a rectangle".to_string());
            }
        }
        out.push(o);
        self.report.converted("text");
    }

    /// The paragraphs of a shape's text `div` as styled HTML.
    pub fn paragraphs(&mut self, doc: &Doc, div: Node) -> String {
        let mut w = HtmlWriter::new(&doc.sheet, &self.links);
        for p in div.children().filter(|c| c.is_element() && matches!(c.tag_name().name(), "p" | "ul" | "ol")) {
            w.write(p);
        }
        let notes = w.note_refs.len();
        let html = text::zero_leading_margin(&text::tidy(&w.finish()));
        if notes > 0 {
            self.report.warn("a pop-over link inside a text shape does not open its pop-over".to_string());
        }
        html
    }

    fn table(&mut self, doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        let mut html = String::from("<table style=\"width:100%;height:100%;border-collapse:collapse;table-layout:fixed\">");
        if let Some(cg) = el(node, "colgroup") {
            html.push_str("<colgroup>");
            for c in els(cg, "col") {
                let w = attr(c, "style").split(';').find_map(|p| p.split_once(':').filter(|(k, _)| k.trim() == "width").map(|(_, v)| v.trim().to_string()));
                match w {
                    Some(w) => html.push_str(&format!("<col style=\"width:{w}\"/>")),
                    None => html.push_str("<col/>"),
                }
            }
            html.push_str("</colgroup>");
        }
        html.push_str("<tbody>");
        for tr in node.descendants().filter(|n| n.is_element() && n.tag_name().name() == "tr") {
            let height = attr(tr, "style").split(';').find_map(|p| p.split_once(':').filter(|(k, _)| k.trim() == "height").map(|(_, v)| v.trim().to_string()));
            match height {
                Some(h) => html.push_str(&format!("<tr style=\"height:{h}\">")),
                None => html.push_str("<tr>"),
            }
            for td in tr.children().filter(|c| c.is_element() && matches!(c.tag_name().name(), "td" | "th")) {
                let d = doc.sheet.classes_of(attr(td, "class"));
                let mut style = String::new();
                if let Some(c) = d.get("background-color").or_else(|| d.get("background")).and_then(css_color) {
                    style.push_str(&format!("background-color:{};", c.css()));
                }
                for side in ["top", "right", "bottom", "left"] {
                    let w = d.len(&format!("border-{side}-width")).unwrap_or(0.0);
                    let st = d.get(&format!("border-{side}-style")).unwrap_or("none");
                    let col = d.get(&format!("border-{side}-color")).and_then(css_color);
                    if w > 0.0 && st != "none" {
                        style.push_str(&format!("border-{side}:{}px {} {};", colophon_core::geom::fmt_num(w), if st == "dashed" || st == "dotted" { st } else { "solid" }, col.map_or("#000".to_string(), |c| c.css())));
                    }
                    if let Some(p) = d.len(&format!("padding-{side}")).filter(|p| *p > 0.0) {
                        style.push_str(&format!("padding-{side}:{}px;", colophon_core::geom::fmt_num(p)));
                    }
                }
                if let Some(v) = d.get("vertical-align").filter(|v| matches!(*v, "middle" | "bottom" | "top")) {
                    style.push_str(&format!("vertical-align:{v};"));
                }
                let mut open = format!("<{}", td.tag_name().name());
                for a in ["colspan", "rowspan"] {
                    if let Some(v) = td.attribute(a) {
                        open.push_str(&format!(" {a}=\"{}\"", colophon_core::xhtml::escape_attr(v)));
                    }
                }
                if !style.is_empty() {
                    open.push_str(&format!(" style=\"{}\"", colophon_core::xhtml::escape_attr(&style)));
                }
                html.push_str(&open);
                html.push('>');
                let mut w = HtmlWriter::new(&doc.sheet, &self.links);
                w.write_children(td);
                html.push_str(&text::tidy(&w.finish()));
                html.push_str(&format!("</{}>", td.tag_name().name()));
            }
            html.push_str("</tr>");
        }
        html.push_str("</tbody></table>");
        let mut t = TextBox::new(html);
        t.selectable = true;
        let o = self.object("Table", frame, Kind::Text(t));
        out.push(o);
        self.report.converted("table");
    }

    fn video(&mut self, _doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        let Some(src) = self.asset_href(attr(node, "src")) else { return };
        let o = self.object(attr(node, "id").to_string(), frame, Kind::Media(Media { media: MediaKind::Video, src, poster: None, controls: node.attribute("controls").is_some(), autoplay: false, looping: node.attribute("loop").is_some(), muted: false }));
        out.push(o);
        self.report.converted("video");
    }

    /// A group of shapes (`group-0-gen`): its children are positioned relative to the group.
    fn group(&mut self, doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        for child in node.children().filter(|c| c.is_element()) {
            let id = attr(child, "id");
            let (dx, dy) = doc.sheet.id(id).map(|d| (d.len("left").unwrap_or(0.0), d.len("top").unwrap_or(0.0))).unwrap_or((0.0, 0.0));
            let size = viewbox(child).or_else(|| find(child, "svg").and_then(viewbox));
            let child_frame = match (doc.sheet.id(id), size) {
                (Some(d), _) if d.len("width").is_some() => Rect::new(frame.x + dx, frame.y + dy, d.len("width").unwrap_or(0.0), d.len("height").unwrap_or(0.0)),
                (_, Some((w, h))) => Rect::new(frame.x + dx, frame.y + dy, w, h),
                _ => Rect::new(frame.x + dx, frame.y + dy, frame.w, frame.h),
            };
            match (child.tag_name().name(), attr(child, "type")) {
                ("svg", _) => self.svg(doc, child, child_frame, out),
                ("object", "application/x-ibooks+shape") => self.shape(doc, child, child_frame, out),
                ("object", "application/x-ibooks+widget") => self.widget(doc, child, child_frame, out),
                ("object", "application/x-ibooks+group") => self.group(doc, child, child_frame, out),
                _ => {}
            }
        }
    }
}

pub(crate) fn viewbox(svg: Node) -> Option<(f32, f32)> {
    let n: Vec<f32> = attr(svg, "viewBox").split([' ', ',']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    (n.len() == 4 && n[2] > 0.0 && n[3] > 0.0).then(|| (n[2], n[3]))
}

fn is_rect_path(d: &str) -> bool {
    let pts = path_points(d);
    if pts.len() < 4 || pts.len() > 5 || d.contains(['C', 'c', 'Q', 'q']) {
        return false;
    }
    let (mut xs, mut ys): (Vec<f32>, Vec<f32>) = pts.iter().cloned().unzip();
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    xs.len() == 2 && ys.len() == 2
}

// ---------------------------------------------------------------------------------------
// the package: OPF, NCX, glossary
// ---------------------------------------------------------------------------------------

struct Opf {
    title: String,
    authors: Vec<String>,
    language: String,
    rights: String,
    publisher: String,
    description: String,
    cover: Option<String>,
    spine: Vec<String>,
    page_count: Option<usize>,
}

fn parse_opf(text: &str, base: &str) -> Result<Opf> {
    let doc = Document::parse(text).map_err(|source| Error::Xml { file: "package document".into(), source })?;
    let root = doc.root_element();
    let dc = |name: &str| -> Vec<String> {
        doc.descendants().filter(|n| n.is_element() && n.tag_name().namespace() == Some(DC) && n.tag_name().name() == name).map(|n| text_of(n).trim().to_string()).filter(|s| !s.is_empty()).collect()
    };
    let mut manifest: HashMap<&str, &str> = HashMap::new();
    if let Some(m) = el(root, "manifest") {
        for item in els(m, "item") {
            manifest.insert(attr(item, "id"), attr(item, "href"));
        }
    }
    let meta = |name: &str| -> Option<&str> { doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "meta" && n.attribute("name") == Some(name)).and_then(|n| n.attribute("content")) };
    let cover = meta("cover").and_then(|id| manifest.get(id)).map(|h| resolve(base, h));
    let spine = el(root, "spine").map(|s| els(s, "itemref").filter_map(|i| manifest.get(attr(i, "idref")).map(|h| resolve(base, h))).collect()).unwrap_or_default();
    Ok(Opf {
        title: dc("title").into_iter().next().unwrap_or_else(|| "Imported book".into()),
        authors: dc("creator"),
        language: dc("language").into_iter().next().unwrap_or_else(|| "en".into()),
        rights: dc("rights").into_iter().next().unwrap_or_default(),
        publisher: dc("publisher").into_iter().next().unwrap_or_default(),
        description: dc("description").into_iter().next().unwrap_or_default(),
        cover,
        spine,
        page_count: meta("ibooks:pageCount").and_then(|c| c.parse().ok()),
    })
}

/// `file name -> label` of the first navigation point that targets each file.
fn parse_ncx(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(doc) = Document::parse_with_options(text, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }) else { return out };
    for np in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "navPoint") {
        let label = el(np, "navLabel").map(|l| text_of(l).trim().to_string()).unwrap_or_default();
        let Some(src) = el(np, "content").and_then(|c| c.attribute("src")) else { continue };
        let file = src.split('#').next().unwrap_or(src).rsplit('/').next().unwrap_or(src).to_string();
        out.entry(file).or_insert(label);
    }
    out
}

struct GlossaryEntry {
    term: String,
    file: String,
    /// definition paragraphs (inline-styled, but without paragraph classes)
    definition: String,
}

fn parse_glossary(imp: &mut Importer, doc_path: &str) -> Vec<GlossaryEntry> {
    let Some(text) = imp.pack.text(doc_path) else { return vec![] };
    let Ok(xml) = Document::parse_with_options(&text, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }) else { return vec![] };
    let stem = Path::new(doc_path).file_stem().and_then(|s| s.to_str()).unwrap_or("glossary").to_string();
    let sheet = css::parse(&imp.pack.text(&format!("{}/assets/css/{stem}.css", imp.base)).unwrap_or_default());
    let mut out = vec![];
    let mut cur: Option<(String, String)> = None;
    let Some(dl) = xml.descendants().find(|n| n.is_element() && n.tag_name().name() == "dl") else { return out };
    for n in dl.children().filter(|c| c.is_element()) {
        match n.tag_name().name() {
            "dt" => {
                let a = find(n, "a");
                cur = Some((text_of(n).trim().to_string(), a.map(|a| attr(a, "href").to_string()).unwrap_or_default()));
            }
            "dd" => {
                if let Some((term, href)) = cur.take() {
                    let links = LinkMap::default();
                    let mut w = HtmlWriter::new(&sheet, &links);
                    w.para_styles = false;
                    for p in n.children().filter(|c| c.is_element() && c.tag_name().name() == "p") {
                        w.write(p);
                    }
                    let definition = text::tidy(&w.finish());
                    out.push(GlossaryEntry { term, file: href.rsplit('/').next().unwrap_or("").to_string(), definition });
                }
            }
            _ => {}
        }
    }
    // iBooks sorts the glossary itself; the file lists terms in authoring order.
    out.sort_by_key(|e| e.term.to_lowercase());
    out
}

/// Builds the glossary pages (entries packed into scrolling two-column text boxes).
fn glossary_pages(imp: &mut Importer, entries: &[GlossaryEntry], ids: &[Vec<usize>], page_ids: &[String]) -> Vec<Page> {
    let mut pages = vec![];
    for (pi, group) in ids.iter().enumerate() {
        let mut html = String::new();
        for &i in group {
            let e = &entries[i];
            html.push_str(&format!(
                "<p style=\"margin:0 0 10px 0;font-size:14px;line-height:1.35;color:#333\"><b style=\"color:#b3261e\">{}</b> &#8212; {}</p>",
                colophon_core::xhtml::escape_text(&e.term),
                e.definition.replace("<p>", "<span>").replace("</p>", "</span> ")
            ));
        }
        let mut t = TextBox::new(html);
        t.columns = 2;
        t.column_gap = 40.0;
        t.scrollable = true;
        let body = imp.object("Glossary entries", Rect::new(50.0, if pi == 0 { 110.0 } else { 60.0 }, 924.0, if pi == 0 { 590.0 } else { 640.0 }), Kind::Text(t));
        let mut objects = vec![];
        if pi == 0 {
            let mut head = TextBox::new("<p style=\"margin:0;font-size:44px;font-weight:bold;color:#444\">Glossary</p>");
            head.selectable = false;
            objects.push(imp.object("Title", Rect::new(50.0, 40.0, 600.0, 60.0), Kind::Text(head)));
        }
        objects.push(body);
        imp.report.objects += objects.len();
        pages.push(Page { id: page_ids[pi].clone(), title: if ids.len() > 1 { format!("Glossary ({}/{})", pi + 1, ids.len()) } else { "Glossary".into() }, chapter: (pi == 0).then(|| "Glossary".to_string()), master: None, no_master: false, background: None, objects });
    }
    pages
}

fn import_iba_bundle(src: &Path, dest: &Path, pack: &mut Pack) -> Result<ImportReport> {
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("iBooks Author Book");
    let mut project = Project::create(dest, stem)?;
    let mut book = Book::new(stem);
    book.pages.clear();
    let mut report = ImportReport::default();
    report.title = stem.to_string();
    report.page_size = (1024.0, 768.0);
    book.page_size = Size { w: 1024.0, h: 768.0 };

    let assets_dir = project.assets_dir();
    let mut image_assets = Vec::new();
    let mut filename_to_rel: HashMap<String, String> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();

    let names: Vec<String> = pack.names().cloned().collect();
    for name in &names {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".pdf") {
            let filename = name.rsplit('/').next().unwrap_or(name);
            let sanitized = sanitize_file_name(filename);
            let dir = kind_of(&sanitized).dir();
            let mut rel = format!("{dir}/{sanitized}");
            let mut n = 1;
            while taken.contains(&rel) {
                n += 1;
                let (stem_part, ext_part) = sanitized.rsplit_once('.').unwrap_or((&sanitized, ""));
                rel = format!("{dir}/{stem_part}-{n}.{ext_part}");
            }
            taken.insert(rel.clone());
            filename_to_rel.insert(filename.to_string(), rel.clone());
            filename_to_rel.insert(sanitized.clone(), rel.clone());
            let target = assets_dir.join(&rel);
            if let Some(p) = target.parent() {
                let _ = fs::create_dir_all(p);
            }
            if let Some(bytes) = pack.bytes(name) {
                if fs::write(&target, &bytes).is_ok() {
                    report.assets += 1;
                    report.asset_bytes += bytes.len() as u64;
                    if lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
                        image_assets.push(rel);
                    }
                }
            }
        }
    }

    struct RawParsedObject {
        id: Option<String>,
        name: Option<String>,
        frame: Option<Rect>,
        kind: RawParsedKind,
    }
    enum RawParsedKind {
        Text(Vec<String>),
        Image(String),
        Shape,
        Object,
    }
    struct RawParsedPage {
        id: Option<String>,
        title: String,
        objects: Vec<RawParsedObject>,
    }

    let mut explicit_pages: Vec<RawParsedPage> = Vec::new();
    let mut all_paragraphs = Vec::new();
    if let Some(xml_text) = pack.text("index.xml") {
        if let Ok(doc) = Document::parse(&xml_text) {
            if let Some(tn) = doc.descendants().find(|n| n.is_element() && (n.tag_name().name() == "title" || n.tag_name().name() == "sl:title")) {
                let t = text_of(tn).trim().to_string();
                if !t.is_empty() {
                    book.meta.title = t.clone();
                    report.title = t;
                }
            }

            for node in doc.descendants().filter(|n| n.is_element() && (n.tag_name().name() == "page" || n.tag_name().name() == "sl:page")) {
                let pid = node.attribute("id").map(String::from);
                let ptitle = node.attribute("title").unwrap_or("").to_string();
                let mut parsed_objs: Vec<RawParsedObject> = Vec::new();
                let mut raw_ps: Vec<String> = Vec::new();

                for child in node.children().filter(|n| n.is_element()) {
                    let tag = child.tag_name().name();
                    let tag_clean = tag.strip_prefix("sl:").unwrap_or(tag);
                    match tag_clean {
                        "text" => {
                            let id = child.attribute("id").map(String::from);
                            let name = child.attribute("name").map(String::from);
                            let frame = parse_node_frame(&child);
                            let ps: Vec<String> = child
                                .descendants()
                                .filter(|n| n.is_element() && (n.tag_name().name() == "p" || n.tag_name().name() == "sl:p"))
                                .map(|n| text_of(n).trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            parsed_objs.push(RawParsedObject { id, name, frame, kind: RawParsedKind::Text(ps) });
                        }
                        "image" => {
                            let id = child.attribute("id").map(String::from);
                            let name = child.attribute("name").map(String::from);
                            let frame = parse_node_frame(&child);
                            let src = child.attribute("src").unwrap_or("").to_string();
                            if !src.is_empty() {
                                parsed_objs.push(RawParsedObject { id, name, frame, kind: RawParsedKind::Image(src) });
                            }
                        }
                        "shape" => {
                            let id = child.attribute("id").map(String::from);
                            let name = child.attribute("name").map(String::from);
                            let frame = parse_node_frame(&child);
                            parsed_objs.push(RawParsedObject { id, name, frame, kind: RawParsedKind::Shape });
                        }
                        "object" => {
                            let id = child.attribute("id").map(String::from);
                            let name = child.attribute("name").map(String::from);
                            let frame = parse_node_frame(&child);
                            parsed_objs.push(RawParsedObject { id, name, frame, kind: RawParsedKind::Object });
                        }
                        "p" => {
                            let t = text_of(child).trim().to_string();
                            if !t.is_empty() {
                                raw_ps.push(t);
                            }
                        }
                        _ => {}
                    }
                }
                if !raw_ps.is_empty() {
                    parsed_objs.push(RawParsedObject { id: None, name: None, frame: None, kind: RawParsedKind::Text(raw_ps) });
                }

                explicit_pages.push(RawParsedPage { id: pid, title: ptitle, objects: parsed_objs });
            }

            if explicit_pages.is_empty() {
                for node in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "p") {
                    let t = text_of(node).trim().to_string();
                    if !t.is_empty() {
                        all_paragraphs.push(t);
                    }
                }
            }
        }
    }

    if !explicit_pages.is_empty() {
        for (pi, page_data) in explicit_pages.into_iter().enumerate() {
            let pid = page_data.id.unwrap_or_else(|| format!("p{}", pi + 1));
            let mut objects = Vec::new();
            let mut obj_id = 1;

            let had_explicit_structured_objs = !page_data.objects.is_empty();

            for po in page_data.objects {
                let oid = po.id.unwrap_or_else(|| {
                    let id = format!("o{}", pi * 10 + obj_id);
                    obj_id += 1;
                    id
                });
                match po.kind {
                    RawParsedKind::Text(ps) => {
                        if !ps.is_empty() {
                            let mut html = String::new();
                            for p in &ps {
                                html.push_str(&format!("<p style=\"margin:0 0 12px 0;font-size:15px;line-height:1.4;\">{}</p>", colophon_core::xhtml::escape_text(p)));
                            }
                            let mut tb = TextBox::new(html);
                            tb.selectable = true;
                            let frame = po.frame.unwrap_or_else(|| Rect::new(50.0, 50.0, 440.0, 668.0));
                            let name = po.name.unwrap_or_else(|| "Text".to_string());
                            objects.push(Object::new(oid, name, frame, Kind::Text(tb)));
                        }
                    }
                    RawParsedKind::Image(src) => {
                        let filename = Path::new(&src).file_name().and_then(|n| n.to_str()).unwrap_or(&src);
                        let rel = filename_to_rel.get(filename).cloned().or_else(|| {
                            if assets_dir.join(&src).is_file() {
                                Some(src.clone())
                            } else if assets_dir.join(format!("images/{filename}")).is_file() {
                                Some(format!("images/{filename}"))
                            } else {
                                image_assets.get(pi).cloned()
                            }
                        });
                        if let Some(rel_path) = rel {
                            let frame = po.frame.unwrap_or_else(|| {
                                let x = if objects.is_empty() { 50.0 } else { 520.0 };
                                let w = if objects.is_empty() { 924.0 } else { 450.0 };
                                Rect::new(x, 50.0, w, 668.0)
                            });
                            let name = po.name.unwrap_or_else(|| "Image".to_string());
                            objects.push(Object::new(oid, name, frame, Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(rel_path) })));
                        }
                    }
                    RawParsedKind::Shape => {
                        let frame = po.frame.unwrap_or_else(|| Rect::new(50.0, 50.0, 200.0, 100.0));
                        let name = po.name.unwrap_or_else(|| "Shape".to_string());
                        objects.push(Object::new(oid, name, frame, Kind::Shape(ShapeBox::default())));
                    }
                    RawParsedKind::Object => {
                        let frame = po.frame.unwrap_or_else(|| Rect::new(50.0, 50.0, 200.0, 100.0));
                        let name = po.name.unwrap_or_else(|| "Object".to_string());
                        objects.push(Object::new(oid, name, frame, Kind::Shape(ShapeBox::default())));
                    }
                }
            }

            // Fallback for older/legacy IBA files with no image tags on explicit pages
            if !had_explicit_structured_objs && objects.iter().all(|o| !matches!(o.kind, Kind::Image(_))) {
                if let Some(img_rel) = image_assets.get(pi) {
                    let x = if objects.is_empty() { 50.0 } else { 520.0 };
                    let w = if objects.is_empty() { 924.0 } else { 450.0 };
                    let o = Object::new(format!("o{}", pi * 10 + obj_id), "Image", Rect::new(x, 50.0, w, 668.0), Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(img_rel.clone()) }));
                    objects.push(o);
                }
            }

            report.objects += objects.len();
            book.pages.push(Page {
                id: pid,
                title: if page_data.title.is_empty() { format!("Page {}", pi + 1) } else { page_data.title },
                chapter: (pi == 0).then(|| stem.to_string()),
                master: None,
                no_master: false,
                background: None,
                objects,
            });
            report.pages += 1;
        }
    } else {
        let chunks: Vec<&[String]> = if all_paragraphs.is_empty() {
            vec![]
        } else {
            all_paragraphs.chunks(6).collect()
        };

        let total_pages = chunks.len().max(image_assets.len().min(30)).max(1);
        for pi in 0..total_pages {
            let pid = format!("p{}", pi + 1);
            let mut objects = Vec::new();
            let mut obj_id = 1;

            if let Some(chunk) = chunks.get(pi) {
                let mut html = String::new();
                for p in *chunk {
                    html.push_str(&format!("<p style=\"margin:0 0 12px 0;font-size:15px;line-height:1.4;\">{}</p>", colophon_core::xhtml::escape_text(p)));
                }
                let mut tb = TextBox::new(html);
                tb.selectable = true;
                let o = Object::new(format!("o{}", pi * 10 + obj_id), "Text", Rect::new(50.0, 50.0, 440.0, 668.0), Kind::Text(tb));
                objects.push(o);
                obj_id += 1;
            }

            if let Some(img_rel) = image_assets.get(pi) {
                let x = if objects.is_empty() { 50.0 } else { 520.0 };
                let w = if objects.is_empty() { 924.0 } else { 450.0 };
                let o = Object::new(format!("o{}", pi * 10 + obj_id), "Image", Rect::new(x, 50.0, w, 668.0), Kind::Image(ImageBox { fit: Fit::Contain, ..ImageBox::new(img_rel.clone()) }));
                objects.push(o);
            }

            report.objects += objects.len();
            book.pages.push(Page {
                id: pid,
                title: format!("Page {}", pi + 1),
                chapter: (pi == 0).then(|| stem.to_string()),
                master: None,
                no_master: false,
                background: None,
                objects,
            });
            report.pages += 1;
        }
    }

    report.warn("imported from .iba authoring bundle; for complete interactive widgets and exact CSS layout, open or export the companion .ibooks file");
    project.book = book;
    project.save()?;
    Ok(report)
}

fn parse_node_frame(node: &roxmltree::Node) -> Option<Rect> {
    let x = node.attribute("x")?.parse::<f32>().ok()?;
    let y = node.attribute("y")?.parse::<f32>().ok()?;
    let w = node.attribute("w")?.parse::<f32>().ok()?;
    let h = node.attribute("h")?.parse::<f32>().ok()?;
    Some(Rect::new(x, y, w, h))
}

// ---------------------------------------------------------------------------------------
// entry point
// ---------------------------------------------------------------------------------------

/// Imports an `.iba` file directly without searching for companion `.ibooks` files.
pub fn import_iba(src: &Path, dest: &Path) -> Result<ImportReport> {
    let mut pack = Pack::open(src)?;
    import_iba_bundle(src, dest, &mut pack)
}

/// Imports `src` (an `.ibooks` file) into a new project folder `dest`.
pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut pack = Pack::open(src)?;
    if ext == "iba" || (!pack.has("META-INF/container.xml") && pack.has("index.xml")) {
        let is_saving_tmp = src.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.') && n.contains(".saving."));
        if !is_saving_tmp {
            if let Some(parent) = src.parent() {
                let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let direct_companion = parent.join(format!("{stem}.ibooks"));
                if direct_companion.is_file() {
                    let mut rep = import(&direct_companion, dest)?;
                    rep.warn(format!("Imported from companion exported book {} with full styling and interactive widgets", direct_companion.file_name().unwrap_or_default().to_string_lossy()));
                    return Ok(rep);
                }
            }
        }
        return import_iba_bundle(src, dest, &mut pack);
    }
    let container = pack.text("META-INF/container.xml").ok_or_else(|| Error::Msg("META-INF/container.xml is missing; this does not look like an .ibooks file".into()))?;
    let opf_path = {
        let doc = Document::parse(&container).map_err(|source| Error::Xml { file: "container.xml".into(), source })?;
        doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "rootfile").and_then(|n| n.attribute("full-path").map(String::from)).ok_or_else(|| Error::Msg("container.xml names no package document".into()))?
    };
    let base = opf_path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
    let opf = parse_opf(&pack.text(&opf_path).ok_or_else(|| Error::Msg(format!("{opf_path} is missing")))?, &base)?;
    let ncx_path = format!("{base}/ibooks.ncx");
    let labels = pack.text(&ncx_path).map(|t| parse_ncx(&t)).unwrap_or_default();

    let mut project = Project::create(dest, &opf.title)?;
    let mut book = Book::new(&opf.title);
    book.pages.clear();
    book.meta.title = opf.title.clone();
    book.meta.authors = opf.authors.clone();
    book.meta.language = opf.language.clone();
    book.meta.rights = opf.rights.clone();
    book.meta.publisher = opf.publisher.clone();
    book.meta.description = opf.description.clone();

    let mut imp = Importer {
        pack,
        report: ImportReport { title: opf.title.clone(), ..Default::default() },
        assets_dir: project.assets_dir(),
        used: HashMap::new(),
        taken: HashSet::new(),
        next: 0,
        links: LinkMap::default(),
        popovers: HashMap::new(),
        popover_made: vec![],
        popover_triggered: HashSet::new(),
        base: base.clone(),
    };

    // Page size comes from the landscape page template.
    // Chapters are the spine items that have a landscape layout sheet (`contentN.xhtml` in iBooks Author's output);
    // the glossary term files have one too but are imported separately.
    let content_files: Vec<String> = opf
        .spine
        .iter()
        .filter_map(|p| p.rsplit('/').next())
        .filter(|f| f.ends_with(".xhtml") && !f.starts_with("glossary") && imp.pack.has(&format!("{base}/assets/css/{}-paginated.css", f.trim_end_matches(".xhtml"))))
        .map(String::from)
        .collect();
    if content_files.is_empty() {
        return Err(Error::Msg("the book has no content pages".into()));
    }
    let mut size = (1024.0, 748.0);
    let mut counts: Vec<usize> = vec![];
    for f in &content_files {
        let stem = f.trim_end_matches(".xhtml");
        let sheet = css::parse(&imp.pack.text(&format!("{base}/assets/css/{stem}-paginated.css")).unwrap_or_default());
        if let Some(t) = sheet.pages.first() {
            size = (t.width, t.height);
        }
        counts.push(sheet.pages.len().max(1));
    }
    book.page_size = colophon_core::Size { w: size.0, h: size.1 };
    imp.report.page_size = size;

    // Page ids are assigned first so links between pages can be written while converting.
    let mut file_pages: Vec<Vec<String>> = vec![];
    for (f, n) in content_files.iter().zip(&counts) {
        let ids: Vec<String> = (0..*n).map(|_| imp.id("p")).collect();
        imp.links.files.insert(f.clone(), ids.clone());
        file_pages.push(ids);
    }

    // Embedded fonts: PostScript names in the styles resolve to them.
    let font_files: Vec<String> = {
        let mut v: Vec<String> = imp.pack.names().filter(|n| n.starts_with(&format!("{base}/assets/fonts/"))).cloned().collect();
        v.sort();
        v
    };
    for f in &font_files {
        let stem = f.rsplit('/').next().unwrap_or("font").rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_default();
        imp.links.fonts.insert(text::font_key(&stem), stem);
    }

    // The glossary (terms and definitions) becomes pages at the end of the book.
    let gloss_path = format!("{base}/glossary.xhtml");
    let entries = if imp.pack.has(&gloss_path) { parse_glossary(&mut imp, &gloss_path) } else { vec![] };
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut size_acc = 0usize;
    for (i, e) in entries.iter().enumerate() {
        let len = text::plain_text(&e.definition).len() + e.term.len() + 40;
        if groups.is_empty() || size_acc + len > 3600 {
            groups.push(vec![]);
            size_acc = 0;
        }
        groups.last_mut().expect("a group exists").push(i);
        size_acc += len;
    }
    let gloss_ids: Vec<String> = groups.iter().map(|_| imp.id("p")).collect();
    for (g, group) in groups.iter().enumerate() {
        for &i in group {
            if !entries[i].file.is_empty() {
                imp.links.glossary.insert(entries[i].file.clone(), gloss_ids[g].clone());
            }
        }
    }

    for (idx, f) in content_files.iter().enumerate() {
        let label = labels.get(f).map(|l| l.trim().to_string()).unwrap_or_default();
        let pages = imp.content_pages(f, &file_pages[idx], &label, size)?;
        imp.report.pages += pages.len();
        book.pages.extend(pages);
    }
    if !entries.is_empty() {
        let pages = glossary_pages(&mut imp, &entries, &groups, &gloss_ids);
        imp.report.pages += pages.len();
        imp.report.converted_n("glossary terms -> pages", entries.len());
        book.pages.extend(pages);
    }
    if let Some(expected) = opf.page_count {
        let content: usize = counts.iter().sum();
        if expected != content {
            imp.report.warn(format!("the package declares {expected} pages; the landscape layout has {content} (before the glossary pages)"));
        }
    }

    // Fonts the book embeds.
    for f in font_files {
        let stem = f.rsplit('/').next().unwrap_or("font").rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_default();
        if let Some(src) = imp.asset(&f) {
            let bold = stem.to_ascii_lowercase().contains("bold");
            book.fonts.push(FontFace { family: stem, weight: if bold { 700 } else { 400 }, italic: false, src });
        }
    }
    if let Some(c) = &opf.cover {
        book.cover = imp.asset(c);
    }

    book.sync_next_id();
    book.next_id = book.next_id.max(imp.next);
    let report = imp.report;
    project.book = book;
    project.save()?;
    Ok(report)
}

#[cfg(test)]
mod keynote_tests;
#[cfg(test)]
mod tests;
