//! DrawingML colours, fills and lines, and the theme they refer to.

use super::xml::{attr, attr_f64, child, children, first_element, name, val};
use colophon_core::geom::Color;
use roxmltree::{Document, Node};
use std::collections::HashMap;

// ---------------------------------------------------------------------------------------
// Theme and colour map
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Theme {
    /// `dk1`, `lt1`, `accent1`, `hlink`, ... -> sRGB.
    pub colors: HashMap<String, (u8, u8, u8)>,
    pub major: String,
    pub minor: String,
    pub fills: Vec<Fill>,
    pub lines: Vec<LineSpec>,
    pub bg_fills: Vec<Fill>,
}

impl Theme {
    pub fn parse(xml: &str) -> Theme {
        let mut t = Theme::default();
        let Ok(doc) = Document::parse(xml) else { return t.with_defaults() };
        let root = doc.root_element();
        let elements = child(root, "themeElements");
        if let Some(cs) = elements.and_then(|e| child(e, "clrScheme")) {
            for c in cs.children().filter(|c| c.is_element()) {
                let rgb = first_element(c).and_then(|v| match name(v) {
                    "srgbClr" => attr(v, "val").and_then(parse_hex),
                    "sysClr" => attr(v, "lastClr").and_then(parse_hex).or_else(|| match attr(v, "val") {
                        Some("window") => Some((255, 255, 255)),
                        _ => Some((0, 0, 0)),
                    }),
                    _ => None,
                });
                if let Some(rgb) = rgb {
                    t.colors.insert(name(c).to_string(), rgb);
                }
            }
        }
        if let Some(fs) = elements.and_then(|e| child(e, "fontScheme")) {
            let face = |which: &str| child(fs, which).and_then(|f| child(f, "latin")).and_then(|l| attr(l, "typeface")).unwrap_or("").to_string();
            t.major = face("majorFont");
            t.minor = face("minorFont");
        }
        if let Some(fm) = elements.and_then(|e| child(e, "fmtScheme")) {
            if let Some(l) = child(fm, "fillStyleLst") {
                t.fills = l.children().filter(|c| c.is_element()).map(|c| Fill::parse_node(c).unwrap_or(Fill::None)).collect();
            }
            if let Some(l) = child(fm, "bgFillStyleLst") {
                t.bg_fills = l.children().filter(|c| c.is_element()).map(|c| Fill::parse_node(c).unwrap_or(Fill::None)).collect();
            }
            if let Some(l) = child(fm, "lnStyleLst") {
                t.lines = children(l, "ln").map(LineSpec::parse).collect();
            }
        }
        t.with_defaults()
    }

    fn with_defaults(mut self) -> Theme {
        let defaults = [
            ("dk1", (0, 0, 0)),
            ("lt1", (255, 255, 255)),
            ("dk2", (68, 84, 106)),
            ("lt2", (231, 230, 230)),
            ("accent1", (68, 114, 196)),
            ("accent2", (237, 125, 49)),
            ("accent3", (165, 165, 165)),
            ("accent4", (255, 192, 0)),
            ("accent5", (91, 155, 213)),
            ("accent6", (112, 173, 71)),
            ("hlink", (5, 99, 193)),
            ("folHlink", (149, 79, 114)),
        ];
        for (k, v) in defaults {
            self.colors.entry(k.to_string()).or_insert(v);
        }
        self
    }

    /// `+mj-lt` / `+mn-lt` and plain names to a font family; `None` for symbol/empty faces.
    pub fn font(&self, face: &str) -> Option<String> {
        let f = match face.trim() {
            "+mj-lt" | "+mj-ea" | "+mj-cs" => self.major.as_str(),
            "+mn-lt" | "+mn-ea" | "+mn-cs" => self.minor.as_str(),
            other => other,
        };
        (!f.is_empty()).then(|| f.to_string())
    }
}

/// `bg1 -> lt1`, `tx1 -> dk1`, ... (the slide master's `clrMap`, possibly overridden).
#[derive(Debug, Clone)]
pub struct ClrMap(HashMap<String, String>);

impl Default for ClrMap {
    fn default() -> Self {
        let pairs = [("bg1", "lt1"), ("tx1", "dk1"), ("bg2", "lt2"), ("tx2", "dk2")];
        ClrMap(pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect())
    }
}

