//! Turning one PDF page into Colophon objects.
//!
//! Runs on a worker thread: everything it needs from the document is read through the worker's own
//! `Pdf`, and everything it returns is plain owned data.

use super::PdfMode;
use super::catalog::{Catalog, LinkTarget, PdfLink};
use super::collect::{Collector, ComplexRec, FontTable, ShapeGeom, ShapeRec};
use super::layout::{self, FontInfo, Line, TextOut};
use super::raster::{Assets, ImageCtx, ImageRec, encode, render_page};
use colophon_core::geom::{Color, Rect};
use colophon_core::{Action, Binding, Border, BorderStyle, Fit, Group, ImageBox, Kind, Object, ShapeBox, ShapeGeometry, TextBox, Trigger};
use hayro::RenderCache;
use hayro::hayro_interpret::{Context, InterpreterCache, InterpreterSettings, TransformExt, interpret_page};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, Point, Rect as KRect};
use std::collections::HashMap;
use std::sync::Mutex;

/// Decisions made once for the whole document.
pub(crate) struct Plan {
    pub mode: PdfMode,
    /// Book page size in px.
    pub book: (f32, f32),
    /// The page size (in points) the book size was derived from.
    pub canon: (f32, f32),
    /// Book px per point for pages of the canonical size.
    pub px_per_pt: f32,
    /// Pixels rendered per book pixel in image mode.
    pub scale: f32,
    pub jpeg_quality: u8,
    pub page_ids: Vec<String>,
}

impl Plan {
    /// Scale and offset that put a page of `w` x `h` points on the book page.
    pub fn place(&self, w: f32, h: f32) -> (f32, f32, f32) {
        if (w - self.canon.0).abs() < 0.75 && (h - self.canon.1).abs() < 0.75 {
            return (self.px_per_pt, 0.0, 0.0);
        }
        let s = (self.book.0 / w).min(self.book.1 / h);
        (s, (self.book.0 - w * s) / 2.0, (self.book.1 - h * s) / 2.0)
    }
}

/// What a worker keeps between pages.
pub(crate) struct Worker<'a> {
    pub fonts: FontTable,
    pub render_cache: RenderCache<'a>,
    pub settings: InterpreterSettings,
}

impl Worker<'_> {
    pub fn new() -> Self {
        Worker { fonts: FontTable::new(), render_cache: RenderCache::new(), settings: InterpreterSettings::default() }
    }
}

pub(crate) struct Shared<'s> {
    pub plan: &'s Plan,
    pub assets: &'s Assets,
    pub known: &'s Mutex<HashMap<String, (String, bool)>>,
}

#[derive(Default)]
pub(crate) struct PageOut {
    /// Objects bottom to top, ids not yet assigned.
    pub objects: Vec<Object>,
    pub background: Option<Color>,
    /// Image mode: the asset holding the rendered page.
    pub image: Option<String>,
    pub text_chars: usize,
    pub unsupported: Vec<(String, usize)>,
    pub warnings: Vec<String>,
    /// Size of the page in points, as the PDF declares it.
    pub size_pt: (f32, f32),
}

impl PageOut {
    fn unsupported(&mut self, what: impl Into<String>, n: usize) {
        if n > 0 {
            self.unsupported.push((what.into(), n));
        }
    }
}

fn transparent() -> Color {
    Color::rgba(0, 0, 0, 0)
}

fn plain_html(l: &Line) -> String {
    format!("<p style=\"margin:0;\">{}</p>", colophon_core::xhtml::escape_text(&l.text()))
}

fn text_object(t: &TextOut, name: String, ink: Color, nowrap: bool) -> Object {
    let mut tb = TextBox::new(t.html.clone());
    if !t.family.is_empty() {
        tb.font_family = Some(t.family.clone());
    }
    tb.font_size = Some(t.size);
    tb.color = Some(ink);
    tb.line_height = Some(t.line_height);
    let mut o = Object::new("", name, t.frame, Kind::Text(tb));
    o.rotation = t.rotation;
    // Text is allowed to spill over its box (a substitute font is never exactly as wide).
    o.css = if nowrap || t.single_line { "overflow:visible;white-space:nowrap;".into() } else { "overflow:visible;".into() };
    o
}

fn shape_object(s: &ShapeRec) -> Object {
    let geometry = if s.geom == ShapeGeom::Ellipse { ShapeGeometry::Ellipse } else { ShapeGeometry::Rect };
    let mut o = Object::new("", if s.fill.is_some() { "Shape" } else { "Outline" }, s.rect, Kind::Shape(ShapeBox { geometry, pattern: None }));
    o.appearance.fill = s.fill;
    o.appearance.border = s.border.map(|(c, w)| Border { color: c, width: w, style: BorderStyle::Solid });
    o.appearance.radius = s.radius;
    if let Some(b) = s.blend {
        o.css = format!("mix-blend-mode:{b};");
    }
    o.decorative = true;
    o
}

