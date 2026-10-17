//! Text bodies: the paragraph/run cascade of PowerPoint turned into inline-styled HTML.
//!
//! Formatting comes from (lowest to highest priority) the presentation defaults, the master's
//! text styles, the master and layout placeholders' list styles, the shape's own list style, the
//! paragraph and finally the run. `TextStyle` holds one merged cascade per shape.

use super::color::{ColorSpec, Env};
use super::xml::{attr, attr_bool, attr_f64, child, children, elements, name, val};
use colophon_core::geom::Color;
use colophon_core::xhtml::escape_text;
use colophon_core::VAlign;
use colophon_core::geom::fmt_num;
use roxmltree::Node;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunProps {
    /// Points.
    pub size: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub color: Option<Color>,
    pub font: Option<String>,
    /// Thousandths of a percent (30000 = superscript).
    pub baseline: Option<f64>,
    pub caps: Option<bool>,
    /// Character spacing in points.
    pub spacing: Option<f64>,
}

impl RunProps {
    pub fn overlay(&mut self, top: &RunProps) {
        macro_rules! take {
            ($($f:ident),*) => { $(if top.$f.is_some() { self.$f = top.$f.clone(); })* };
        }
        take!(size, bold, italic, underline, strike, color, font, baseline, caps, spacing);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spacing {
    /// A multiple (1.0 = single).
    Pct(f64),
    Pts(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bullet {
    None,
    Char { ch: String, font: Option<String> },
    Auto { kind: String, start: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParaProps {
    pub align: Option<Align>,
    /// EMU.
    pub mar_l: Option<f64>,
    pub indent: Option<f64>,
    pub line: Option<Spacing>,
    pub before: Option<Spacing>,
    pub after: Option<Spacing>,
    pub bullet: Option<Bullet>,
    pub bu_color: Option<Color>,
}

impl ParaProps {
    pub fn overlay(&mut self, top: &ParaProps) {
        macro_rules! take {
            ($($f:ident),*) => { $(if top.$f.is_some() { self.$f = top.$f.clone(); })* };
        }
        take!(align, mar_l, indent, line, before, after, bullet, bu_color);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Level {
    pub p: ParaProps,
    pub r: RunProps,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextStyle {
    pub lvl: [Level; 9],
}

impl TextStyle {
    pub fn overlay(&mut self, top: &TextStyle) {
        for (a, b) in self.lvl.iter_mut().zip(&top.lvl) {
            a.p.overlay(&b.p);
            a.r.overlay(&b.r);
        }
    }

    /// Parses a list style: `lstStyle`, `defaultTextStyle`, `titleStyle`, ...
    pub fn parse(n: Node, env: Env) -> TextStyle {
        let mut s = TextStyle::default();
        for (i, level) in s.lvl.iter_mut().enumerate() {
            if let Some(l) = child(n, &format!("lvl{}pPr", i + 1)) {
                level.p = parse_ppr(l, env);
                if let Some(d) = child(l, "defRPr") {
                    level.r = parse_rpr(d, env);
                }
            }
        }
        s
    }
}

fn spacing(n: Node) -> Option<Spacing> {
    if let Some(p) = child(n, "spcPct") {
        return Some(Spacing::Pct(val(p)? / 100000.0));
    }
    child(n, "spcPts").and_then(val).map(|v| Spacing::Pts(v / 100.0))
}

pub fn parse_ppr(n: Node, env: Env) -> ParaProps {
    let mut p = ParaProps {
        align: attr(n, "algn").map(|a| match a {
            "ctr" => Align::Center,
            "r" => Align::Right,
            "just" | "justLow" | "dist" | "thaiDist" => Align::Justify,
            _ => Align::Left,
        }),
        mar_l: attr_f64(n, "marL"),
        indent: attr_f64(n, "indent"),
        ..Default::default()
    };
    p.line = child(n, "lnSpc").and_then(spacing);
    p.before = child(n, "spcBef").and_then(spacing);
    p.after = child(n, "spcAft").and_then(spacing);
    let font = child(n, "buFont").and_then(|f| attr(f, "typeface")).map(String::from);
    for c in elements(n) {
        match name(c) {
            "buNone" => p.bullet = Some(Bullet::None),
            "buChar" => p.bullet = Some(Bullet::Char { ch: attr(c, "char").unwrap_or("\u{2022}").to_string(), font: font.clone() }),
            "buAutoNum" => p.bullet = Some(Bullet::Auto { kind: attr(c, "type").unwrap_or("arabicPeriod").to_string(), start: attr_f64(c, "startAt").map_or(1, |v| v as u32) }),
            "buClr" => p.bu_color = ColorSpec::in_parent(c).map(|c| c.resolve(env, None)),
            _ => {}
        }
    }
    p
}

pub fn parse_rpr(n: Node, env: Env) -> RunProps {
    let mut r = RunProps {
        size: attr_f64(n, "sz").map(|v| v / 100.0),
        bold: attr_bool(n, "b"),
        italic: attr_bool(n, "i"),
        underline: attr(n, "u").map(|u| u != "none"),
        strike: attr(n, "strike").map(|s| s != "noStrike"),
        baseline: attr_f64(n, "baseline"),
        caps: attr(n, "cap").map(|c| c == "all"),
        spacing: attr_f64(n, "spc").map(|v| v / 100.0),
        ..Default::default()
    };
    if let Some(f) = child(n, "solidFill") {
        r.color = ColorSpec::in_parent(f).map(|c| c.resolve(env, None));
    }
    if let Some(l) = child(n, "latin") {
        r.font = attr(l, "typeface").and_then(|t| env.theme.font(t));
    }
    r
}

// ---------------------------------------------------------------------------------------
// Body properties
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct BodyProps {
    /// Left, top, right, bottom insets in EMU.
    pub insets: [f64; 4],
    pub anchor: VAlign,
    pub wrap: bool,
    pub columns: u8,
    pub col_gap: f64,
    /// Multiplier applied to font sizes by "shrink text on overflow".
    pub font_scale: f64,
    /// Fraction removed from line spacing by the same setting.
    pub line_reduction: f64,
    pub vertical: bool,
}

impl BodyProps {
    /// Merges `bodyPr` elements, most specific first (slide shape, layout placeholder, master placeholder).
    pub fn resolve(chain: &[Node]) -> BodyProps {
        let pick = |k: &str| chain.iter().find_map(|n| attr(*n, k));
        let pickf = |k: &str, d: f64| chain.iter().find_map(|n| attr_f64(*n, k)).unwrap_or(d);
        let norm = chain.iter().find_map(|n| child(*n, "normAutofit"));
        BodyProps {
            insets: [pickf("lIns", 91440.0), pickf("tIns", 45720.0), pickf("rIns", 91440.0), pickf("bIns", 45720.0)],
            anchor: match pick("anchor") {
                Some("ctr") => VAlign::Middle,
                Some("b") => VAlign::Bottom,
                _ => VAlign::Top,
            },
            wrap: pick("wrap") != Some("none"),
            columns: pickf("numCol", 1.0).clamp(1.0, 8.0) as u8,
            col_gap: pickf("spcCol", 0.0),
            font_scale: norm.and_then(|n| attr_f64(n, "fontScale")).map_or(1.0, |v| v / 100000.0),
            line_reduction: norm.and_then(|n| attr_f64(n, "lnSpcReduction")).map_or(0.0, |v| v / 100000.0),
            vertical: pick("vert").is_some_and(|v| v != "horz"),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Conversion
// ---------------------------------------------------------------------------------------

/// What the caller makes of a hyperlink found on a run.
pub enum RunLink {
    None,
    /// An external address: becomes an `<a href>` in the text.
    Url(String),
    /// A slide jump or similar action: the whole text object becomes tappable (index into the caller's table).
    Internal(usize),
}

pub struct TextCtx<'a, 'l> {
    pub env: Env<'a>,
    /// Pixels per point (scale included).
    pub px_per_pt: f64,
    /// Pixels per EMU.
    pub px_per_emu: f64,
    pub style: &'a TextStyle,
    pub body: &'a BodyProps,
    /// Colour from the shape's `fontRef` (white on a default PowerPoint shape).
    pub default_color: Option<Color>,
    pub resolve_link: &'l mut dyn FnMut(Node) -> RunLink,
}

#[derive(Debug, Default)]
pub struct TextOut {
    pub html: String,
    /// Text of the first non-empty paragraph.
    pub first_line: String,
    /// True when there is no visible text.
    pub empty: bool,
    pub internal_links: Vec<usize>,
    pub fonts: BTreeSet<String>,
    /// Formatting of the first run, for the box-level defaults.
    pub first_font: Option<String>,
    pub first_size_px: Option<f64>,
    pub first_color: Option<Color>,
}

/// A CSS font stack for a PowerPoint face name.
pub fn css_font(face: &str) -> String {
    let lower = face.to_ascii_lowercase();
    let generic = if ["courier", "consolas", "mono", "menlo", "monaco"].iter().any(|k| lower.contains(k)) {
        "monospace"
    } else if ["times", "georgia", "garamond", "cambria", "palatino", "book antiqua", "century", "serif", "minion", "baskerville", "bookman"].iter().any(|k| lower.contains(k)) && !lower.contains("sans") {
        "serif"
    } else {
        "sans-serif"
    };
    format!("'{}',{generic}", face.replace('\'', ""))
}

fn px(v: f64) -> String {
    fmt_num(v as f32)
}

fn bullet_text(kind: &str, n: u32) -> String {
    let roman = |mut n: u32, upper: bool| {
        let table = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
        let mut s = String::new();
        for (v, r) in table {
            while n >= v {
                s.push_str(r);
                n -= v;
            }
        }
        if upper { s.to_uppercase() } else { s }
    };
    let alpha = |n: u32, upper: bool| {
        let c = (b'a' + ((n.max(1) - 1) % 26) as u8) as char;
        if upper { c.to_ascii_uppercase().to_string() } else { c.to_string() }
    };
    if kind.starts_with("alphaLc") {
        alpha(n, false) + if kind.ends_with("ParenBoth") { ")" } else if kind.ends_with("ParenR") { ")" } else { "." }
    } else if kind.starts_with("alphaUc") {
        alpha(n, true) + if kind.ends_with("ParenR") { ")" } else { "." }
    } else if kind.starts_with("romanLc") {
        roman(n, false) + "."
    } else if kind.starts_with("romanUc") {
        roman(n, true) + "."
    } else if kind.ends_with("ParenR") {
        format!("{n})")
    } else if kind.ends_with("Plain") {
        n.to_string()
    } else {
        format!("{n}.")
    }
}

/// Wingdings/Symbol bullets are drawn from private glyphs; map the common ones to real characters.
fn bullet_char(ch: &str, font: Option<&str>) -> String {
    let symbolic = font.is_some_and(|f| {
        let f = f.to_ascii_lowercase();
        f.contains("wingdings") || f.contains("symbol")
    });
    if !symbolic {
        return ch.to_string();
    }
    match ch {
        "\u{a7}" | "n" => "\u{25aa}".into(),
        "\u{d8}" => "\u{27a2}".into(),
        "\u{fc}" => "\u{2713}".into(),
        "v" => "\u{2756}".into(),
        "q" => "\u{274f}".into(),
        "o" => "\u{25cb}".into(),
        "l" => "\u{25cf}".into(),
        _ => "\u{2022}".into(),
    }
}

pub fn convert(body: Node, cx: &mut TextCtx) -> TextOut {
    let mut out = TextOut { empty: true, ..Default::default() };
    let mut counters = [0u32; 9];
    let mut first_para = true;
    let k_pt = cx.px_per_pt * cx.body.font_scale;
    let mut tab_size: Option<f64> = None;

    for para in children(body, "p") {
        let ppr_node = child(para, "pPr");
        let lvl = ppr_node.and_then(|p| attr_f64(p, "lvl")).map_or(0, |v| (v as usize).min(8));
        let base = &cx.style.lvl[lvl];
        let mut pp = base.p.clone();
        if let Some(p) = ppr_node {
            pp.overlay(&parse_ppr(p, cx.env));
            if let Some(t) = attr_f64(p, "defTabSz") {
                tab_size = Some(t * cx.px_per_emu);
            }
        }

        // Runs.
        let mut spans = String::new();
        let mut max_px: f64 = 0.0;
        let mut para_font: Option<String> = None;
        let mut text_in_para = String::new();
        for r in elements(para) {
            let kind = name(r);
            if !matches!(kind, "r" | "br" | "fld") {
                continue;
            }
            let mut rp = base.r.clone();
            if let Some(n) = child(r, "rPr") {
                rp.overlay(&parse_rpr(n, cx.env));
            }
            if rp.color.is_none() {
                rp.color = cx.default_color;
            }
            let size_pt = rp.size.unwrap_or(18.0);
            let size_px = size_pt * k_pt;
            max_px = max_px.max(size_px);
            if para_font.is_none() {
                para_font = rp.font.clone();
            }
            if kind == "br" {
                spans.push_str("<br/>");
                continue;
            }
            let (mut text, field) = if kind == "fld" {
                let t = child(r, "t").map(|t| t.text().unwrap_or("").to_string()).unwrap_or_default();
                (t, attr(r, "type").unwrap_or("").to_string())
            } else {
                (child(r, "t").map(|t| t.text().unwrap_or("").to_string()).unwrap_or_default(), String::new())
            };
            if text.is_empty() && field.is_empty() {
                continue;
            }
            if text.contains('\t') && tab_size.is_none() {
                tab_size = Some(914400.0 * cx.px_per_emu);
            }
            text = text.replace(['\u{b}', '\r'], "");
            text_in_para.push_str(&text);

            let mut css = String::new();
            if let Some(f) = &rp.font {
                css.push_str(&format!("font-family:{};", css_font(f)));
                out.fonts.insert(f.clone());
            }
            let sup = rp.baseline.filter(|b| *b != 0.0);
            let shown_px = if sup.is_some() { size_px * 0.65 } else { size_px };
            css.push_str(&format!("font-size:{}px;", px(shown_px)));
            if let Some(c) = rp.color {
                css.push_str(&format!("color:{};", c.css()));
            }
            if rp.bold == Some(true) {
                css.push_str("font-weight:bold;");
            }
            if rp.italic == Some(true) {
                css.push_str("font-style:italic;");
            }
            let mut deco = vec![];
            if rp.underline == Some(true) {
                deco.push("underline");
            }
            if rp.strike == Some(true) {
                deco.push("line-through");
            }
            if !deco.is_empty() {
                css.push_str(&format!("text-decoration:{};", deco.join(" ")));
            }
            if let Some(s) = rp.spacing.filter(|s| *s != 0.0) {
                css.push_str(&format!("letter-spacing:{}px;", px(s * cx.px_per_pt)));
            }
            if rp.caps == Some(true) {
                css.push_str("text-transform:uppercase;");
            }
            if let Some(b) = sup {
                css.push_str(if b > 0.0 { "vertical-align:super;" } else { "vertical-align:sub;" });
            }
            let body_html = if field == "slidenum" { "<span data-field=\"page\">#</span>".to_string() } else { escape_text(&text) };

            // Hyperlinks: external addresses stay links; slide jumps make the whole box tappable.
            let mut link = RunLink::None;
            if let Some(h) = child(r, "rPr").and_then(|n| child(n, "hlinkClick")) {
                link = (cx.resolve_link)(h);
            }
            let styled = match link {
                RunLink::Url(u) => {
                    if rp.underline.is_none() {
                        css.push_str("text-decoration:underline;");
                    }
                    let has_color = child(r, "rPr").and_then(|n| child(n, "solidFill")).is_some();
                    if !has_color {
                        let c = cx.env.theme.colors.get("hlink").copied().unwrap_or((5, 99, 193));
                        css.push_str(&format!("color:{};", Color::rgb(c.0, c.1, c.2).css()));
                    }
                    format!("<a href=\"{}\" style=\"{css}\">{body_html}</a>", colophon_core::xhtml::escape_attr(&u))
                }
                RunLink::Internal(i) => {
                    if !out.internal_links.contains(&i) {
                        out.internal_links.push(i);
                    }
                    format!("<span style=\"{css}\">{body_html}</span>")
                }
                RunLink::None => format!("<span style=\"{css}\">{body_html}</span>"),
            };
            if out.first_size_px.is_none() && !text.trim().is_empty() {
                out.first_size_px = Some(size_px);
                out.first_color = rp.color;
                out.first_font = rp.font.clone();
            }
            spans.push_str(&styled);
        }

        let has_text = !text_in_para.trim().is_empty();
        if has_text {
            out.empty = false;
            if out.first_line.is_empty() {
                out.first_line = text_in_para.trim().to_string();
            }
        }

        // An empty paragraph still takes a line; its height comes from the end-of-paragraph run.
        if spans.is_empty() {
            let mut rp = base.r.clone();
            if let Some(n) = child(para, "endParaRPr") {
                rp.overlay(&parse_rpr(n, cx.env));
            }
            max_px = rp.size.unwrap_or(18.0) * k_pt;
            para_font = rp.font.clone();
            spans.push_str("<br/>");
        }
        if max_px <= 0.0 {
            max_px = 18.0 * k_pt;
        }

        // Paragraph box.
        let mut css = String::from("margin:0;");
        css.push_str(&format!("font-size:{}px;", px(max_px)));
        if let Some(f) = &para_font {
            css.push_str(&format!("font-family:{};", css_font(f)));
        }
        if cx.body.wrap {
            css.push_str("white-space:pre-wrap;overflow-wrap:break-word;");
        } else {
            css.push_str("white-space:pre;");
        }
        css.push_str(match pp.align.unwrap_or(Align::Left) {
            Align::Left => "text-align:left;",
            Align::Center => "text-align:center;",
            Align::Right => "text-align:right;",
            Align::Justify => "text-align:justify;",
        });
        match pp.line {
            Some(Spacing::Pct(p)) => css.push_str(&format!("line-height:{};", fmt_num(((p - cx.body.line_reduction).max(0.5) * 1.2) as f32))),
            Some(Spacing::Pts(pt)) => css.push_str(&format!("line-height:{}px;", px(pt * cx.px_per_pt))),
            None => css.push_str("line-height:1.2;"),
        }
        let space = |s: Spacing| match s {
            Spacing::Pts(pt) => pt * cx.px_per_pt,
            Spacing::Pct(p) => p * 1.2 * max_px,
        };
        if let (false, Some(b)) = (first_para, pp.before) {
            let v = space(b);
            if v > 0.0 {
                css.push_str(&format!("margin-top:{}px;", px(v)));
            }
        }
        if let Some(a) = pp.after {
            let v = space(a);
            if v > 0.0 {
                css.push_str(&format!("margin-bottom:{}px;", px(v)));
            }
        }

        // Bullets and numbering.
        let mut marker = String::new();
        let bullet = pp.bullet.clone().unwrap_or(Bullet::None);
        for c in counters.iter_mut().skip(lvl + 1) {
            *c = 0;
        }
        let mar_l = pp.mar_l.unwrap_or(0.0) * cx.px_per_emu;
        let indent = pp.indent.unwrap_or(0.0) * cx.px_per_emu;
        let label = match &bullet {
            Bullet::None => {
                counters[lvl] = 0;
                None
            }
            Bullet::Char { ch, font } => {
                counters[lvl] = 0;
                Some(bullet_char(ch, font.as_deref()))
            }
            Bullet::Auto { kind, start } => {
                counters[lvl] = if counters[lvl] == 0 { *start } else { counters[lvl] + 1 };
                Some(bullet_text(kind, counters[lvl]))
            }
        };
        if label.is_some() && !has_text {
            // A bullet without text is not drawn.
        } else if let Some(label) = label {
            let color = pp.bu_color.map(|c| format!("color:{};", c.css())).unwrap_or_default();
            if indent < 0.0 {
                marker = format!("<span style=\"display:inline-block;width:{}px;text-indent:0;{color}\">{}</span>", px(-indent), escape_text(&label));
            } else {
                marker = format!("<span style=\"{color}\">{}\u{a0}</span>", escape_text(&label));
            }
        }
        if mar_l > 0.0 {
            css.push_str(&format!("padding-left:{}px;", px(mar_l)));
        }
        if indent != 0.0 {
            css.push_str(&format!("text-indent:{}px;", px(indent)));
        }
        if let Some(t) = tab_size {
            css.push_str(&format!("tab-size:{};", px(t)));
        }

        let p_html = format!("<p style=\"{css}\">{marker}{spans}</p>");
        if cx.body.wrap {
            out.html.push_str(&p_html);
        } else {
            let justify = match pp.align.unwrap_or(Align::Left) {
                Align::Center => "center",
                Align::Right => "flex-end",
                _ => "flex-start",
            };
            out.html.push_str(&format!("<div style=\"display:flex;justify-content:{justify}\">{p_html}</div>"));
        }
        first_para = false;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pptx::color::{ClrMap, Theme};
    use roxmltree::Document;

    fn run(xml: &str, style: &TextStyle, body: &BodyProps) -> TextOut {
        let theme = Theme::default();
        let map = ClrMap::default();
        let env = Env { theme: &theme, map: &map };
        let doc = Document::parse(xml).unwrap();
        let mut resolve = |_: Node| RunLink::None;
        let mut cx = TextCtx { env, px_per_pt: 4.0 / 3.0, px_per_emu: 1.0 / 9525.0, style, body, default_color: None, resolve_link: &mut resolve };
        convert(doc.root_element(), &mut cx)
    }

    #[test]
    fn runs_keep_their_formatting() {
        let body = BodyProps::resolve(&[]);
        let o = run(
            r#"<p:txBody xmlns:a="a" xmlns:p="p"><a:bodyPr/><a:p><a:pPr algn="ctr"/><a:r><a:rPr sz="2400" b="1" i="1" u="sng"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:latin typeface="Trebuchet MS"/></a:rPr><a:t>Hi &amp; bye</a:t></a:r></a:p></p:txBody>"#,
            &TextStyle::default(),
            &body,
        );
        assert!(!o.empty);
        assert_eq!(o.first_line, "Hi & bye");
        assert!(o.html.contains("text-align:center;"), "{}", o.html);
        assert!(o.html.contains("font-size:32px;"), "24pt is 32px: {}", o.html);
        assert!(o.html.contains("color:#ff0000;font-weight:bold;font-style:italic;text-decoration:underline;"), "{}", o.html);
        assert!(o.html.contains("font-family:'Trebuchet MS',sans-serif;"), "{}", o.html);
        assert!(o.html.contains("Hi &amp; bye"));
        assert!(o.fonts.contains("Trebuchet MS"));
    }

    #[test]
    fn list_style_levels_and_line_spacing_cascade() {
        let theme = Theme::default();
        let map = ClrMap::default();
        let env = Env { theme: &theme, map: &map };
        let ls = Document::parse(r#"<a:lstStyle xmlns:a="a"><a:lvl1pPr algn="r"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:defRPr sz="2000"/></a:lvl1pPr></a:lstStyle>"#).unwrap();
        let style = TextStyle::parse(ls.root_element(), env);
        let body = BodyProps::resolve(&[]);
        let o = run(r#"<p:txBody xmlns:a="a" xmlns:p="p"><a:p><a:r><a:t>x</a:t></a:r></a:p></p:txBody>"#, &style, &body);
        assert!(o.html.contains("text-align:right;"), "{}", o.html);
        assert!(o.html.contains("line-height:1.08;"), "90% of 1.2: {}", o.html);
        assert!(o.html.contains("font-size:26.67px;"), "{}", o.html);
    }

    #[test]
    fn bullets_numbers_and_empty_paragraphs() {
        let body = BodyProps::resolve(&[]);
        let o = run(
            r#"<p:txBody xmlns:a="a" xmlns:p="p"><a:p><a:pPr marL="342900" indent="-342900"><a:buChar char="&#8226;"/></a:pPr><a:r><a:rPr sz="1800"/><a:t>one</a:t></a:r></a:p><a:p><a:pPr marL="342900" indent="-342900"><a:buAutoNum type="arabicPeriod"/></a:pPr><a:r><a:t>a</a:t></a:r></a:p><a:p><a:pPr marL="342900" indent="-342900"><a:buAutoNum type="arabicPeriod"/></a:pPr><a:r><a:t>b</a:t></a:r></a:p><a:p><a:endParaRPr sz="1000"/></a:p></p:txBody>"#,
            &TextStyle::default(),
            &body,
        );
        assert!(o.html.contains("padding-left:36px;text-indent:-36px;"), "{}", o.html);
        assert!(o.html.contains(">\u{2022}</span>") && o.html.contains(">one</span>"), "{}", o.html);
        assert!(o.html.contains(">1.</span>") && o.html.contains(">2.</span>"), "{}", o.html);
        assert!(o.html.ends_with("<br/></p>"), "an empty paragraph keeps its line: {}", o.html);
    }

    #[test]
    fn shrink_to_fit_and_wrap_none() {
        let doc = Document::parse(r#"<a:bodyPr xmlns:a="a" wrap="none" lIns="0" anchor="b"><a:normAutofit fontScale="50000" lnSpcReduction="10000"/></a:bodyPr>"#).unwrap();
        let body = BodyProps::resolve(&[doc.root_element()]);
        assert!(!body.wrap);
        assert_eq!(body.anchor, VAlign::Bottom);
        assert_eq!(body.insets[0], 0.0);
        assert_eq!(body.font_scale, 0.5);
        let o = run(r#"<p:txBody xmlns:a="a" xmlns:p="p"><a:p><a:pPr algn="ctr"/><a:r><a:rPr sz="2400"/><a:t>t</a:t></a:r></a:p></p:txBody>"#, &TextStyle::default(), &body);
        assert!(o.html.contains("font-size:16px;"), "fontScale 50% of 32px: {}", o.html);
        assert!(o.html.contains("display:flex;justify-content:center"), "{}", o.html);
    }
}
