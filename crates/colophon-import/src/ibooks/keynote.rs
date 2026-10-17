//! Keynote (`.kpf`) widgets -> decks of tagged objects.
//!
//! A `.kpf` bundle is Keynote's web-player format: `header.json` (slide order and size), one
//! `<slideId>/<slideId>.json` per slide and `global/shared.pdf`. A slide JSON holds
//!
//! * `events[]`: the slide's builds. The **last** event is the finished slide: its `baseLayer` is a
//!   tree of CoreAnimation-style layers (position, size, anchor, opacity, `hidden`, `contentsRect`),
//!   and its `hyperlinks[]` are the tap rectangles (`?slideid=<id>` jumps, `?slide=first`, web links);
//! * `assets`: every layer texture is a *page of the shared PDF* (`index`, vector artwork or a picture
//!   wrapped in a PDF page, sized exactly like the layer that shows it).
//!
//! The importer draws each slide's layer tree into one picture with `hayro` (a pure-Rust PDF
//! rasteriser, so nothing platform-specific is needed), then emits the deck pattern Colophon already
//! uses: one group of objects per slide sharing a tag (`kp3-s2`), slide 1 visible and the others
//! hidden, a transparent button per tap rectangle that hides its own slide and shows the target.
//!
//! What is not carried over: build animations and transitions (each slide shows its finished state),
//! sounds, autoplay, and layer rotation/sublayer transforms (none occur in the Neuroanatomy decks).

use super::pack::Pack;
use super::Importer;
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Shape};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};
use serde_json::Value;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Slides are drawn at this multiple of the widget's on-page size (never above the slide's own size).
/// 1.0 is the stage size; 2.0 would be sharp on a 2x screen at four times the pixels.
pub(super) const DECK_PIXEL_RATIO: f32 = 1.5;
/// JPEG quality of the rendered slides (4:4:4, so coloured text stays crisp).
const JPEG_QUALITY: u8 = 86;

/// Guard rails against a corrupt or hostile bundle.
const MAX_SLIDES: usize = 400;
const MAX_LAYER_DEPTH: usize = 48;
const MAX_SLIDE_SIDE: f64 = 8192.0;

// ---------------------------------------------------------------------------------------
// reading the bundle
// ---------------------------------------------------------------------------------------

/// Where the bundle's files come from (the zip while importing, a map in tests).
pub(super) trait Source {
    fn read_text(&mut self, path: &str) -> Option<String>;
}

