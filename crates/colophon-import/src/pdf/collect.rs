//! A `hayro` [`Device`] that records what a page draws instead of painting it.
//!
//! Everything is recorded in book pixels (origin top-left, y down) because the interpreter is started with
//! the page's initial transform already composed with the importer's page placement.

use super::layout::{FontInfo, GlyphRec};
use super::raster::{ImageCtx, ImageRec, place_image};
use colophon_core::geom::{Color, Rect};
use hayro::hayro_interpret::font::{Glyph, GlyphRun, OutlineFontData};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_syntax::object::{Array, Dict, Name, ObjectIdentifier, Stream, String as PdfString};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_interpret::{BlendMode, CacheKey, ClipPath, Device, DrawMode, DrawProps, FillRule, Image, ImageDrawProps, Paint, SoftMask, StrokeProps};
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Rect as KRect, Shape, Stroke};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// Fonts seen so far (per worker); glyph records refer to them by index.
pub(crate) struct FontTable {
    pub fonts: Vec<FontInfo>,
    by_key: HashMap<u128, u32>,
    /// What the current page's font dictionaries say about each font (by hayro's font key).
    declared: HashMap<u128, FontInfo>,
}

impl FontTable {
    pub fn new() -> FontTable {
        FontTable { fonts: vec![FontInfo { css: "sans-serif".into(), bold: false, italic: false }], by_key: HashMap::new(), declared: HashMap::new() }
    }

    /// Reads the font dictionaries a page (and the forms it draws) can use.
    pub fn declare_page_fonts(&mut self, page: &Page<'_>) {
        self.declared.clear();
        let res = page.resources();
        let mut seen = HashSet::new();
        collect_fonts(&res.fonts, &res.x_objects, &mut self.declared, &mut seen, 0);
    }

    fn index(&mut self, key: u128, data: impl FnOnce() -> Option<OutlineFontData>) -> u32 {
        if let Some(&i) = self.by_key.get(&key) {
            return i;
        }
        // The dictionary knows every font type; the embedded font file only some.
        let info = self.declared.get(&key).cloned().or_else(|| data().map(|d| describe_font(&d))).unwrap_or_else(|| self.fonts[0].clone());
        let i = match self.fonts.iter().position(|f| *f == info) {
            Some(i) => i as u32,
            None => {
                self.fonts.push(info);
                (self.fonts.len() - 1) as u32
            }
        };
        self.by_key.insert(key, i);
        i
    }
}

fn collect_fonts(fonts: &Dict<'_>, xobjects: &Dict<'_>, out: &mut HashMap<u128, FontInfo>, seen: &mut HashSet<ObjectIdentifier>, depth: u8) {
    for name in fonts.keys() {
        if let Some(d) = fonts.get::<Dict<'_>>(name.as_ref()) {
            out.entry(d.cache_key()).or_insert_with(|| describe_dict(&d));
        }
    }
    if depth >= 3 {
        return;
    }
    for name in xobjects.keys() {
        let Some(form) = xobjects.get::<Stream<'_>>(name.as_ref()) else { continue };
        if let Some(id) = form.dict().obj_id()
            && !seen.insert(id)
        {
            continue;
        }
        if let Some(r) = form.dict().get::<Dict<'_>>(b"Resources") {
            let f = r.get::<Dict<'_>>(b"Font").unwrap_or_default();
            let x = r.get::<Dict<'_>>(b"XObject").unwrap_or_default();
            collect_fonts(&f, &x, out, seen, depth + 1);
        }
    }
}