fn image_object(r: &ImageRec) -> Object {
    let mut img = ImageBox::new(r.asset.clone());
    img.fit = Fit::Fill;
    let mut o = Object::new("", "Image", r.frame, Kind::Image(img));
    o.rotation = r.rotation;
    if r.opacity < 0.999 {
        o.opacity = r.opacity.clamp(0.0, 1.0);
    }
    o
}

fn overlaps(a: &Rect, b: &Rect, gap: f32) -> bool {
    a.x - gap < b.right() && b.x - gap < a.right() && a.y - gap < b.bottom() && b.y - gap < a.bottom()
}

fn union(a: &Rect, b: &Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
}

/// Link rectangles in book px, merged when two rectangles with the same target touch.
fn link_objects(links: &[PdfLink], base: &Affine, plan: &Plan, page_idx: usize, lines: &[Line]) -> Vec<Object> {
    let mut items: Vec<(Rect, Action, String)> = vec![];
    for l in links {
        let corners = [Point::new(l.rect[0], l.rect[1]), Point::new(l.rect[2], l.rect[1]), Point::new(l.rect[2], l.rect[3]), Point::new(l.rect[0], l.rect[3])].map(|p| *base * p);
        let x0 = corners.iter().map(|p| p.x).fold(f64::MAX, f64::min);
        let x1 = corners.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        let y0 = corners.iter().map(|p| p.y).fold(f64::MAX, f64::min);
        let y1 = corners.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        let rect = Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
        if rect.w < 1.0 || rect.h < 1.0 {
            continue;
        }
        let last = plan.page_ids.len().saturating_sub(1);
        let (action, label) = match &l.target {
            LinkTarget::Page(i) if *i < plan.page_ids.len() => (Action::GoToPage { page: plan.page_ids[*i].clone() }, format!("page {}", i + 1)),
            LinkTarget::Page(_) => continue,
            LinkTarget::Url(u) => (Action::OpenUrl { url: u.clone() }, u.clone()),
            LinkTarget::NextPage => (Action::NextPage, "next page".to_string()),
            LinkTarget::PrevPage => (Action::PrevPage, "previous page".to_string()),
            LinkTarget::FirstPage => (Action::GoToPage { page: plan.page_ids[0].clone() }, "first page".to_string()),
            LinkTarget::LastPage => (Action::GoToPage { page: plan.page_ids[last].clone() }, "last page".to_string()),
        };
        let _ = page_idx;
        items.push((rect, action, label));
    }
    // Merge neighbours with the same target (a link over two lines of text, or text plus its underline).
    let mut merged: Vec<(Rect, Action, String)> = vec![];
    for (rect, action, label) in items {
        match merged.iter_mut().find(|(r, a, _)| *a == action && overlaps(r, &rect, 2.0)) {
            Some((r, _, _)) => *r = union(r, &rect),
            None => merged.push((rect, action, label)),
        }
    }
    merged
        .into_iter()
        .map(|(rect, action, label)| {
            let mut covered: Vec<&Line> = lines
                .iter()
                .filter(|l| {
                    let cx = l.x + l.len / 2.0;
                    let cy = l.y - l.size * 0.3;
                    cx >= rect.x && cx <= rect.right() && cy >= rect.y && cy <= rect.bottom()
                })
                .collect();
            covered.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
            let mut text: String = covered.iter().map(|l| l.text()).collect::<Vec<_>>().join(" ");
            if let Some((i, _)) = text.char_indices().nth(80) {
                text.truncate(i);
            }
            let mut o = Object::new("", format!("Link: {}", if text.is_empty() { label.clone() } else { text.clone() }), rect, Kind::Shape(ShapeBox::default()));
            o.alt = if text.is_empty() { format!("Link to {label}") } else { text };
            o.bindings.push(Binding { on: Trigger::Tap, actions: vec![action] });
            o
        })
        .collect()
}

/// Merges overlapping boxes into regions.
pub(crate) fn clusters(boxes: &[Rect], gap: f32) -> Vec<Rect> {
    let mut out: Vec<Rect> = vec![];
    for b in boxes {
        let mut cur = *b;
        while let Some(i) = out.iter().position(|r| overlaps(r, &cur, gap)) {
            cur = union(&out.remove(i), &cur);
        }
        out.push(cur);
    }
    out
}