impl Source for Pack {
    fn read_text(&mut self, path: &str) -> Option<String> {
        self.text(path)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Link {
    Slide(String),
    First,
    Last,
    Next,
    Previous,
    Url(String),
}

#[derive(Debug, Clone)]
pub(super) struct Tap {
    /// In slide pixels, clamped to the slide.
    pub rect: Rect,
    pub link: Link,
    /// The spoken name of the target (the slide's own accessibility text under the rectangle).
    pub label: String,
}

#[derive(Debug, Clone, Copy)]
struct Texture {
    /// Page index in the shared PDF.
    page: usize,
}

#[derive(Debug, Clone)]
struct Layer {
    position: (f64, f64),
    size: (f64, f64),
    anchor: (f64, f64),
    affine: [f64; 6],
    opacity: f64,
    hidden: bool,
    masks_to_bounds: bool,
    /// x, y, w, h of the visible part of the texture, 0..1
    contents: [f64; 4],
    texture: Option<Texture>,
    children: Vec<Layer>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Slide {
    pub id: String,
    root: Option<Layer>,
    pub taps: Vec<Tap>,
    /// Joined accessibility texts of the slide (alt text for its picture).
    pub alt: String,
    /// More than one event: the slide has builds that are not played.
    pub builds: bool,
    /// Layers that named a texture the slide does not list (drawn as nothing).
    pub missing_textures: usize,
    /// Why the slide's JSON could not be read.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Deck {
    pub width: f32,
    pub height: f32,
    pub slides: Vec<Slide>,
    /// Path of the shared PDF inside the bundle.
    pub pdf: String,
    /// Links that were not understood (neither a slide nor a web address).
    pub unknown_links: usize,
}

fn f(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn point(v: Option<&Value>, a: &str, b: &str) -> Option<(f64, f64)> {
    let v = v?;
    Some((f(v, a)?, f(v, b)?))
}

fn parse_layer(v: &Value, assets: &Value, depth: usize, missing: &mut usize) -> Option<Layer> {
    if depth > MAX_LAYER_DEPTH {
        return None;
    }
    let st = v.get("initialState")?;
    let size = (f(st, "width")?, f(st, "height")?);
    let position = point(st.get("position"), "pointX", "pointY")?;
    let anchor = point(st.get("anchorPoint"), "pointX", "pointY").unwrap_or((0.5, 0.5));
    let mut affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    if let Some(a) = st.get("affineTransform").and_then(Value::as_array).filter(|a| a.len() == 6) {
        for (i, x) in a.iter().enumerate() {
            affine[i] = x.as_f64().unwrap_or(affine[i]);
        }
    }
    let contents = st.get("contentsRect").map_or([0.0, 0.0, 1.0, 1.0], |c| [f(c, "x").unwrap_or(0.0), f(c, "y").unwrap_or(0.0), f(c, "width").unwrap_or(1.0), f(c, "height").unwrap_or(1.0)]);
    let texture = match v.get("texture").and_then(Value::as_str) {
        None => None,
        Some(key) => match assets.get(key).and_then(|a| a.get("index")).and_then(Value::as_u64) {
            Some(i) => Some(Texture { page: i as usize }),
            None => {
                *missing += 1;
                None
            }
        },
    };
    let children = v.get("layers").and_then(Value::as_array).map(|l| l.iter().filter_map(|c| parse_layer(c, assets, depth + 1, missing)).collect()).unwrap_or_default();
    Some(Layer {
        position,
        size,
        anchor,
        affine,
        opacity: f(st, "opacity").unwrap_or(1.0).clamp(0.0, 1.0),
        hidden: st.get("hidden").and_then(Value::as_bool).unwrap_or(false),
        masks_to_bounds: st.get("masksToBounds").and_then(Value::as_bool).unwrap_or(false),
        contents,
        texture,
        children,
    })
}

fn rect_of(v: &Value) -> Option<Rect> {
    Some(Rect::new(f(v, "x")? as f32, f(v, "y")? as f32, f(v, "width")? as f32, f(v, "height")? as f32))
}

fn contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h
}

fn parse_link(url: &str) -> Option<Link> {
    let url = url.trim();
    if let Some(id) = url.strip_prefix("?slideid=") {
        return Some(Link::Slide(id.to_string()));
    }
    if let Some(which) = url.strip_prefix("?slide=") {
        return match which.to_ascii_lowercase().as_str() {
            "first" => Some(Link::First),
            "last" => Some(Link::Last),
            "next" => Some(Link::Next),
            "previous" | "prev" => Some(Link::Previous),
            _ => None,
        };
    }
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")).then(|| Link::Url(url.to_string()))
}

fn parse_slide(id: &str, json: &Value, deck: (f32, f32), unknown_links: &mut usize) -> Slide {
    let mut slide = Slide { id: id.to_string(), ..Default::default() };
    let Some(events) = json.get("events").and_then(Value::as_array).filter(|e| !e.is_empty()) else {
        slide.error = Some("no events".into());
        return slide;
    };
    slide.builds = events.len() > 1;
    let end = &events[events.len() - 1];
    let assets = json.get("assets").unwrap_or(&Value::Null);
    slide.root = end.get("baseLayer").and_then(|l| parse_layer(l, assets, 0, &mut slide.missing_textures));

    let spoken: Vec<(Rect, String)> = end
        .get("accessibility")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| Some((rect_of(a.get("targetRectangle")?)?, a.get("text")?.as_str()?.trim().to_string())))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    let mut alt = String::new();
    for (_, t) in &spoken {
        if !alt.is_empty() {
            alt.push_str(", ");
        }
        alt.push_str(t);
    }
    slide.alt = alt.chars().take(400).collect();

    for hl in end.get("hyperlinks").and_then(Value::as_array).into_iter().flatten() {
        let (Some(url), Some(rect)) = (hl.get("url").and_then(Value::as_str), hl.get("targetRectangle").and_then(rect_of)) else { continue };
        let Some(link) = parse_link(url) else {
            *unknown_links += 1;
            continue;
        };
        // Clamp to the slide; a rectangle that ends up empty is dropped.
        let (x0, y0) = (rect.x.max(0.0), rect.y.max(0.0));
        let (x1, y1) = ((rect.x + rect.w).min(deck.0), (rect.y + rect.h).min(deck.1));
        if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
            continue;
        }
        let clamped = Rect::new(x0, y0, x1 - x0, y1 - y0);
        let (cx, cy) = (clamped.x + clamped.w / 2.0, clamped.y + clamped.h / 2.0);
        let label = spoken.iter().find(|(r, _)| contains(*r, cx, cy)).map(|(_, t)| t.clone()).unwrap_or_default();
        slide.taps.push(Tap { rect: clamped, link, label });
    }
    slide
}

/// Reads `header.json` and every slide JSON of the bundle folder `bundle` (a path inside the zip).
pub(super) fn load(src: &mut dyn Source, bundle: &str) -> Result<Deck, String> {
    let header: Value = src.read_text(&format!("{bundle}/header.json")).and_then(|t| serde_json::from_str(&t).ok()).ok_or("header.json is missing or unreadable")?;
    let (w, h) = (f(&header, "slideWidth").unwrap_or(0.0), f(&header, "slideHeight").unwrap_or(0.0));
    if !(w >= 16.0 && h >= 16.0 && w <= MAX_SLIDE_SIDE && h <= MAX_SLIDE_SIDE) {
        return Err(format!("unusable slide size {w} x {h}"));
    }
    let ids: Vec<String> = header.get("slideList").and_then(Value::as_array).map(|l| l.iter().filter_map(|i| i.as_str().map(String::from)).collect()).unwrap_or_default();
    if ids.is_empty() {
        return Err("the deck lists no slides".into());
    }
    if ids.len() > MAX_SLIDES {
        return Err(format!("{} slides is more than the importer reads ({MAX_SLIDES})", ids.len()));
    }
    let mut deck = Deck { width: w as f32, height: h as f32, pdf: format!("{bundle}/global/shared.pdf"), ..Default::default() };
    for id in &ids {
        let slide = match src.read_text(&format!("{bundle}/{id}/{id}.json")).and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            Some(j) => parse_slide(id, &j, (deck.width, deck.height), &mut deck.unknown_links),
            None => Slide { id: id.clone(), error: Some("slide file is missing or unreadable".into()), ..Default::default() },
        };
        deck.slides.push(slide);
    }
    Ok(deck)
}