/// Describes a font from its PDF dictionary (and descriptor).
fn describe_dict(d: &Dict<'_>) -> FontInfo {
    let name_of = |d: &Dict<'_>, key: &[u8]| d.get::<Name<'_>>(key).map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default();
    let base = name_of(d, b"BaseFont");
    let descendant = if name_of(d, b"Subtype") == "Type0" { d.get::<Array<'_>>(b"DescendantFonts").and_then(|a| a.iter::<Dict<'_>>().next()) } else { None };
    let descriptor = descendant.as_ref().unwrap_or(d).get::<Dict<'_>>(b"FontDescriptor");
    let flags = descriptor.as_ref().and_then(|x| x.get::<u32>(b"Flags"));
    let weight = descriptor.as_ref().and_then(|x| x.get::<f32>(b"FontWeight"));
    let angle = descriptor.as_ref().and_then(|x| x.get::<f32>(b"ItalicAngle"));
    let family = descriptor.as_ref().and_then(|x| x.get::<PdfString<'_>>(b"FontFamily")).map(|s| super::catalog::text_string(s.as_bytes()));
    style_info(&base, family.as_deref(), flags, weight, angle)
}

/// The CSS description of a font, from its name and descriptor values.
pub(crate) fn style_info(base_font: &str, family: Option<&str>, flags: Option<u32>, weight: Option<f32>, italic_angle: Option<f32>) -> FontInfo {
    let lower = base_font.to_ascii_lowercase();
    let flags = flags.unwrap_or(0);
    let bold = flags & 0x4_0000 != 0 || weight.is_some_and(|w| w >= 600.0) || ["bold", "black", "heavy", "semibold", "demi"].iter().any(|k| lower.contains(k));
    let italic = flags & 0x40 != 0 || italic_angle.is_some_and(|a| a != 0.0) || lower.contains("italic") || lower.contains("oblique");
    let mono = flags & 1 != 0 || ["courier", "mono", "consolas", "typewriter"].iter().any(|k| lower.contains(k));
    let serif = !mono && (flags & 2 != 0 || (["times", "georgia", "garamond", "palatino", "bookman", "century", "minion", "cambria", "serif"].iter().any(|k| lower.contains(k)) && !lower.contains("sans")));
    let generic = if mono {
        "monospace"
    } else if serif {
        "serif"
    } else {
        "sans-serif"
    };
    let family = family.map(str::trim).filter(|f| !f.is_empty()).map(|f| f.replace('\'', "")).unwrap_or_else(|| family_from_postscript(base_font));
    FontInfo { css: css_stack(&family, generic, lower.contains("condensed") || lower.contains("narrow")), bold, italic }
}

/// `'Family', fallback, generic`. Narrow faces fall back to Arial Narrow before the generic family, so a
/// condensed headline does not come out twice as wide in a reader that lacks the font.
fn css_stack(family: &str, generic: &str, narrow: bool) -> String {
    match (family.is_empty(), narrow) {
        (true, _) => generic.to_string(),
        (false, false) => format!("'{family}', {generic}"),
        (false, true) => format!("'{family}', 'Arial Narrow', {generic}"),
    }
}

/// `ABCDEF+AvenirNext-Bold` -> `Avenir Next`.
pub(crate) fn family_from_postscript(name: &str) -> String {
    let mut n = name.trim();
    if let Some((prefix, rest)) = n.split_once('+')
        && prefix.len() == 6
        && prefix.chars().all(|c| c.is_ascii_uppercase())
    {
        n = rest;
    }
    let n = n.split(['-', ',']).next().unwrap_or(n);
    let lower = n.to_ascii_lowercase();
    if lower.starts_with("foxit") {
        return match () {
            () if lower.contains("sans") => "Helvetica",
            () if lower.contains("serif") => "Times New Roman",
            () if lower.contains("fixed") => "Courier New",
            () if lower.contains("symbol") => "Symbol",
            () if lower.contains("dingbats") => "Zapf Dingbats",
            () => "",
        }
        .to_string();
    }
    let mut base = n.to_string();
    for suffix in ["PSMT", "MT", "PS"] {
        if base.len() > suffix.len() + 2 && base.ends_with(suffix) {
            base.truncate(base.len() - suffix.len());
            break;
        }
    }
    // Split CamelCase: `AvenirNext` -> `Avenir Next`, `DINCondensed` -> `DIN Condensed`.
    let chars: Vec<char> = base.replace('_', " ").chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_uppercase() && chars[i - 1] != ' ' {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || prev.is_ascii_digit() || (prev.is_uppercase() && next_lower) {
                out.push(' ');
            }
        }
        out.push(c);
    }
    out.trim().replace('\'', "")
}