impl ClrMap {
    /// Reads the attributes of a `clrMap` / `overrideClrMapping` element over `self`.
    pub fn overlay(&mut self, n: Node) {
        for a in n.attributes() {
            self.0.insert(a.name().to_string(), a.value().to_string());
        }
    }

    fn map<'a>(&'a self, scheme: &'a str) -> &'a str {
        self.0.get(scheme).map(String::as_str).unwrap_or(scheme)
    }
}

/// What a colour reference needs to become an sRGB value.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub theme: &'a Theme,
    pub map: &'a ClrMap,
}

// ---------------------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------------------

pub fn parse_hex(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    Some((b(0)?, b(2)?, b(4)?))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Base {
    Rgb(u8, u8, u8),
    Scheme(String),
    /// `phClr`: the colour supplied by the style reference that uses this fill or line.
    Placeholder,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColorSpec {
    pub base: Base,
    /// Transforms in document order (`lumMod`, `alpha`, `tint`, ...), values as written.
    pub ops: Vec<(String, f64)>,
}

fn preset_color(n: &str) -> (u8, u8, u8) {
    match n {
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "gray" | "grey" => (128, 128, 128),
        "dkGray" | "darkGray" => (169, 169, 169),
        "ltGray" | "lightGray" => (211, 211, 211),
        "orange" => (255, 165, 0),
        "purple" => (128, 0, 128),
        "brown" => (165, 42, 42),
        "pink" => (255, 192, 203),
        "navy" | "darkBlue" | "dkBlue" => (0, 0, 128),
        "darkGreen" | "dkGreen" => (0, 100, 0),
        "darkRed" | "dkRed" => (139, 0, 0),
        "lime" => (0, 255, 0),
        "teal" => (0, 128, 128),
        "silver" => (192, 192, 192),
        "gold" => (255, 215, 0),
        _ => (0, 0, 0),
    }
}

impl ColorSpec {
    /// `n` is the colour element itself (`srgbClr`, `schemeClr`, ...).
    pub fn parse(n: Node) -> Option<ColorSpec> {
        let base = match name(n) {
            "srgbClr" => {
                let (r, g, b) = parse_hex(attr(n, "val")?)?;
                Base::Rgb(r, g, b)
            }
            "schemeClr" => {
                let v = attr(n, "val")?;
                if v == "phClr" { Base::Placeholder } else { Base::Scheme(v.to_string()) }
            }
            "sysClr" => {
                let (r, g, b) = attr(n, "lastClr").and_then(parse_hex).unwrap_or(match attr(n, "val") {
                    Some("window") => (255, 255, 255),
                    _ => (0, 0, 0),
                });
                Base::Rgb(r, g, b)
            }
            "prstClr" => {
                let (r, g, b) = preset_color(attr(n, "val").unwrap_or("black"));
                Base::Rgb(r, g, b)
            }
            "scrgbClr" => {
                let pct = |k: &str| (attr_f64(n, k).unwrap_or(0.0) / 100000.0).clamp(0.0, 1.0);
                Base::Rgb((pct("r") * 255.0).round() as u8, (pct("g") * 255.0).round() as u8, (pct("b") * 255.0).round() as u8)
            }
            "hslClr" => {
                let h = attr_f64(n, "hue").unwrap_or(0.0) / 60000.0;
                let s = attr_f64(n, "sat").unwrap_or(0.0) / 100000.0;
                let l = attr_f64(n, "lum").unwrap_or(0.0) / 100000.0;
                let (r, g, b) = hsl_to_rgb(h, s, l);
                Base::Rgb(r, g, b)
            }
            _ => return None,
        };
        let ops = n.children().filter(|c| c.is_element()).map(|c| (name(c).to_string(), val(c).unwrap_or(0.0))).collect();
        Some(ColorSpec { base, ops })
    }

    /// The colour inside a `solidFill`-like parent.
    pub fn in_parent(p: Node) -> Option<ColorSpec> {
        p.children().filter(|c| c.is_element()).find_map(ColorSpec::parse)
    }

    pub fn resolve(&self, env: Env, ph: Option<Color>) -> Color {
        let (mut r, mut g, mut b, mut a) = match &self.base {
            Base::Rgb(r, g, b) => (*r, *g, *b, 255u8),
            Base::Scheme(s) => {
                let key = env.map.map(s);
                let (r, g, b) = env.theme.colors.get(key).or_else(|| env.theme.colors.get(s.as_str())).copied().unwrap_or((0, 0, 0));
                (r, g, b, 255)
            }
            Base::Placeholder => ph.map_or((0, 0, 0, 255), |c| (c.r, c.g, c.b, c.a)),
        };
        let mut alpha = f64::from(a) / 255.0;
        for (op, v) in &self.ops {
            let f = v / 100000.0;
            match op.as_str() {
                "alpha" => alpha = f,
                "alphaMod" => alpha *= f,
                "alphaOff" => alpha += f,
                "hue" | "hueMod" | "hueOff" | "sat" | "satMod" | "satOff" | "lum" | "lumMod" | "lumOff" => {
                    let (mut h, mut s, mut l) = rgb_to_hsl(r, g, b);
                    match op.as_str() {
                        "hue" => h = v / 60000.0,
                        "hueMod" => h *= f,
                        "hueOff" => h += v / 60000.0,
                        "sat" => s = f,
                        "satMod" => s *= f,
                        "satOff" => s += f,
                        "lum" => l = f,
                        "lumMod" => l *= f,
                        _ => l += f,
                    }
                    (r, g, b) = hsl_to_rgb(h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
                }
                "tint" => (r, g, b) = blend_linear((r, g, b), (255, 255, 255), 1.0 - f),
                "shade" => (r, g, b) = blend_linear((r, g, b), (0, 0, 0), 1.0 - f),
                "comp" => {
                    let (h, s, l) = rgb_to_hsl(r, g, b);
                    (r, g, b) = hsl_to_rgb((h + 180.0).rem_euclid(360.0), s, l);
                }
                "inv" => (r, g, b) = (255 - r, 255 - g, 255 - b),
                "gray" => {
                    let y = (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)).round() as u8;
                    (r, g, b) = (y, y, y);
                }
                _ => {}
            }
        }
        a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        Color::rgba(r, g, b, a)
    }
}

/// Mixes `c` towards `to` by `t` in linear light (what PowerPoint's tint and shade do).
fn blend_linear(c: (u8, u8, u8), to: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    let lin = |v: u8| (f64::from(v) / 255.0).powf(2.2);
    let enc = |v: f64| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    let mix = |a: u8, b: u8| enc(lin(a) * (1.0 - t) + lin(b) * t);
    (mix(c.0, to.0), mix(c.1, to.1), mix(c.2, to.2))
}

pub fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (r, g, b) = (f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if (max - r).abs() < f64::EPSILON {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < f64::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

pub fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    if s <= 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let h = h / 360.0;
    let enc = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    (enc(hue(h + 1.0 / 3.0)), enc(hue(h)), enc(hue(h - 1.0 / 3.0)))
}

// ---------------------------------------------------------------------------------------
// Fills and lines
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Grad {
    pub stops: Vec<(f64, ColorSpec)>,
    /// Direction in degrees (0 = left to right, clockwise); `None` for a path (radial) gradient.
    pub angle: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlipFill {
    pub rid: String,
    /// Crop as fractions of the picture: left, top, right, bottom (may be negative).
    pub crop: [f64; 4],
    pub tile: bool,
    pub alpha: Option<f64>,
    /// The SVG version of the picture (`asvg:svgBlip`), when the file has one.
    pub svg_rid: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    None,
    Solid(ColorSpec),
    Grad(Grad),
    Blip(BlipFill),
    /// Pattern fill, approximated by its foreground colour.
    Patt(ColorSpec),
}

impl Fill {
    /// The fill among the children of `p` (`spPr`, `bgPr`, `tcPr`, ...); `None` when there is none.
    pub fn parse_in(p: Node) -> Option<Fill> {
        p.children().filter(|c| c.is_element()).find_map(Fill::parse_node)
    }

    /// `n` is a `noFill` / `solidFill` / `gradFill` / `blipFill` / `pattFill` element.
    pub fn parse_node(n: Node) -> Option<Fill> {
        match name(n) {
            "noFill" => Some(Fill::None),
            "solidFill" => Some(ColorSpec::in_parent(n).map_or(Fill::None, Fill::Solid)),
            "gradFill" => {
                let stops: Vec<(f64, ColorSpec)> = child(n, "gsLst")
                    .map(|l| children(l, "gs").filter_map(|g| Some((attr_f64(g, "pos").unwrap_or(0.0) / 100000.0, ColorSpec::in_parent(g)?))).collect())
                    .unwrap_or_default();
                if stops.is_empty() {
                    return Some(Fill::None);
                }
                let angle = match child(n, "lin") {
                    Some(l) => Some(attr_f64(l, "ang").unwrap_or(0.0) / 60000.0),
                    None if child(n, "path").is_some() => None,
                    None => Some(90.0),
                };
                Some(Fill::Grad(Grad { stops, angle }))
            }
            "blipFill" => {
                let blip = child(n, "blip")?;
                let rid = attr(blip, "embed").or_else(|| attr(blip, "link"))?.to_string();
                let svg_rid = child(blip, "extLst").and_then(|l| l.descendants().find(|d| d.is_element() && name(*d) == "svgBlip")).and_then(|s| attr(s, "embed")).map(String::from);
                let crop = child(n, "srcRect").map_or([0.0; 4], |r| {
                    let f = |k: &str| attr_f64(r, k).unwrap_or(0.0) / 100000.0;
                    [f("l"), f("t"), f("r"), f("b")]
                });
                let alpha = child(blip, "alphaModFix").and_then(|a| attr_f64(a, "amt")).map(|v| v / 100000.0);
                Some(Fill::Blip(BlipFill { rid, crop, tile: child(n, "tile").is_some(), alpha, svg_rid }))
            }
            "pattFill" => Some(child(n, "fgClr").and_then(ColorSpec::in_parent).map_or(Fill::None, Fill::Patt)),
            _ => None,
        }
    }

    /// The solid colour this fill stands for (the first gradient stop for gradients).
    pub fn flat(&self, env: Env, ph: Option<Color>) -> Option<Color> {
        match self {
            Fill::Solid(c) | Fill::Patt(c) => Some(c.resolve(env, ph)),
            Fill::Grad(g) => g.stops.first().map(|(_, c)| c.resolve(env, ph)),
            Fill::None | Fill::Blip(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArrowEnd {
    pub kind: String,
    pub w: String,
    pub len: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LineSpec {
    /// Width in EMU.
    pub w: Option<f64>,
    pub fill: Option<Fill>,
    pub dash: Option<String>,
    pub head: Option<ArrowEnd>,
    pub tail: Option<ArrowEnd>,
}

impl LineSpec {
    pub fn parse(ln: Node) -> LineSpec {
        let end = |n: Node| {
            let kind = attr(n, "type").unwrap_or("none");
            (kind != "none").then(|| ArrowEnd { kind: kind.to_string(), w: attr(n, "w").unwrap_or("med").to_string(), len: attr(n, "len").unwrap_or("med").to_string() })
        };
        LineSpec {
            w: attr_f64(ln, "w"),
            fill: Fill::parse_in(ln),
            dash: child(ln, "prstDash").and_then(|d| attr(d, "val")).map(String::from),
            head: child(ln, "headEnd").and_then(end),
            tail: child(ln, "tailEnd").and_then(end),
        }
    }

    /// Fields set in `top` win.
    pub fn overlay(&mut self, top: &LineSpec) {
        if top.w.is_some() {
            self.w = top.w;
        }
        if top.fill.is_some() {
            self.fill = top.fill.clone();
        }
        if top.dash.is_some() {
            self.dash = top.dash.clone();
        }
        if top.head.is_some() {
            self.head = top.head.clone();
        }
        if top.tail.is_some() {
            self.tail = top.tail.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(xml: &str) -> ColorSpec {
        let doc = Document::parse(xml).unwrap();
        ColorSpec::parse(doc.root_element()).unwrap()
    }

    #[test]
    fn scheme_colours_follow_the_colour_map_and_theme() {
        let theme = Theme::parse(r#"<a:theme xmlns:a="x"><a:themeElements><a:clrScheme name="t"><a:dk1><a:srgbClr val="101010"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:accent1><a:srgbClr val="FF0000"/></a:accent1></a:clrScheme><a:fontScheme><a:majorFont><a:latin typeface="Georgia"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#);
        let map = ClrMap::default();
        let env = Env { theme: &theme, map: &map };
        assert_eq!(spec(r#"<a:schemeClr xmlns:a="x" val="tx1"/>"#).resolve(env, None), Color::rgb(16, 16, 16));
        assert_eq!(spec(r#"<a:schemeClr xmlns:a="x" val="bg1"/>"#).resolve(env, None), Color::WHITE);
        assert_eq!(spec(r#"<a:schemeClr xmlns:a="x" val="accent1"/>"#).resolve(env, None), Color::rgb(255, 0, 0));
        assert_eq!(theme.font("+mj-lt").as_deref(), Some("Georgia"));
        assert_eq!(theme.font("+mn-lt").as_deref(), Some("Calibri"));
        assert_eq!(theme.font("Arial").as_deref(), Some("Arial"));
        // Unlisted accents fall back to Office defaults.
        assert_eq!(spec(r#"<a:schemeClr xmlns:a="x" val="accent2"/>"#).resolve(env, None), Color::rgb(237, 125, 49));
    }

    #[test]
    fn colour_transforms() {
        let theme = Theme::default().with_defaults();
        let map = ClrMap::default();
        let env = Env { theme: &theme, map: &map };
        let half = spec(r#"<a:srgbClr xmlns:a="x" val="FF0000"><a:alpha val="50000"/></a:srgbClr>"#).resolve(env, None);
        assert_eq!((half.r, half.g, half.b, half.a), (255, 0, 0, 128));
        // lumMod 50% darkens, lumMod 50% + lumOff 50% lightens.
        let dark = spec(r#"<a:srgbClr xmlns:a="x" val="FF0000"><a:lumMod val="50000"/></a:srgbClr>"#).resolve(env, None);
        assert_eq!((dark.r, dark.g, dark.b), (128, 0, 0));
        let light = spec(r#"<a:srgbClr xmlns:a="x" val="FF0000"><a:lumMod val="50000"/><a:lumOff val="50000"/></a:srgbClr>"#).resolve(env, None);
        assert_eq!((light.r, light.g, light.b), (255, 128, 128));
        // hueOff rotates the hue: red + 120 degrees is green.
        let green = spec(r#"<a:srgbClr xmlns:a="x" val="FF0000"><a:hueOff val="7200000"/></a:srgbClr>"#).resolve(env, None);
        assert_eq!((green.r, green.g, green.b), (0, 255, 0));
        // phClr takes the colour of the style reference.
        let ph = spec(r#"<a:schemeClr xmlns:a="x" val="phClr"><a:alpha val="50000"/></a:schemeClr>"#).resolve(env, Some(Color::rgb(0, 0, 255)));
        assert_eq!((ph.r, ph.g, ph.b, ph.a), (0, 0, 255, 128));
    }

    #[test]
    fn fills_and_lines_parse() {
        let doc = Document::parse(r#"<a:ln xmlns:a="x" w="25400"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill><a:prstDash val="dash"/><a:tailEnd type="triangle"/></a:ln>"#).unwrap();
        let l = LineSpec::parse(doc.root_element());
        assert_eq!(l.w, Some(25400.0));
        assert!(matches!(l.fill, Some(Fill::Solid(_))));
        assert_eq!(l.dash.as_deref(), Some("dash"));
        assert_eq!(l.tail.as_ref().map(|t| t.kind.as_str()), Some("triangle"));
        assert!(l.head.is_none());

        let doc = Document::parse(r#"<a:spPr xmlns:a="x"><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="000000"/></a:gs><a:gs pos="100000"><a:srgbClr val="FFFFFF"/></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill></a:spPr>"#).unwrap();
        let Some(Fill::Grad(g)) = Fill::parse_in(doc.root_element()) else { panic!("gradient expected") };
        assert_eq!(g.angle, Some(90.0));
        assert_eq!(g.stops.len(), 2);
    }
}