// ---------------------------------------------------------------------------------------
// drawing
// ---------------------------------------------------------------------------------------

struct Painter<'a> {
    pages: &'a [hayro::hayro_syntax::page::Page<'a>],
    cache: &'a RenderCache<'a>,
    settings: &'a InterpreterSettings,
    render: &'a RenderSettings,
}

fn matrix(parent: Affine, l: &Layer) -> Affine {
    let a = Affine::new(l.affine);
    parent * Affine::translate(l.position) * a * Affine::translate((-l.anchor.0 * l.size.0, -l.anchor.1 * l.size.1))
}

impl Painter<'_> {
    fn layer(&self, ctx: &mut RenderContext, l: &Layer, parent: Affine, depth: usize) -> usize {
        if l.hidden || l.opacity <= 0.0 || depth > MAX_LAYER_DEPTH {
            return 0;
        }
        let m = matrix(parent, l);
        let grouped = l.opacity < 1.0;
        if grouped {
            ctx.push_opacity_layer(l.opacity as f32);
        }
        let clipped = l.masks_to_bounds;
        if clipped {
            ctx.set_transform(m);
            ctx.push_clip_layer(&hayro::kurbo::Rect::new(0.0, 0.0, l.size.0, l.size.1).to_path(0.1));
        }
        let mut missing = 0;
        if let Some(t) = l.texture {
            missing += self.texture(ctx, l, t, m);
        }
        for c in &l.children {
            missing += self.layer(ctx, c, m, depth + 1);
        }
        if clipped {
            ctx.pop_layer();
        }
        if grouped {
            ctx.pop_layer();
        }
        missing
    }

    /// Draws one page of the shared PDF into the layer's bounds; returns 1 when the page does not exist.
    fn texture(&self, ctx: &mut RenderContext, l: &Layer, t: Texture, m: Affine) -> usize {
        let Some(page) = self.pages.get(t.page) else { return 1 };
        let (tw, th) = page.render_dimensions();
        let (tw, th) = (f64::from(tw), f64::from(th));
        let [cx, cy, cw, ch] = l.contents;
        if cw <= 0.0 || ch <= 0.0 || tw <= 0.0 || th <= 0.0 || l.size.0 <= 0.0 || l.size.1 <= 0.0 {
            return 0;
        }
        // contentsRect is the part of the texture that fills the layer's bounds.
        let (sx, sy, sw, sh) = (cx * tw, cy * th, cw * tw, ch * th);
        let local = Affine::scale_non_uniform(l.size.0 / sw, l.size.1 / sh) * Affine::translate((-sx, -sy));
        let cropped = (cx, cy, cw, ch) != (0.0, 0.0, 1.0, 1.0);
        if cropped {
            ctx.set_transform(m);
            ctx.push_clip_layer(&hayro::kurbo::Rect::new(0.0, 0.0, l.size.0, l.size.1).to_path(0.1));
        }
        let transform = m * local * page.initial_transform(true).to_kurbo();
        render_into(page, self.cache, self.settings, self.render, ctx, transform);
        if cropped {
            ctx.pop_layer();
        }
        0
    }
}