fn describe_font(d: &OutlineFontData) -> FontInfo {
    let name = d.postscript_name.clone().unwrap_or_default();
    let mut info = style_info(&name, None, None, d.weight.map(|w| w as f32), None);
    info.italic |= d.is_italic;
    // Trust the font file's own flags over the name guess.
    let family = family_from_postscript(&name);
    let generic = if d.is_monospace {
        "monospace"
    } else if d.is_serif {
        "serif"
    } else {
        "sans-serif"
    };
    let lower = name.to_ascii_lowercase();
    info.css = css_stack(&family, generic, lower.contains("condensed") || lower.contains("narrow"));
    info
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ShapeGeom {
    Rect,
    Ellipse,
}

#[derive(Debug, Clone)]
pub(crate) struct ShapeRec {
    pub seq: u32,
    pub rect: Rect,
    pub geom: ShapeGeom,
    pub fill: Option<Color>,
    pub border: Option<(Color, f32)>,
    /// Corner radius in px (rounded rectangles).
    pub radius: f32,
    /// CSS `mix-blend-mode` for highlight-style shapes.
    pub blend: Option<&'static str>,
}

/// A vector path that has no editable equivalent (polygons, curves, diagonal lines). It is kept so it can be
/// drawn again, on its own, into a transparent picture.
#[derive(Debug, Clone)]
pub(crate) struct ComplexRec {
    pub seq: u32,
    pub bbox: Rect,
    /// In book px.
    pub path: BezPath,
    pub fill: Option<FillRule>,
    pub stroke: Option<Stroke>,
    pub color: Color,
    /// Gradients and tiling patterns cannot be redrawn this way.
    pub pattern: bool,
    pub clip: Option<KRect>,
}

pub(crate) struct Collector<'c> {
    /// Book page size in px, to throw away what is off the page.
    page: (f32, f32),
    fonts: &'c mut FontTable,
    images: Option<&'c ImageCtx<'c>>,
    pub glyphs: Vec<GlyphRec>,
    pub shapes: Vec<ShapeRec>,
    pub pictures: Vec<ImageRec>,
    pub complex: Vec<ComplexRec>,
    /// Glyphs with no Unicode value (symbol fonts without a ToUnicode map).
    pub no_unicode: usize,
    /// Images that could not be extracted, with the reason.
    pub image_failures: Vec<String>,
    seq: u32,
    seen: HashSet<u64>,
    clips: Vec<Option<KRect>>,
    /// Product of the opacities of the open transparency groups.
    opacity: Vec<f32>,
    last_fill: Option<(usize, KRect, u32)>,
}

fn color_of(paint: &Paint<'_>) -> Color {
    match paint {
        Paint::Color(c) => {
            let [r, g, b, a] = c.to_rgba().to_rgba8();
            Color::rgba(r, g, b, a)
        }
        Paint::Pattern(_) => Color::BLACK,
    }
}

fn is_pattern(paint: &Paint<'_>) -> bool {
    matches!(paint, Paint::Pattern(_))
}

fn blend_css(b: BlendMode) -> Option<&'static str> {
    Some(match b {
        BlendMode::Normal => return None,
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    })
}

fn to_rect(r: KRect) -> Rect {
    Rect::new(r.x0 as f32, r.y0 as f32, r.width() as f32, r.height() as f32)
}

