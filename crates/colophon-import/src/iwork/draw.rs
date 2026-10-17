//! Drawables (shapes, text boxes, pictures, groups, lines, movies) -> Colophon objects.
//!
//! Shared by the Keynote and Pages importers: both store their floating content as the same
//! `TSD.*` / `TSWP.*` archives.

use super::archive::{Doc, Pkg};
use super::images;
use super::shapes::{self, Geo, Outline};
use super::style::{FillRes, Styles};
use super::text::{self, TextOut};
use super::{ty, unsupported, warn};
use crate::ImportReport;
use colophon_core::assets::{AssetKind, image_size, kind_of, sanitize_file_name};
use colophon_core::geom::{Color, Rect};
use colophon_core::xhtml::escape_text;
use colophon_core::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

/// What a hyperlink can point at while converting.
#[derive(Debug, Clone, Default)]
pub struct LinkCtx {
    /// Slide UUID (upper case) -> 1-based slide number.
    pub slide_ids: HashMap<String, usize>,
    /// `Some(key)` in deck mode (slide links become hide/show of `dk-<key>` tags).
    pub deck: Option<String>,
    /// 1-based number of the slide being converted.
    pub current: usize,
    pub count: usize,
}

impl LinkCtx {
    fn slide_actions(&self, n: usize) -> Vec<Action> {
        match &self.deck {
            Some(key) => vec![
                Action::Hide { targets: vec![Target::Tag(format!("dk-{key}"))], effect: Effect::default() },
                Action::Show { targets: vec![Target::Tag(format!("dk-{key}-s{n}"))], effect: Effect::default() },
            ],
            None => vec![Action::GoToPage { page: page_id(n) }],
        }
    }

    /// The actions a hyperlink stands for; `Err` explains why it was skipped.
    pub fn actions(&self, url: &str) -> Result<Vec<Action>, String> {
        let url = url.trim();
        if let Some(q) = url.strip_prefix("?slideid=") {
            let id = q.trim().trim_end_matches(|c: char| !c.is_ascii_hexdigit() && c != '-').to_ascii_uppercase();
            return match self.slide_ids.get(&id) {
                Some(n) => Ok(self.slide_actions(*n)),
                None => Err(format!("a link to slide {id} could not be matched to a slide of the deck")),
            };
        }
        if let Some(q) = url.strip_prefix("?slide=") {
            let target = match q.trim().trim_end_matches(|c: char| !c.is_ascii_alphabetic()) {
                "first" => Some(1),
                "last" => Some(self.count),
                "next" => (self.current < self.count).then_some(self.current + 1),
                "previous" => (self.current > 1).then(|| self.current - 1),
                _ => None,
            };
            return match target.filter(|n| *n >= 1 && *n <= self.count.max(1)) {
                Some(n) if self.count > 0 => Ok(self.slide_actions(n)),
                _ => Err(format!("the link {url} has no target")),
            };
        }
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") || lower.starts_with("tel:") {
            return Ok(vec![Action::OpenUrl { url: url.to_string() }]);
        }
        Err(format!("the link {url} is not supported"))
    }
}

pub fn page_id(n: usize) -> String {
    format!("p{n}")
}

pub struct Drawer<'a> {
    pub doc: &'a Doc,
    pub styles: Styles<'a>,
    pub pkg: Pkg,
    pub assets_dir: PathBuf,
    pub report: ImportReport,
    pub links: LinkCtx,
    used: HashMap<u64, Option<(String, Option<(u32, u32)>)>>,
    taken: HashSet<String>,
}

fn name_of(ty: u32) -> String {
    match ty {
        5021 => "chart".into(),
        6000 => "table".into(),
        3003 | 3010 => "drawing".into(),
        2012 | 2013 => "text flow object".into(),
        other => format!("object type {other}"),
    }
}

impl<'a> Drawer<'a> {
    pub fn new(doc: &'a Doc, pkg: Pkg, assets_dir: PathBuf) -> Self {
        Drawer { doc, styles: Styles::new(doc), pkg, assets_dir, report: ImportReport::default(), links: LinkCtx::default(), used: HashMap::new(), taken: HashSet::new() }
    }

    // -----------------------------------------------------------------------------------
    // Assets
    // -----------------------------------------------------------------------------------