/// One finished slide as RGB bytes plus the number of layers that pointed at a missing PDF page.
fn paint_slide(painter: &Painter, ctx: &mut RenderContext, slide: &Slide, deck: &Deck, w: u16, h: u16) -> Result<(Vec<u8>, usize), String> {
    let root = slide.root.as_ref().ok_or("the slide has no layers")?;
    ctx.reset_and_resize(w, h);
    let scale = Affine::scale_non_uniform(f64::from(w) / f64::from(deck.width), f64::from(h) / f64::from(deck.height));
    let missing = painter.layer(ctx, root, scale, 0);
    ctx.flush();
    let mut pixmap = Pixmap::new(w, h);
    ctx.render_with(&mut pixmap, &mut Resources::default(), RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
    // Premultiplied over opaque white: add back the white behind any partly transparent pixel.
    let mut rgb = Vec::with_capacity(usize::from(w) * usize::from(h) * 3);
    for p in pixmap.data() {
        let behind = 255 - p.a;
        rgb.extend_from_slice(&[p.r.saturating_add(behind), p.g.saturating_add(behind), p.b.saturating_add(behind)]);
    }
    Ok((rgb, missing))
}

pub(super) fn encode_jpeg(rgb: &[u8], w: u16, h: u16) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(rgb.len() / 8);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, JPEG_QUALITY);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
    enc.encode(rgb, w, h, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A rendered slide (encoded by the caller's encoder) and how many layers could not be drawn.
pub(super) struct Shot {
    pub data: Vec<u8>,
    pub missing_textures: usize,
}

/// Packed RGB rows in, an image file out.
pub(super) type Encoder<'a> = &'a dyn Fn(&[u8], u16, u16) -> Result<Vec<u8>, String>;

/// Draws every slide of the deck at `w` x `h` pixels. The outer `Err` means the PDF itself could not
/// be used (or the renderer panicked); an inner `Err` is one slide that failed.
pub(super) fn render_deck(deck: &Deck, pdf: Vec<u8>, w: u16, h: u16, encode: Encoder) -> Result<Vec<Result<Shot, String>>, String> {
    catch_unwind(AssertUnwindSafe(|| {
        let pdf = Pdf::new(pdf).map_err(|e| format!("shared.pdf cannot be read ({e:?})"))?;
        let pages = pdf.pages();
        let cache = RenderCache::new();
        let settings = InterpreterSettings::default();
        let render = RenderSettings::default();
        let painter = Painter { pages: &pages, cache: &cache, settings: &settings, render: &render };
        let mut ctx = RenderContext::new(w, h);
        let mut out = Vec::with_capacity(deck.slides.len());
        for slide in &deck.slides {
            let shot = match catch_unwind(AssertUnwindSafe(|| paint_slide(&painter, &mut ctx, slide, deck, w, h))) {
                Ok(Ok((rgb, missing_textures))) => encode(&rgb, w, h).map(|data| Shot { data, missing_textures }),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("the PDF renderer failed on this slide".to_string()),
            };
            out.push(shot);
        }
        Ok(out)
    }))
    .unwrap_or_else(|_| Err("the PDF renderer failed".to_string()))
}

// ---------------------------------------------------------------------------------------
// the deck as objects
// ---------------------------------------------------------------------------------------

fn transparent_button(label: &str) -> Button {
    // The title is the spoken name of the tap target; it is drawn in a fully transparent colour.
    Button { title: label.to_string(), font_family: None, font_size: Some(12.0), color: Some(Color::rgba(0, 0, 0, 0)) }
}

fn hide_tag(tag: &str) -> Action {
    Action::Hide { targets: vec![Target::Tag(tag.to_string())], effect: Effect::default() }
}

fn show_tag(tag: &str) -> Action {
    Action::Show { targets: vec![Target::Tag(tag.to_string())], effect: Effect::default() }
}

impl Importer {
    /// Converts the deck in `bundle` into tagged objects inside `stage`. `Err` carries the reason the
    /// slides could not be drawn; nothing is added to `out` then.
    pub(super) fn keynote_deck(&mut self, bundle: &str, name: &str, title: &str, stage: Rect, out: &mut Vec<Object>) -> Result<(), String> {
        let deck = load(&mut self.pack, bundle)?;
        let pdf = self.pack.bytes(&deck.pdf).ok_or("global/shared.pdf is missing")?;

        // The slide fills the stage as far as its proportions allow; pixels follow the on-page size.
        let fit = (stage.w / deck.width).min(stage.h / deck.height);
        let px = (fit * DECK_PIXEL_RATIO).min(1.0);
        let (pw, ph) = (((deck.width * px).round() as u16).max(1), ((deck.height * px).round() as u16).max(1));
        let shots = render_deck(&deck, pdf, pw, ph, &encode_jpeg)?;
        let frame = Rect::new(stage.x + (stage.w - deck.width * fit) / 2.0, stage.y + (stage.h - deck.height * fit) / 2.0, deck.width * fit, deck.height * fit);

        let kp = self.id("kp");
        let tag = |i: usize| format!("{kp}-s{}", i + 1);
        let n = deck.slides.len();
        let mut taps = 0usize;
        let mut thumbs: Vec<usize> = vec![];
        let mut missing_textures = 0usize;
        let mut made: Vec<Object> = vec![];

        for (i, (slide, shot)) in deck.slides.iter().zip(shots).enumerate() {
            // A slide that failed keeps its small per-slide thumbnail so the deck still navigates.
            let src = match shot {
                Ok(s) => {
                    missing_textures += s.missing_textures;
                    self.write_asset(&format!("{name}-slide-{}.jpg", i + 1), &s.data)
                }
                Err(why) => {
                    thumbs.push(i + 1);
                    self.report.warn(format!("Keynote widget “{name}”: slide {} could not be drawn ({why}); its 266 px thumbnail is used instead", i + 1));
                    self.asset(&format!("{bundle}/{}/thumbnail.jpeg", slide.id))
                }
            };
            let Some(src) = src else { return Err(format!("slide {} has no picture", i + 1)) };
            let mut io = self.object(format!("Slide {}", i + 1), frame, Kind::Image(ImageBox { fit: Fit::Fill, ..ImageBox::new(src) }));
            io.alt = if slide.alt.is_empty() { format!("{}, slide {} of {n}", if title.is_empty() { name } else { title }, i + 1) } else { slide.alt.clone() };
            io.tags.push(tag(i));
            io.hidden = i > 0;
            made.push(io);

            let k = frame.w / deck.width;
            for t in &slide.taps {
                let target = match &t.link {
                    Link::Slide(id) => match deck.slides.iter().position(|s| &s.id == id) {
                        Some(j) => Some(j),
                        None => {
                            self.report.warn(format!("Keynote widget “{name}”: a link on slide {} points at a slide that is not in the deck and was dropped", i + 1));
                            continue;
                        }
                    },
                    Link::First => Some(0),
                    Link::Last => Some(n - 1),
                    Link::Next => Some((i + 1).min(n - 1)),
                    Link::Previous => Some(i.saturating_sub(1)),
                    Link::Url(_) => None,
                };
                let (actions, label) = match (&t.link, target) {
                    (_, Some(j)) if j == i => {
                        // A link to the slide it sits on does nothing.
                        continue;
                    }
                    (Link::Url(u), _) => (vec![Action::OpenUrl { url: u.clone() }], if t.label.is_empty() { u.clone() } else { t.label.clone() }),
                    (_, Some(j)) => (vec![hide_tag(&tag(i)), show_tag(&tag(j))], if t.label.is_empty() { format!("Go to slide {}", j + 1) } else { t.label.clone() }),
                    _ => continue,
                };
                let r = Rect::new(frame.x + t.rect.x * k, frame.y + t.rect.y * k, t.rect.w * k, t.rect.h * k);
                let mut b = self.object(
                    match target {
                        Some(j) => format!("Tap: {label} -> slide {}", j + 1, label = label.chars().take(40).collect::<String>()),
                        None => format!("Link: {}", label.chars().take(40).collect::<String>()),
                    },
                    r,
                    Kind::Button(transparent_button(&label)),
                );
                b.appearance.fill = Some(Color::rgba(0, 0, 0, 0));
                b.appearance.border = Some(Border { color: Color::rgba(0, 0, 0, 0), width: 0.0, style: BorderStyle::Solid });
                b.tags.push(tag(i));
                b.hidden = i > 0;
                b.bindings.push(Binding { on: Trigger::Tap, actions });
                made.push(b);
                taps += 1;
            }
        }
        out.extend(made);

        self.report.converted(format!("Keynote widget -> deck of {n} slides"));
        self.report.converted_n("Keynote slide -> picture", n - thumbs.len());
        self.report.converted_n("Keynote tap target -> button", taps);
        let builds = deck.slides.iter().filter(|s| s.builds).count();
        if builds > 0 {
            self.report.warn(format!("Keynote widget “{name}”: {builds} of {n} slides have build animations; each slide shows its finished state"));
        }
        if missing_textures > 0 {
            self.report.warn(format!("Keynote widget “{name}”: {missing_textures} layers pointed at pages missing from its PDF and were left out"));
        }
        if deck.unknown_links > 0 {
            self.report.warn(format!("Keynote widget “{name}”: {} links were neither slides nor web addresses and were dropped", deck.unknown_links));
        }
        Ok(())
    }
}