/// Runs the interpreter over `page` with `collector`, surviving a panic inside hayro.
fn interpret<'a>(page: &'a Page<'a>, base: Affine, bounds: KRect, collector: &mut Collector<'_>) -> bool {
    let cache = InterpreterCache::new();
    let settings = InterpreterSettings::default();
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut ctx = Context::new(base, bounds, &cache, page.xref(), settings);
        interpret_page(page, &mut ctx, collector);
    }))
    .is_ok()
}

pub(crate) fn process_page<'a>(sh: &Shared<'_>, wk: &mut Worker<'a>, cat: &Catalog<'a>, page: &'a Page<'a>, idx: usize) -> PageOut {
    let plan = sh.plan;
    let mut out = PageOut::default();
    let (w_pt, h_pt) = page.render_dimensions();
    out.size_pt = (w_pt, h_pt);
    let (s, dx, dy) = plan.place(w_pt, h_pt);
    let base = Affine::translate((f64::from(dx), f64::from(dy))) * Affine::scale(f64::from(s)) * page.initial_transform(true).to_kurbo();
    let bounds = KRect::new(0.0, 0.0, f64::from(plan.book.0), f64::from(plan.book.1));
    let n = idx + 1;

    wk.fonts.declare_page_fonts(page);
    let known = sh.known;
    let ctx = ImageCtx { assets: sh.assets, known, jpeg_quality: plan.jpeg_quality };
    let text_mode = plan.mode == PdfMode::Text;
    let mut collector = Collector::new(plan.book, &mut wk.fonts, text_mode.then_some(&ctx));
    let ok = interpret(page, base, bounds, &mut collector);
    if !ok {
        out.warnings.push(format!("page {n}: the page contents could not be read completely; what was read is kept"));
    }
    let Collector { glyphs, shapes, pictures, complex, no_unicode, image_failures, .. } = collector;
    let fonts: Vec<FontInfo> = wk.fonts.fonts.clone();
    let lines = layout::lines(&glyphs, &fonts);
    out.text_chars = lines.iter().map(|l| l.text().chars().count()).sum();
    if no_unicode > 0 {
        out.warnings.push(format!("page {n}: {no_unicode} characters have no Unicode value in the PDF and are missing from the text"));
        out.unsupported("characters without a Unicode value", no_unicode);
    }
    for why in image_failures.iter().take(3) {
        out.warnings.push(format!("page {n}: {why}"));
    }
    out.unsupported("images that could not be extracted", image_failures.len());

    let annots = cat.page_annots(page);
    for why in &annots.skipped {
        out.unsupported(why.clone(), 1);
    }

    match plan.mode {
        PdfMode::Image => {
            let max_side = w_pt.max(h_pt);
            let px_per_pt = (s * plan.scale).min(6000.0 / max_side.max(1.0));
            let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render_page(page, &wk.render_cache, &wk.settings, px_per_pt)));
            match rendered {
                Ok(pix) => match encode(&pix, plan.jpeg_quality) {
                    Ok((bytes, ext)) => {
                        let asset = format!("images/page-{n:04}.{ext}");
                        match sh.assets.store(&asset, &bytes) {
                            Ok(()) => {
                                let mut img = ImageBox::new(asset.clone());
                                img.fit = Fit::Fill;
                                // Pages of the book's own size fill the page exactly (the rounding of the book size must not push the picture past the edge).
                                let canonical = dx == 0.0 && dy == 0.0 && s == plan.px_per_pt;
                                let frame = if canonical { Rect::new(0.0, 0.0, plan.book.0, plan.book.1) } else { Rect::new(dx, dy, w_pt * s, h_pt * s) };
                                let mut o = Object::new("", format!("Page {n} (picture)"), frame, Kind::Image(img));
                                o.locked = true;
                                if out.text_chars > 0 {
                                    // The text layer carries the words, so the picture adds nothing for a screen reader.
                                    o.decorative = true;
                                } else {
                                    o.alt = format!("Page {n} of the PDF (no text layer)");
                                }
                                out.objects.push(o);
                                out.image = Some(asset);
                            }
                            Err(e) => out.warnings.push(format!("page {n}: could not write the page picture: {e}")),
                        }
                    }
                    Err(e) => out.warnings.push(format!("page {n}: {e}")),
                },
                Err(_) => out.warnings.push(format!("page {n}: the page could not be drawn (internal error); it was left blank")),
            }
            // Invisible, selectable text over the picture.
            if !lines.is_empty() {
                let children: Vec<Object> = lines
                    .iter()
                    .map(|l| {
                        let mut t = layout::render_line(l, &fonts);
                        t.html = plain_html(l);
                        text_object(&t, format!("Text: {}", t.preview), transparent(), true)
                    })
                    .collect();
                let mut g = Object::new("", "Text layer (search and selection)", Rect::new(0.0, 0.0, plan.book.0, plan.book.1), Kind::Group(Group { children }));
                g.locked = true;
                out.objects.push(g);
            }
        }
        PdfMode::Text => build_text_mode(&mut out, plan, sh, &lines, &fonts, shapes, pictures, complex, n),
    }

    let links = link_objects(&annots.links, &base, plan, idx, &lines);
    out.objects.extend(links);
    out
}