    fn write_asset(&mut self, name: &str, bytes: &[u8]) -> Option<String> {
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
        if let Some(parent) = target.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                warn(&mut self.report, format!("cannot create {}: {e}", parent.display()));
                return None;
            }
        }
        if let Err(e) = fs::write(&target, bytes) {
            warn(&mut self.report, format!("could not write {rel}: {e}"));
            return None;
        }
        self.taken.insert(rel.clone());
        self.report.assets += 1;
        self.report.asset_bytes += bytes.len() as u64;
        Some(rel)
    }

    /// Copies (or converts) a data file into the project: `(asset path, pixel size)`.
    /// `preview` is the data id of Keynote's small PNG preview, used when the file cannot be converted.
    pub fn asset(&mut self, data: u64, preview: Option<u64>) -> Option<(String, Option<(u32, u32)>)> {
        if let Some(hit) = self.used.get(&data) {
            return hit.clone();
        }
        let result = self.load_asset(data, preview);
        self.used.insert(data, result.clone());
        result
    }

    fn read_data(&mut self, data: u64) -> Option<(String, Vec<u8>)> {
        let path = self.doc.data_path(data)?;
        let bytes = self.pkg.read(&path).ok()?;
        Some((path.rsplit('/').next().unwrap_or(&path).to_string(), bytes))
    }

    fn finish_image(&mut self, rel: String) -> (String, Option<(u32, u32)>) {
        let dims = image_size(&self.assets_dir.join(&rel));
        (rel, dims)
    }

    fn load_asset(&mut self, data: u64, preview: Option<u64>) -> Option<(String, Option<(u32, u32)>)> {
        let Some((name, bytes)) = self.read_data(data) else {
            warn(&mut self.report, format!("a picture's data file (id {data}) is missing from the package"));
            return None;
        };
        let lower = name.to_ascii_lowercase();
        let ext = lower.rsplit('.').next().unwrap_or("");
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s).to_string();
        let converted: Result<(String, Vec<u8>), String> = match ext {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => Ok((name.clone(), bytes)),
            "tif" | "tiff" => images::tiff_to_png(&bytes).map(|p| (format!("{stem}.png"), p)),
            "pdf" => images::pdf_to_image(&bytes).map(|(b, jpeg)| (format!("{stem}.{}", if jpeg { "jpg" } else { "png" }), b)),
            "mov" | "m4v" | "mp4" | "mp3" | "m4a" | "aac" | "wav" => Ok((name.clone(), bytes)),
            other => Err(format!("the .{other} format is not supported")),
        };
        match converted {
            Ok((n, b)) => {
                let rel = self.write_asset(&n, &b)?;
                Some(if kind_of(&rel) == AssetKind::Image { self.finish_image(rel) } else { (rel, None) })
            }
            Err(why) => {
                if let Some((pname, pbytes)) = preview.and_then(|p| self.read_data(p)) {
                    warn(&mut self.report, format!("{name} could not be converted ({why}); Keynote's small preview picture was used instead, so it will look soft"));
                    let rel = self.write_asset(&pname, &pbytes)?;
                    Some(self.finish_image(rel))
                } else {
                    warn(&mut self.report, format!("{name} could not be converted ({why}) and has no preview picture"));
                    unsupported(&mut self.report, format!("picture format .{ext}"));
                    None
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // Drawables
    // -----------------------------------------------------------------------------------

    /// Converts a drawable (and, for groups, everything inside it). Empty when nothing was produced.
    pub fn drawable(&mut self, id: u64) -> Vec<Object> {
        let doc = self.doc;
        let Some(obj) = doc.first(id) else {
            warn(&mut self.report, format!("object {id} is missing from the document"));
            return vec![];
        };
        let Some(m) = obj.msg() else { return vec![] };
        let out = match obj.ty {
            ty::TSD_GROUP => self.group(id, &m),
            ty::TSD_IMAGE => self.image(id, &m),
            ty::TSWP_SHAPE_INFO => m.msg(1).and_then(|shape| self.shape_info(id, &shape, Some(&m), false)),
            ty::KN_PLACEHOLDER | ty::KN_PLACEHOLDER_B => m.msg(1).and_then(|inner| inner.msg(1).and_then(|shape| self.shape_info(id, &shape, Some(&inner), true))),
            ty::TSD_SHAPE => self.shape_info(id, &m, None, false),
            ty::TSD_CONNECTION_LINE => self.line(id, &m),
            ty::TSD_MOVIE => self.movie(id, &m),
            other => Some(self.placeholder(id, &name_of(other), m.msg(1).as_ref())),
        };
        out.into_iter().collect()
    }

    fn placeholder(&mut self, id: u64, what: &str, drawable: Option<&Msg>) -> Object {
        unsupported(&mut self.report, what.to_string());
        warn(&mut self.report, format!("a {what} (object {id}) is not supported; a placeholder was added"));
        let geo = drawable.and_then(shapes::geometry).filter(|g| g.w > 0.0 && g.h > 0.0).unwrap_or(Geo { x: 0.0, y: 0.0, w: 240.0, h: 60.0, angle: 0.0 });
        let mut t = TextBox::new(format!("<p style=\"margin:0;color:#b3261e\"><b>Not imported:</b> {}</p>", escape_text(what)));
        t.padding = 8.0;
        let mut o = Object::new(format!("o{id}"), "Not imported", frame(&geo), Kind::Text(t));
        o.appearance.fill = Some(Color::rgba(179, 38, 30, 20));
        o.appearance.border = Some(Border { color: Color::rgba(179, 38, 30, 160), width: 1.0, style: BorderStyle::Dashed });
        o.rotation = shapes::css_rotation(geo.angle);
        self.report.objects += 1;
        o
    }

    /// Common drawable properties: rotation, accessibility text, hyperlink binding.
    fn decorate(&mut self, o: &mut Object, drawable: &Msg, geo: &Geo) {
        o.rotation = shapes::css_rotation(geo.angle);
        if let Some(a) = drawable.str(8).map(str::trim).filter(|s| !s.is_empty()) {
            o.alt = a.to_string();
        }
        o.locked = false;
        if let Some(url) = drawable.str(4).map(str::trim).filter(|s| !s.is_empty()) {
            match self.links.actions(url) {
                Ok(actions) => o.bindings.push(Binding { on: Trigger::Tap, actions }),
                Err(why) => {
                    warn(&mut self.report, why);
                    unsupported(&mut self.report, "hyperlink".to_string());
                }
            }
        }
    }

    fn group(&mut self, id: u64, m: &Msg) -> Option<Object> {
        let drawable = m.msg(1)?;
        let geo = shapes::geometry(&drawable)?;
        let mut children = vec![];
        for c in m.references(2) {
            children.extend(self.drawable(c));
        }
        if children.is_empty() {
            return None;
        }
        let mut o = Object::new(format!("o{id}"), "Group", frame(&geo), Kind::Group(Group { children }));
        self.decorate(&mut o, &drawable, &geo);
        self.report.objects += 1;
        Some(o)
    }

    fn apply_look(&mut self, o: &mut Object, look: &super::style::ShapeLook) {
        match &look.fill {
            Some(FillRes::Solid(c)) => o.appearance.fill = Some(*c),
            Some(FillRes::Gradient(c)) => {
                o.appearance.fill = Some(*c);
                warn(&mut self.report, "a gradient fill was replaced by its first colour");
            }
            Some(FillRes::Image(_)) => {
                unsupported(&mut self.report, "picture fill".to_string());
            }
            _ => {}
        }
        if let Some(Some(b)) = &look.border {
            o.appearance.border = Some(b.clone());
        }
        // A shadow follows what is drawn: with no fill and no outline there is nothing to cast it.
        let drawn = o.appearance.fill.is_some_and(|c| c.a > 0) || o.appearance.border.is_some() || matches!(o.kind, Kind::Image(_));
        if let Some(Some(s)) = &look.shadow {
            if drawn {
                o.appearance.shadow = Some(s.clone());
            }
        }
        if let Some(op) = look.opacity.filter(|v| (0.0..1.0).contains(v)) {
            o.opacity = op;
        }
    }

    fn outline_of(&self, shape: &Msg, geo: &Geo) -> Outline {
        match shape.msg(3) {
            Some(src) => shapes::outline(&src, geo.w, geo.h),
            None => Outline::Rect,
        }
    }

    fn path_object(&mut self, id: u64, d: &str, bbox: (f32, f32, f32, f32), flip: (bool, bool), closed: bool, look: &super::style::ShapeLook, geo: &Geo) -> Object {
        let fill = match &look.fill {
            Some(FillRes::Solid(c)) | Some(FillRes::Gradient(c)) => Some(*c),
            _ => None,
        };
        let stroke = look.border.clone().flatten().map(|b| (b.color, b.width, b.style));
        let dash = |s: BorderStyle| match s {
            BorderStyle::Solid => String::new(),
            BorderStyle::Dashed => " stroke-dasharray=\"8 5\"".to_string(),
            BorderStyle::Dotted => " stroke-dasharray=\"1 5\"".to_string(),
        };
        let stroke_dash = stroke.as_ref().map(|(_, _, s)| dash(*s)).unwrap_or_default();
        let shadow = look.shadow.clone().flatten();
        let svg = shapes::svg(d, bbox, flip, fill, stroke.as_ref().map(|(c, w, _)| (*c, *w, stroke_dash.as_str())), closed, shadow.as_ref());
        let mut o = Object::new(format!("o{id}"), "Shape", frame(geo), Kind::Html(HtmlEmbed { html: svg, scrollable: false }));
        o.decorative = true;
        if let Some(op) = look.opacity.filter(|v| (0.0..1.0).contains(v)) {
            o.opacity = op;
        }
        o
    }

    /// A text box or shape: `shape` is the `TSD.ShapeArchive`, `info` the `TSWP.ShapeInfoArchive`
    /// around it when it carries text.
    fn shape_info(&mut self, id: u64, shape: &Msg, info: Option<&Msg>, placeholder: bool) -> Option<Object> {
        let drawable = shape.msg(1)?;
        let geo = shapes::geometry(&drawable)?;
        let chain = shape.reference(2).map(|s| self.styles.chain(s)).unwrap_or_default();
        let look = self.styles.shape_look(&chain);
        let tframe = self.styles.text_frame(&chain);
        let outline = self.outline_of(shape, &geo);
        let storage = info.and_then(|m| m.reference(4).or_else(|| m.reference(2)));
        let mut links = vec![];
        let text = storage.and_then(|s| text::storage_html(self.doc, &self.styles, s, &mut links));
        // An untouched placeholder shows nothing in a presentation; one with the template's prompt text too.
        let text = if placeholder { text.filter(|t| !is_prompt(&t.plain)) } else { text };

        let mut o = match (text, &outline) {
            (Some(t), Outline::Path { d, bbox, closed, flip }) => {
                // Text inside a free-form outline: the outline and the text box side by side in a group.
                let shape_obj = {
                    let mut g = geo;
                    g.x = 0.0;
                    g.y = 0.0;
                    g.angle = 0.0;
                    let mut s = self.path_object(id, d, *bbox, *flip, *closed, &look, &g);
                    s.id = format!("o{id}-shape");
                    s
                };
                let mut tb = self.text_object(id, &t, &Geo { x: 0.0, y: 0.0, w: geo.w, h: geo.h, angle: 0.0 }, &tframe);
                tb.id = format!("o{id}-text");
                self.report.objects += 2;
                Object::new(format!("o{id}"), "Shape with text", frame(&geo), Kind::Group(Group { children: vec![shape_obj, tb] }))
            }
            (Some(t), outline) => {
                let mut o = self.text_object(id, &t, &geo, &tframe);
                self.apply_look(&mut o, &look);
                match outline {
                    Outline::RoundRect(r) => o.appearance.radius = *r,
                    Outline::Ellipse => o.appearance.radius = geo.w.min(geo.h) / 2.0,
                    _ => {}
                }
                self.report.objects += 1;
                o
            }
            (None, Outline::Path { d, bbox, closed, flip }) => {
                let o = self.path_object(id, d, *bbox, *flip, *closed, &look, &geo);
                self.report.objects += 1;
                o
            }
            (None, outline) => {
                let geometry = if *outline == Outline::Ellipse { ShapeGeometry::Ellipse } else { ShapeGeometry::Rect };
                let mut o = Object::new(format!("o{id}"), "Shape", frame(&geo), Kind::Shape(ShapeBox { geometry, pattern: None }));
                self.apply_look(&mut o, &look);
                if let Outline::RoundRect(r) = outline {
                    o.appearance.radius = *r;
                }
                if let Outline::Unknown(what) = outline {
                    warn(&mut self.report, format!("a {what} shape was drawn as a rectangle"));
                }
                // A completely invisible, unlinked shape is clutter (empty text boxes, spacers).
                let invisible = o.appearance.fill.is_none_or(|c| c.a == 0) && o.appearance.border.is_none();
                if invisible && drawable.str(4).is_none_or(|u| u.trim().is_empty()) {
                    return None;
                }
                o.decorative = true;
                self.report.objects += 1;
                o
            }
        };
        self.decorate(&mut o, &drawable, &geo);
        Some(o)
    }

    fn text_object(&mut self, id: u64, t: &TextOut, geo: &Geo, tframe: &super::style::TextFrame) -> Object {
        let mut tb = TextBox::new(t.html.clone());
        tb.font_family = t.base_font.as_deref().map(text::css_stack);
        tb.font_size = t.base_size;
        tb.color = t.base_color;
        tb.line_height = t.line_height.filter(|l| (*l - 1.0).abs() > 0.01);
        tb.valign = match tframe.valign {
            Some(1) => VAlign::Middle,
            Some(2) => VAlign::Bottom,
            _ => VAlign::Top,
        };
        let pad = tframe.padding.map_or(0.0, |(l, t, r, b)| (l + t + r + b) / 4.0);
        tb.padding = pad;
        let mut f = *geo;
        let mut nowrap = false;
        let size = t.base_size.unwrap_or(18.0);
        let char_w = size * 0.55;
        let line_h = size * 1.25 * t.line_height.unwrap_or(1.0);
        let lines: Vec<&str> = t.plain.lines().collect();
        if f.w < 1.0 {
            // Keynote stores no size for a text box that sizes itself to its text: one line per
            // paragraph, sitting at the anchor (centred, or running right or left from it).
            let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1).max(1);
            let w = longest as f32 * char_w * 1.1 + 2.0 * pad + 6.0;
            f.x -= match t.align {
                Some(2) => w / 2.0,
                Some(1) => w,
                _ => 0.0,
            };
            f.w = w;
            nowrap = true;
        }
        if f.h < 1.0 {
            let inner = (f.w - 2.0 * pad).max(char_w);
            let n: usize = if nowrap { lines.len().max(1) } else { lines.iter().map(|l| ((l.chars().count() as f32 * char_w / inner).ceil() as usize).max(1)).sum::<usize>().max(1) };
            f.h = n as f32 * line_h + 2.0 * pad;
        }
        let name: String = t.plain.lines().next().unwrap_or("").chars().take(40).collect();
        let mut o = Object::new(format!("o{id}"), if name.trim().is_empty() { "Text".to_string() } else { name }, frame(&f), Kind::Text(tb));
        if nowrap {
            o.css = "white-space:nowrap;".into();
        }
        o
    }

    fn line(&mut self, id: u64, m: &Msg) -> Option<Object> {
        let shape = m.msg(1)?;
        let drawable = shape.msg(1)?;
        let geo = shapes::geometry(&drawable)?;
        let chain = shape.reference(2).map(|s| self.styles.chain(s)).unwrap_or_default();
        let mut look = self.styles.shape_look(&chain);
        look.fill = None;
        let outline = self.outline_of(&shape, &geo);
        let mut o = match outline {
            Outline::Path { d, bbox, flip, .. } => self.path_object(id, &d, bbox, flip, false, &look, &geo),
            _ => {
                warn(&mut self.report, "a connector line could not be read and was skipped");
                return None;
            }
        };
        o.name = "Line".into();
        // Line ends (arrow heads) are not drawn; say so once.
        if shape.has(4) || shape.has(5) {
            warn(&mut self.report, "arrow heads on lines and connectors are not drawn");
        }
        self.decorate(&mut o, &drawable, &geo);
        self.report.objects += 1;
        Some(o)
    }

    fn movie(&mut self, id: u64, m: &Msg) -> Option<Object> {
        let drawable = m.msg(1)?;
        let geo = shapes::geometry(&drawable)?;
        let data = m.msg(14).and_then(|d| d.u64(1))?;
        let poster = m.msg(15).and_then(|d| d.u64(1));
        let Some((src, _)) = self.asset(data, None) else {
            return Some(self.placeholder(id, "movie", Some(&drawable)));
        };
        let poster = poster.and_then(|p| self.asset(p, None)).map(|(p, _)| p);
        let audio = m.bool(9).unwrap_or(false) || kind_of(&src) == AssetKind::Audio;
        let media = Media {
            media: if audio { MediaKind::Audio } else { MediaKind::Video },
            src,
            poster,
            controls: true,
            autoplay: m.bool(8).unwrap_or(false),
            looping: matches!(m.u64(6), Some(1 | 2)),
            muted: false,
        };
        let mut o = Object::new(format!("o{id}"), "Movie", frame(&geo), Kind::Media(media));
        self.decorate(&mut o, &drawable, &geo);
        self.report.objects += 1;
        Some(o)
    }

    fn image(&mut self, id: u64, m: &Msg) -> Option<Object> {
        let drawable = m.msg(1)?;
        let geo = shapes::geometry(&drawable)?;
        let data = m.msg(11).and_then(|d| d.u64(1)).or_else(|| m.msg(13).and_then(|d| d.u64(1)))?;
        let preview = m.msg(12).and_then(|d| d.u64(1));
        let chain = m.reference(3).map(|s| self.styles.chain(s)).unwrap_or_default();
        let look = self.styles.shape_look(&chain);
        let Some((src, dims)) = self.asset(data, preview) else {
            return Some(self.placeholder(id, "picture", Some(&drawable)));
        };

        let mut img = ImageBox::new(src);
        let mut fr = frame(&geo);
        let mut radius = 0.0;
        if let Some(mask) = m.reference(5).and_then(|mid| self.doc.msg_of(mid, ty::TSD_MASK)) {
            if let (Some(md), Some((nw, nh))) = (mask.msg(1).as_ref().and_then(shapes::geometry), dims) {
                let (mw, mh) = (md.w.max(1.0), md.h.max(1.0));
                let (nw, nh) = (nw as f32, nh as f32);
                let (iw, ih) = (geo.w.max(1.0), geo.h.max(1.0));
                fr = Rect::new(geo.x + md.x, geo.y + md.y, mw, mh);
                let c = (mw / nw).max(mh / nh);
                let zx = iw / (nw * c);
                let zy = ih / (nh * c);
                img.fit = Fit::Cover;
                img.zoom = (zx + zy) / 2.0;
                if (zx - zy).abs() / zx.max(0.0001) > 0.03 {
                    warn(&mut self.report, "a cropped picture is stretched in the slide; its crop is approximate");
                }
                img.pan_x = iw / 2.0 - md.x - mw / 2.0;
                img.pan_y = ih / 2.0 - md.y - mh / 2.0;
                if let Some(src) = mask.msg(2) {
                    match shapes::outline(&src, mw, mh) {
                        Outline::Ellipse => radius = mw.min(mh) / 2.0,
                        Outline::RoundRect(r) => radius = r,
                        Outline::Rect => {}
                        _ => warn(&mut self.report, "a picture masked with a free-form shape was cropped to a rectangle"),
                    }
                }
            } else {
                img.fit = Fit::Fill;
            }
        } else {
            img.fit = Fit::Fill;
        }
        let mut o = Object::new(format!("o{id}"), "Image", fr, Kind::Image(img));
        o.appearance.radius = radius;
        self.apply_look(&mut o, &look);
        if o.alt.is_empty() {
            o.decorative = false;
        }
        self.decorate(&mut o, &drawable, &geo);
        self.report.objects += 1;
        Some(o)
    }
}

use super::proto::Msg;

fn frame(g: &Geo) -> Rect {
    Rect::new(g.x, g.y, g.w.max(1.0), g.h.max(1.0))
}

/// Keynote's template prompts ("Double-click to edit", "Slide Title", ...) are not content.
pub(super) fn is_prompt(plain: &str) -> bool {
    let p = plain.trim();
    p.is_empty() || ["Slide Title", "Slide Subtitle", "Presentation Title", "Presentation Subtitle", "Section Title", "Agenda Title", "Title", "Body Level One", "Double-click to edit", "Click to edit"].iter().any(|t| p.starts_with(t))
}