fn near(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

/// The scale a transform applies to line widths.
fn line_scale(t: &Affine) -> f64 {
    t.determinant().abs().sqrt()
}

fn axis_aligned(t: &Affine) -> bool {
    let c = t.as_coeffs();
    (near(c[1], 0.0, 1e-6) && near(c[2], 0.0, 1e-6)) || (near(c[0], 0.0, 1e-6) && near(c[3], 0.0, 1e-6))
}

impl<'c> Collector<'c> {
    pub fn new(page: (f32, f32), fonts: &'c mut FontTable, images: Option<&'c ImageCtx<'c>>) -> Collector<'c> {
        Collector { page, fonts, images, glyphs: vec![], shapes: vec![], pictures: vec![], complex: vec![], no_unicode: 0, image_failures: vec![], seq: 0, seen: HashSet::new(), clips: vec![], opacity: vec![], last_fill: None }
    }

    fn next_seq(&mut self) -> u32 {
        self.seq += 1;
        self.seq
    }

    fn group_opacity(&self) -> f32 {
        self.opacity.iter().product::<f32>().clamp(0.0, 1.0)
    }

    fn clip(&self) -> Option<KRect> {
        self.clips.iter().flatten().copied().reduce(|a, b| a.intersect(b))
    }

    fn on_page(&self, r: KRect) -> bool {
        r.x1 > 0.0 && r.y1 > 0.0 && r.x0 < f64::from(self.page.0) && r.y0 < f64::from(self.page.1)
    }

    fn with_opacity(&self, mut c: Color) -> Color {
        let g = self.group_opacity();
        if g < 1.0 {
            c.a = (f32::from(c.a) * g).round() as u8;
        }
        c
    }

    fn add_complex(&mut self, path: BezPath, bbox: KRect, mode: &DrawMode, props: &DrawProps<'_>) {
        let seq = self.next_seq();
        let clip = self.clip();
        let visible = match clip {
            Some(c) => bbox.intersect(c),
            None => bbox,
        };
        if visible.width() < 0.0 || visible.height() < 0.0 || !self.on_page(visible) || !bbox.width().is_finite() || !bbox.height().is_finite() {
            return;
        }
        let scale = line_scale(&props.transform);
        let stroke_of = |sp: &StrokeProps| Stroke {
            width: (f64::from(sp.line_width) * scale).max(0.5),
            join: sp.line_join,
            miter_limit: f64::from(sp.miter_limit),
            start_cap: sp.line_cap,
            end_cap: sp.line_cap,
            dash_pattern: sp.dash_array.iter().map(|d| f64::from(*d) * scale).collect(),
            dash_offset: f64::from(sp.dash_offset) * scale,
        };
        let (fill, stroke) = match mode {
            DrawMode::Fill(r) => (Some(*r), None),
            DrawMode::Stroke(sp) => (None, Some(stroke_of(sp))),
            DrawMode::FillAndStroke(r, sp) => (Some(*r), Some(stroke_of(sp))),
            DrawMode::Invisible => return,
        };
        let color = self.with_opacity(color_of(&props.paint));
        self.complex.push(ComplexRec { seq, bbox: to_rect(visible), path, fill, stroke, color, pattern: is_pattern(&props.paint), clip });
    }

    fn add_rect_shape(&mut self, r: KRect, fill: Option<Color>, border: Option<(Color, f32)>, geom: ShapeGeom, blend: BlendMode) {
        self.add_shape(r, fill, border, geom, 0.0, blend);
    }

    fn add_shape(&mut self, r: KRect, fill: Option<Color>, border: Option<(Color, f32)>, geom: ShapeGeom, radius: f32, blend: BlendMode) {
        let r = match self.clip() {
            Some(c) if geom == ShapeGeom::Rect => r.intersect(c),
            _ => r,
        };
        if !self.on_page(r) || r.width() < 0.0 || r.height() < 0.0 {
            return;
        }
        let seq = self.next_seq();
        let fill = fill.map(|c| self.with_opacity(c)).filter(|c| c.a > 0);
        let border = border.map(|(c, w)| (self.with_opacity(c), w)).filter(|(c, _)| c.a > 0);
        if fill.is_none() && border.is_none() {
            return;
        }
        self.shapes.push(ShapeRec { seq, rect: to_rect(r), geom, fill, border, radius, blend: blend_css(blend) });
        if border.is_none() {
            self.last_fill = Some((self.shapes.len() - 1, r, self.seq));
        }
    }

    /// Records a stroked rectangle, merging it into the fill that was just drawn with the same geometry.
    fn stroke_rect(&mut self, r: KRect, color: Color, width: f32, blend: BlendMode) {
        if let Some((i, last, seq)) = self.last_fill
            && seq == self.seq
            && near(last.x0, r.x0, 0.05)
            && near(last.y0, r.y0, 0.05)
            && near(last.x1, r.x1, 0.05)
            && near(last.y1, r.y1, 0.05)
            && self.shapes[i].border.is_none()
        {
            let c = self.with_opacity(color);
            self.shapes[i].border = Some((c, width));
            self.last_fill = None;
            return;
        }
        // Stroke width is centered on the edge; CSS draws the border inside the box.
        let grown = r.inflate(f64::from(width) / 2.0, f64::from(width) / 2.0);
        self.add_rect_shape(grown, None, Some((color, width)), ShapeGeom::Rect, blend);
    }

    fn glyph(&mut self, g: &hayro::hayro_interpret::font::PositionedGlyph<'_>, props: &DrawProps<'_>, invisible: bool, color: Color) {
        let unicode = match g.as_unicode() {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(s)) => s,
            None => {
                self.no_unicode += 1;
                return;
            }
        };
        let t = props.transform * g.transform();
        let o = t * Point::ZERO;
        let ux = t * Point::new(1000.0, 0.0) - o;
        let uy = t * Point::new(0.0, 1000.0) - o;
        let size = (uy.hypot() / 1000.0 * 1000.0) as f32;
        if !size.is_finite() || size < 0.5 || size > 2000.0 {
            return;
        }
        let m = f64::from(size);
        let off_page = o.x < -m || o.y < -m || o.x > f64::from(self.page.0) + m || o.y > f64::from(self.page.1) + m;
        if off_page {
            return;
        }
        if let Some(c) = self.clip()
            && (o.x < c.x0 - 0.5 * m || o.x > c.x1 + 0.5 * m || o.y < c.y0 - 1.2 * m || o.y > c.y1 + 0.5 * m)
        {
            return;
        }
        let angle = ux.y.atan2(ux.x).to_degrees() as f32;
        let (adv, font) = match &**g {
            Glyph::Outline(og) => {
                let adv = og.advance_width().map(|a| a / 1000.0 * ux.hypot() as f32);
                let font = self.fonts.index(og.font_cache_key(), || og.font_data());
                (adv, font)
            }
            Glyph::Type3(_) => (None, 0),
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&unicode, (o.x * 2.0).round() as i64, (o.y * 2.0).round() as i64).hash(&mut h);
        if !self.seen.insert(h.finish()) {
            // The same character drawn twice in the same place (faux bold, drop shadow).
            return;
        }
        let seq = self.next_seq();
        let color = self.with_opacity(color);
        self.glyphs.push(GlyphRec { ch: unicode, x: o.x as f32, y: o.y as f32, angle, size, adv, font, color, invisible, seq });
    }

    fn path_points(path: &BezPath, t: &Affine) -> Vec<Vec<Point>> {
        // Subpaths as polylines of their anchor points; `None` entries are curves (see `is_ellipse`).
        let mut subs: Vec<Vec<Point>> = vec![];
        for el in path.elements() {
            match el {
                PathEl::MoveTo(p) => subs.push(vec![*t * *p]),
                PathEl::LineTo(p) => {
                    if let Some(s) = subs.last_mut() {
                        s.push(*t * *p);
                    }
                }
                PathEl::ClosePath => {
                    if let Some(s) = subs.last_mut()
                        && let Some(first) = s.first().copied()
                        && s.len() > 1
                        && s.last().is_some_and(|l| (l.x - first.x).hypot(l.y - first.y) > 1e-6)
                    {
                        s.push(first);
                    }
                }
                _ => {}
            }
        }
        subs
    }

    /// A rectangle whose four corners are quarter circles: returns its box and corner radius.
    fn rounded_rect(path: &BezPath, t: &Affine) -> Option<(KRect, f64)> {
        if !axis_aligned(t) {
            return None;
        }
        let els = path.elements();
        let curves = els.iter().filter(|e| matches!(e, PathEl::CurveTo(..))).count();
        let lines = els.iter().filter(|e| matches!(e, PathEl::LineTo(..))).count();
        if curves != 4 || !(3..=4).contains(&lines) || els.iter().any(|e| matches!(e, PathEl::QuadTo(..))) {
            return None;
        }
        let bb = (*t * path.clone()).bounding_box();
        if bb.width() < 1.0 || bb.height() < 1.0 {
            return None;
        }
        let tol = 0.02 * bb.width().min(bb.height()).max(1.0);
        let mut prev = None;
        let mut radii = vec![];
        for el in els {
            match el {
                PathEl::MoveTo(p) => prev = Some(*t * *p),
                PathEl::LineTo(p) => {
                    let p = *t * *p;
                    let q = prev?;
                    // Every straight edge runs along an axis.
                    if !(near(p.x, q.x, tol) || near(p.y, q.y, tol)) {
                        return None;
                    }
                    prev = Some(p);
                }
                PathEl::CurveTo(_, _, p) => {
                    let p = *t * *p;
                    let q = prev?;
                    let (dx, dy) = ((p.x - q.x).abs(), (p.y - q.y).abs());
                    if !near(dx, dy, 0.15 * dx.max(dy).max(1.0)) {
                        return None;
                    }
                    radii.push((dx + dy) / 2.0);
                    prev = Some(p);
                }
                _ => {}
            }
        }
        let r = radii.iter().copied().fold(0.0, f64::max);
        let r_min = radii.iter().copied().fold(f64::MAX, f64::min);
        if r < 0.5 || r - r_min > 0.2 * r + tol || r > bb.width().min(bb.height()) / 2.0 + tol {
            return None;
        }
        Some((bb, r))
    }

    /// A path of four Bezier curves between the mid-points of its bounding box is an ellipse.
    fn is_ellipse(path: &BezPath, t: &Affine) -> Option<KRect> {
        let els = path.elements();
        let curves = els.iter().filter(|e| matches!(e, PathEl::CurveTo(..))).count();
        let lines = els.iter().filter(|e| matches!(e, PathEl::LineTo(..) | PathEl::QuadTo(..))).count();
        if curves != 4 || lines != 0 || !axis_aligned(t) {
            return None;
        }
        let bb = (*t * path.clone()).bounding_box();
        if bb.width() < 0.5 || bb.height() < 0.5 {
            return None;
        }
        let (cx, cy) = ((bb.x0 + bb.x1) / 2.0, (bb.y0 + bb.y1) / 2.0);
        let tol = 0.03 * bb.width().max(bb.height());
        for el in els {
            if let PathEl::CurveTo(_, _, p) = el {
                let p = *t * *p;
                let on_x = near(p.x, bb.x0, tol) || near(p.x, bb.x1, tol);
                let on_y = near(p.y, bb.y0, tol) || near(p.y, bb.y1, tol);
                let mid_x = near(p.x, cx, tol);
                let mid_y = near(p.y, cy, tol);
                if !((on_x && mid_y) || (on_y && mid_x)) {
                    return None;
                }
            }
        }
        Some(bb)
    }
}

impl<'a> Device<'a> for Collector<'_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        if matches!(mode, DrawMode::Invisible) {
            return;
        }
        let paint_color = color_of(&props.paint);
        let pattern = is_pattern(&props.paint);
        let t = props.transform;
        let blend = props.blend_mode;

        // Ellipses.
        if let Some(bb) = (!pattern).then(|| Self::is_ellipse(path, &t)).flatten() {
            match mode {
                DrawMode::Fill(_) | DrawMode::FillAndStroke(..) => self.add_rect_shape(bb, Some(paint_color), None, ShapeGeom::Ellipse, blend),
                DrawMode::Stroke(sp) => {
                    let w = (f64::from(sp.line_width) * line_scale(&t)).max(0.5) as f32;
                    self.add_rect_shape(bb.inflate(f64::from(w) / 2.0, f64::from(w) / 2.0), None, Some((paint_color, w)), ShapeGeom::Ellipse, blend);
                }
                DrawMode::Invisible => {}
            }
            return;
        }

        // Rounded rectangles.
        if let Some((bb, r)) = (!pattern).then(|| Self::rounded_rect(path, &t)).flatten() {
            match mode {
                DrawMode::Fill(_) | DrawMode::FillAndStroke(..) => {
                    self.add_shape(bb, Some(paint_color), None, ShapeGeom::Rect, r as f32, blend);
                    return;
                }
                DrawMode::Stroke(sp) => {
                    let w = (f64::from(sp.line_width) * line_scale(&t)).max(0.5);
                    self.add_shape(bb.inflate(w / 2.0, w / 2.0), None, Some((paint_color, w as f32)), ShapeGeom::Rect, (r + w / 2.0) as f32, blend);
                    return;
                }
                DrawMode::Invisible => {}
            }
        }

        let subs = Self::path_points(path, &t);
        let has_curves = path.elements().iter().any(|e| matches!(e, PathEl::CurveTo(..) | PathEl::QuadTo(..)));
        // Straight horizontal or vertical stroke -> a thin rectangle.
        if let (DrawMode::Stroke(sp), false, false) = (mode, has_curves, pattern)
            && subs.len() == 1
            && subs[0].len() == 2
        {
            let (a, b) = (subs[0][0], subs[0][1]);
            let w = (f64::from(sp.line_width) * line_scale(&t)).max(0.5);
            let rect = if near(a.y, b.y, 0.01) {
                Some(KRect::new(a.x.min(b.x), a.y - w / 2.0, a.x.max(b.x), a.y + w / 2.0))
            } else if near(a.x, b.x, 0.01) {
                Some(KRect::new(a.x - w / 2.0, a.y.min(b.y), a.x + w / 2.0, a.y.max(b.y)))
            } else {
                None
            };
            if let Some(r) = rect {
                // PDF writers draw an empty fill as a hairline of width 0.001; that is not a rule.
                if sp.line_width > 0.002 {
                    self.add_rect_shape(r, Some(paint_color), None, ShapeGeom::Rect, blend);
                }
                return;
            }
        }
        // Closed axis-aligned rectangles written as line segments.
        if !has_curves && !pattern && subs.len() == 1 && axis_aligned(&t) {
            let s = &subs[0];
            let closed = s.len() == 5 && (s[0].x - s[4].x).abs() < 1e-6 && (s[0].y - s[4].y).abs() < 1e-6;
            if closed {
                let alternating = (0..4).all(|i| {
                    let same_x = near(s[i].x, s[i + 1].x, 0.01);
                    let same_y = near(s[i].y, s[i + 1].y, 0.01);
                    same_x != same_y
                });
                if alternating {
                    let bb = (t * path.clone()).bounding_box();
                    match mode {
                        DrawMode::Fill(_) | DrawMode::FillAndStroke(..) => self.add_rect_shape(bb, Some(paint_color), None, ShapeGeom::Rect, blend),
                        DrawMode::Stroke(sp) => {
                            let w = (f64::from(sp.line_width) * line_scale(&t)).max(0.5) as f32;
                            self.stroke_rect(bb, paint_color, w, blend);
                        }
                        DrawMode::Invisible => {}
                    }
                    return;
                }
            }
        }
        // Anything else cannot be edited: keep it to be drawn into a picture.
        let dev = t * path.clone();
        let bb = dev.bounding_box();
        if bb.width().is_finite() && bb.height().is_finite() && (bb.width() > 0.5 || bb.height() > 0.5) {
            self.add_complex(dev, bb, mode, &props);
        }
    }

    fn draw_rect(&mut self, rect: &KRect, props: DrawProps<'a>, mode: &DrawMode) {
        if matches!(mode, DrawMode::Invisible) {
            return;
        }
        if !axis_aligned(&props.transform) || is_pattern(&props.paint) {
            let dev = props.transform * rect.to_path(0.1);
            let bb = dev.bounding_box();
            self.add_complex(dev, bb, mode, &props);
            return;
        }
        let bb = (props.transform * rect.to_path(0.1)).bounding_box();
        let color = color_of(&props.paint);
        match mode {
            DrawMode::Fill(_) | DrawMode::FillAndStroke(..) => self.add_rect_shape(bb, Some(color), None, ShapeGeom::Rect, props.blend_mode),
            DrawMode::Stroke(sp) => {
                let w = (f64::from(sp.line_width) * line_scale(&props.transform)).max(0.5) as f32;
                self.stroke_rect(bb, color, w, props.blend_mode);
            }
            DrawMode::Invisible => {}
        }
    }

    fn push_clip_path(&mut self, clip_path: &ClipPath) {
        let bb = clip_path.path.bounding_box();
        let is_rect = clip_path.path.elements().iter().all(|e| matches!(e, PathEl::MoveTo(_) | PathEl::LineTo(_) | PathEl::ClosePath)) && {
            let area: f64 = clip_path.path.area().abs();
            near(area, bb.area(), 0.02 * bb.area().max(1.0))
        };
        self.clips.push(is_rect.then_some(bb));
    }

    fn push_clip_rect(&mut self, rect: &KRect) {
        self.clips.push(Some(*rect));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn push_transparency_group(&mut self, opacity: f32, _mask: Option<SoftMask<'a>>, _blend: BlendMode) {
        self.opacity.push(opacity);
    }

    fn pop_transparency_group(&mut self) {
        self.opacity.pop();
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let invisible = matches!(mode, DrawMode::Invisible);
        let color = color_of(&props.paint);
        for g in run.glyphs() {
            self.glyph(g, &props, invisible, color);
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let Some(ctx) = self.images else { return };
        let seq = self.next_seq();
        match place_image(ctx, &image, props.transform, self.clip(), seq, self.group_opacity()) {
            Ok(Some(rec)) => {
                if self.on_page(KRect::new(f64::from(rec.frame.x), f64::from(rec.frame.y), f64::from(rec.frame.right()), f64::from(rec.frame.bottom()))) {
                    self.pictures.push(rec);
                }
            }
            Ok(None) => {}
            Err(why) => self.image_failures.push(why),
        }
        let _ = image.cache_key();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postscript_names_become_family_names() {
        assert_eq!(family_from_postscript("AvenirNext-Bold"), "Avenir Next");
        assert_eq!(family_from_postscript("DINCondensed-Bold"), "DIN Condensed");
        assert_eq!(family_from_postscript("ABCDEF+TimesNewRomanPSMT"), "Times New Roman");
        assert_eq!(family_from_postscript("ArialMT"), "Arial");
        assert_eq!(family_from_postscript("Arial-BoldMT"), "Arial");
        assert_eq!(family_from_postscript("HelveticaNeue"), "Helvetica Neue");
        assert_eq!(family_from_postscript("Calibri,Bold"), "Calibri");
        assert_eq!(family_from_postscript("FoxitSansBold"), "Helvetica");
        assert_eq!(family_from_postscript("FoxitSerifItalic"), "Times New Roman");
        assert_eq!(family_from_postscript("Helvetica"), "Helvetica");
        assert_eq!(family_from_postscript(""), "");
        assert!(!family_from_postscript("O'Brien-Regular").contains('\''));
    }

    #[test]
    fn font_dictionaries_become_css() {
        let f = style_info("ABCDEF+AvenirNext-DemiBold", None, Some(0x20), None, None);
        assert_eq!(f.css, "'Avenir Next', sans-serif");
        assert!(f.bold && !f.italic);
        let f = style_info("Times-Italic", None, None, None, None);
        assert_eq!(f.css, "'Times', serif");
        assert!(f.italic && !f.bold);
        // Descriptor flags: fixed pitch, force bold; a declared family beats the name.
        let f = style_info("XYZ", Some("Fira Code"), Some(1 | 0x4_0000), None, None);
        assert_eq!(f.css, "'Fira Code', monospace");
        assert!(f.bold);
        let f = style_info("DINCondensed-Bold", None, None, Some(700.0), None);
        assert_eq!(f.css, "'DIN Condensed', 'Arial Narrow', sans-serif");
        assert!(f.bold);
        assert_eq!(style_info("", None, None, None, None).css, "sans-serif");
    }

    #[test]
    fn blend_modes_map_to_css() {
        assert_eq!(blend_css(BlendMode::Normal), None);
        assert_eq!(blend_css(BlendMode::Multiply), Some("multiply"));
    }
}