#[allow(clippy::too_many_arguments)]
fn build_text_mode(out: &mut PageOut, plan: &Plan, sh: &Shared<'_>, lines: &[Line], fonts: &[FontInfo], mut shapes: Vec<ShapeRec>, pictures: Vec<ImageRec>, complex: Vec<ComplexRec>, n: usize) {
    let page_rect = Rect::new(0.0, 0.0, plan.book.0, plan.book.1);
    let mut items: Vec<(u32, Object)> = vec![];

    // A first, page-sized, opaque fill is the page background.
    let first_ink = lines.iter().map(|l| l.seq).chain(pictures.iter().map(|p| p.seq)).min().unwrap_or(u32::MAX);
    if let Some(i) = shapes.iter().position(|s| s.seq < first_ink && s.fill.is_some_and(|c| c.a == 255) && s.border.is_none() && s.rect.w >= page_rect.w * 0.97 && s.rect.h >= page_rect.h * 0.97) {
        let s = shapes.remove(i);
        let c = s.fill.unwrap_or(Color::WHITE);
        if c != Color::WHITE {
            out.background = Some(c);
        }
    }

    // Polygons, curves and diagonal lines have no editable form. Each cluster of them is drawn again, alone, into a
    // transparent picture, so it keeps its place and colour without hiding the text and photos around it.
    let drawable: Vec<&ComplexRec> = complex.iter().filter(|c| !c.pattern).collect();
    let patterned = complex.len() - drawable.len();
    out.unsupported("gradient or pattern fills (left out)", patterned);
    if !drawable.is_empty() {
        let boxes: Vec<Rect> = drawable.iter().map(|c| c.bbox).collect();
        let mut made = 0usize;
        for (k, region) in clusters(&boxes, 3.0).iter().enumerate() {
            let region = Rect::new((region.x - 2.0).floor(), (region.y - 2.0).floor(), region.w.ceil() + 4.0, region.h.ceil() + 4.0);
            let ops: Vec<&ComplexRec> = drawable.iter().copied().filter(|c| overlaps(&region, &c.bbox, 0.0)).collect();
            let seq = ops.iter().map(|c| c.seq).min().unwrap_or(0);
            match super::raster::render_vectors(&ops, region, plan.scale) {
                Some(png) => {
                    let asset = format!("images/page-{n:04}-art{}.png", k + 1);
                    if sh.assets.store(&asset, &png).is_ok() {
                        let mut img = ImageBox::new(asset);
                        img.fit = Fit::Fill;
                        let mut o = Object::new("", "Vector artwork (picture)", region, Kind::Image(img));
                        o.decorative = true;
                        items.push((seq, o));
                        made += ops.len();
                    }
                }
                None => out.warnings.push(format!("page {n}: a region of vector artwork could not be drawn and was left out")),
            }
        }
        out.unsupported("vector artwork drawn into pictures (drawing operations)", made);
    }

    for s in &shapes {
        items.push((s.seq, shape_object(s)));
    }
    for p in &pictures {
        items.push((p.seq, image_object(p)));
    }
    let groups = layout::blocks(lines);
    let mut in_block = vec![false; lines.len()];
    for chain in &groups {
        for &i in chain {
            in_block[i] = true;
        }
        let refs: Vec<&Line> = chain.iter().map(|&i| &lines[i]).collect();
        let t = layout::render_block(&refs, fonts);
        let ink = if t.invisible { transparent() } else { t.color };
        let name = if t.invisible { format!("OCR text: {}", t.preview) } else { format!("Text: {}", t.preview) };
        items.push((t.seq, text_object(&t, name, ink, false)));
    }
    for (i, l) in lines.iter().enumerate() {
        if in_block[i] {
            continue;
        }
        let t = layout::render_line(l, fonts);
        let ink = if t.invisible { transparent() } else { t.color };
        items.push((t.seq, text_object(&t, format!("Text: {}", t.preview), ink, true)));
    }
    items.sort_by_key(|(seq, _)| *seq);
    out.objects.extend(items.into_iter().map(|(_, o)| o));
}
