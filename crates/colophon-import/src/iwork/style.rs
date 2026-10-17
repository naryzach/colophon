//! Styles: colours, fills, strokes, shadows and the character/paragraph property bags, resolved
//! through the style's parent chain (a style stores only what it overrides).

use super::archive::Doc;
use super::proto::Msg;
use super::ty;
use colophon_core::geom::Color;
use colophon_core::{Border, BorderStyle, Shadow};

/// `TSP.Color` -> colour. Floats are 0..1; the P3 space is treated as sRGB.
pub fn color(m: &Msg) -> Option<Color> {
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let alpha = m.f32(6).unwrap_or(1.0);
    let (r, g, b) = match m.u64(1)? {
        1 => (m.f32(3)?, m.f32(4)?, m.f32(5)?),
        3 => {
            let w = m.f32(11).or_else(|| m.f32(3))?;
            (w, w, w)
        }
        2 => {
            let (c, mm, y, k) = (m.f32(7)?, m.f32(8)?, m.f32(9)?, m.f32(10)?);
            ((1.0 - c) * (1.0 - k), (1.0 - mm) * (1.0 - k), (1.0 - y) * (1.0 - k))
        }
        _ => return None,
    };
    Some(Color::rgba(to8(r), to8(g), to8(b), to8(alpha)))
}

#[derive(Debug, Clone, PartialEq)]
pub enum FillRes {
    None,
    Solid(Color),
    /// A gradient, approximated by its first stop.
    Gradient(Color),
    /// A picture fill: the data id of the picture, when it could be read.
    Image(Option<u64>),
}

fn fill_of(f: &Msg) -> FillRes {
    if let Some(c) = f.msg(1).as_ref().and_then(color) {
        return FillRes::Solid(c);
    }
    if let Some(g) = f.msg(2) {
        let first = g.msgs(2).first().and_then(|s| s.msg(1)).as_ref().and_then(color);
        return first.map_or(FillRes::None, FillRes::Gradient);
    }
    if let Some(i) = f.msg(3) {
        return FillRes::Image(i.msg(6).or_else(|| i.msg(7)).and_then(|d| d.u64(1)));
    }
    FillRes::None
}

fn stroke_of(s: &Msg) -> Option<Border> {
    // TSDPattern (dashed) = 0, TSDSolidPattern = 1, TSDEmptyPattern = 2; no pattern at all means solid.
    let pattern = s.msg(6).map_or(1, |p| p.u64(1).unwrap_or(0));
    if pattern == 2 {
        return None;
    }
    let c = s.msg(1).as_ref().and_then(color)?;
    let width = s.f32(2).unwrap_or(1.0);
    if width <= 0.0 || c.a == 0 {
        return None;
    }
    let style = match pattern {
        0 => match s.msg(6).and_then(|p| p.f32(4)) {
            Some(d) if d < 2.0 => BorderStyle::Dotted,
            _ => BorderStyle::Dashed,
        },
        _ => BorderStyle::Solid,
    };
    Some(Border { color: c, width, style })
}

fn shadow_of(s: &Msg) -> Option<Shadow> {
    if s.bool(6) == Some(false) {
        return None;
    }
    let c = s.msg(1).as_ref().and_then(color).unwrap_or(Color::BLACK);
    let opacity = s.f32(5).unwrap_or(1.0);
    let angle = s.f32(2).unwrap_or(315.0).to_radians();
    let offset = s.f32(3).unwrap_or(5.0);
    let alpha = (f32::from(c.a) * opacity).round().clamp(0.0, 255.0) as u8;
    if alpha == 0 {
        return None;
    }
    Some(Shadow { color: Color::rgba(c.r, c.g, c.b, alpha), dx: offset * angle.cos(), dy: -offset * angle.sin(), blur: s.u64(4).unwrap_or(0) as f32, spread: 0.0 })
}

/// Character properties found along a style chain. `None` means "inherit / not set".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CharProps {
    pub font: Option<String>,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub color: Option<Color>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// 1 = superscript, 2 = subscript.
    pub script: Option<u8>,
    pub background: Option<Color>,
    /// 0 none, 1 all caps, 2 small caps, 3 title case.
    pub caps: Option<u8>,
}

impl CharProps {
    /// `self` with every unset property taken from `base`.
    pub fn over(self, base: &CharProps) -> CharProps {
        CharProps {
            font: self.font.or_else(|| base.font.clone()),
            size: self.size.or(base.size),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            color: self.color.or(base.color),
            underline: self.underline.or(base.underline),
            strike: self.strike.or(base.strike),
            script: self.script.or(base.script),
            background: self.background.or(base.background),
            caps: self.caps.or(base.caps),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParaProps {
    /// 0 left, 1 right, 2 centre, 3 justify, 4 natural.
    pub align: Option<u8>,
    pub left_indent: Option<f32>,
    pub first_indent: Option<f32>,
    pub space_before: Option<f32>,
    pub space_after: Option<f32>,
    /// Relative line spacing (1.0 = single), when the style uses that mode.
    pub line_height: Option<f32>,
    pub list_style: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct ShapeLook {
    pub fill: Option<FillRes>,
    pub border: Option<Option<Border>>,
    pub opacity: Option<f32>,
    pub shadow: Option<Option<Shadow>>,
}

#[derive(Debug, Clone, Default)]
pub struct TextFrame {
    /// 0 top, 1 middle, 2 bottom.
    pub valign: Option<u8>,
    pub padding: Option<(f32, f32, f32, f32)>,
}

pub struct Styles<'d> {
    pub doc: &'d Doc,
}

impl<'d> Styles<'d> {
    pub fn new(doc: &'d Doc) -> Self {
        Styles { doc }
    }

    /// The `TSS.StyleArchive` inside a style message.
    fn base(&self, t: u32, m: &Msg<'d>) -> Option<Msg<'d>> {
        match t {
            ty::TSWP_SHAPE_STYLE => m.msg(1)?.msg(1),
            _ => m.msg(1),
        }
    }

    /// `id`, its parent, its grandparent, ... (stops at a cycle or after 24 steps).
    pub fn chain(&self, id: u64) -> Vec<(u32, Msg<'d>)> {
        let mut out = Vec::new();
        let mut seen = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            if seen.contains(&c) || out.len() >= 24 {
                break;
            }
            seen.push(c);
            let Some(o) = self.doc.first(c) else { break };
            let Some(m) = o.msg() else { break };
            cur = self.base(o.ty, &m).and_then(|b| b.reference(3));
            out.push((o.ty, m));
        }
        out
    }

    fn char_msgs<'a>(chain: &'a [(u32, Msg<'d>)]) -> impl Iterator<Item = Msg<'d>> + 'a {
        chain.iter().filter(|(t, _)| matches!(*t, ty::TSWP_PARAGRAPH_STYLE | ty::TSWP_CHARACTER_STYLE)).filter_map(|(_, m)| m.msg(11))
    }

    pub fn char_props(&self, chain: &[(u32, Msg<'d>)]) -> CharProps {
        let mut p = CharProps::default();
        for cp in Self::char_msgs(chain) {
            let take_color = |n_null: u32, n: u32| if cp.bool(n_null) == Some(true) { None } else { cp.msg(n).as_ref().and_then(color) };
            let here = CharProps {
                font: cp.str(5).filter(|_| cp.bool(4) != Some(true)).map(String::from),
                size: cp.f32(3),
                bold: cp.bool(1),
                italic: cp.bool(2),
                color: take_color(6, 7),
                underline: cp.u64(11).map(|v| v != 0),
                strike: cp.u64(12).map(|v| v != 0),
                script: cp.u64(10).filter(|v| *v != 0).map(|v| v as u8),
                background: take_color(25, 26),
                caps: cp.u64(13).filter(|v| *v != 0).map(|v| v as u8),
            };
            // The chain runs from the most specific style to its ancestors: earlier values win.
            p = p.over(&here);
        }
        p
    }

    pub fn para_props(&self, chain: &[(u32, Msg<'d>)]) -> ParaProps {
        let mut p = ParaProps::default();
        for m in chain.iter().filter(|(t, _)| *t == ty::TSWP_PARAGRAPH_STYLE).filter_map(|(_, m)| m.msg(12)) {
            let line = m.msg(13).and_then(|l| if l.u64(1).unwrap_or(0) == 0 { l.f32(2) } else { None });
            p.align = p.align.or(m.u64(1).map(|v| v as u8));
            p.left_indent = p.left_indent.or(m.f32(11));
            p.first_indent = p.first_indent.or(m.f32(7));
            p.space_before = p.space_before.or(m.f32(21));
            p.space_after = p.space_after.or(m.f32(20));
            p.line_height = p.line_height.or(line);
            if p.list_style.is_none() && m.bool(39) != Some(true) {
                p.list_style = m.reference(40);
            }
        }
        p
    }

    /// Fill, stroke, opacity and shadow of a shape/media style chain.
    pub fn shape_look(&self, chain: &[(u32, Msg<'d>)]) -> ShapeLook {
        let mut look = ShapeLook::default();
        for (t, m) in chain {
            let props = match *t {
                ty::TSWP_SHAPE_STYLE => m.msg(1).and_then(|s| s.msg(11)),
                ty::TSD_SHAPE_STYLE | ty::TSD_MEDIA_STYLE => m.msg(11),
                _ => None,
            };
            let Some(p) = props else { continue };
            let media = *t == ty::TSD_MEDIA_STYLE;
            // Shape properties: fill 1, stroke 2, opacity 3, shadow 4. Media: stroke 1, opacity 2, shadow 3.
            let (f_stroke, f_opacity, f_shadow) = if media { (1, 2, 3) } else { (2, 3, 4) };
            if !media && look.fill.is_none() {
                look.fill = p.msg(1).map(|f| fill_of(&f));
            }
            if look.border.is_none() {
                look.border = p.msg(f_stroke).map(|s| stroke_of(&s));
            }
            if look.opacity.is_none() {
                look.opacity = p.f32(f_opacity);
            }
            if look.shadow.is_none() {
                look.shadow = p.msg(f_shadow).map(|s| shadow_of(&s));
            }
        }
        look
    }

    /// The background fill of a slide style chain (`None` when no style in the chain sets one).
    pub fn slide_fill(&self, chain: &[(u32, Msg<'d>)]) -> Option<FillRes> {
        chain.iter().filter(|(t, _)| *t == ty::KN_SLIDE_STYLE).find_map(|(_, m)| m.msg(11)?.msg(1).map(|f| fill_of(&f)))
    }

    /// Text-frame properties (vertical alignment, padding) of a shape style chain.
    pub fn text_frame(&self, chain: &[(u32, Msg<'d>)]) -> TextFrame {
        let mut f = TextFrame::default();
        for m in chain.iter().filter(|(t, _)| *t == ty::TSWP_SHAPE_STYLE).filter_map(|(_, m)| m.msg(11)) {
            f.valign = f.valign.or(m.u64(2).map(|v| v as u8));
            if f.padding.is_none() && m.bool(3) != Some(true) {
                f.padding = m.msg(6).map(|p| (p.f32(1).unwrap_or(0.0), p.f32(2).unwrap_or(0.0), p.f32(3).unwrap_or(0.0), p.f32(4).unwrap_or(0.0)));
            }
        }
        f
    }

    /// Per-level bullet info of a list style: `(label type, string)` for `level` (0 = none, 2 = string
    /// bullet, 3 = number).
    pub fn list_label(&self, list_style: u64, level: usize) -> (u64, String) {
        for (t, m) in self.chain(list_style) {
            if t != ty::TSWP_LIST_STYLE {
                continue;
            }
            let kinds = m.packed_u64(11);
            if let Some(k) = kinds.get(level) {
                let s = m.strs(16).get(level).map(|s| s.to_string()).unwrap_or_default();
                return (*k, s);
            }
        }
        (0, String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::super::proto::tests::*;
    use super::*;

    fn rgb(r: f32, g: f32, b: f32) -> Vec<u8> {
        let mut v = field_varint(1, 1);
        v.extend(field_f32(3, r));
        v.extend(field_f32(4, g));
        v.extend(field_f32(5, b));
        v.extend(field_f32(6, 1.0));
        v
    }

    #[test]
    fn colours() {
        let b = rgb(1.0, 0.5, 0.0);
        assert_eq!(color(&Msg::parse(&b).unwrap()), Some(Color::rgb(255, 128, 0)));
        let mut w = field_varint(1, 3);
        w.extend(field_f32(11, 0.0));
        assert_eq!(color(&Msg::parse(&w).unwrap()), Some(Color::rgb(0, 0, 0)));
        let mut k = field_varint(1, 2);
        for (n, v) in [(7, 0.0), (8, 0.0), (9, 0.0), (10, 1.0)] {
            k.extend(field_f32(n, v));
        }
        assert_eq!(color(&Msg::parse(&k).unwrap()), Some(Color::rgb(0, 0, 0)));
    }

    #[test]
    fn empty_stroke_pattern_means_no_border() {
        let mut s = field_bytes(1, &rgb(0.0, 0.0, 0.0));
        s.extend(field_f32(2, 2.0));
        s.extend(field_bytes(6, &field_varint(1, 2)));
        assert_eq!(stroke_of(&Msg::parse(&s).unwrap()), None);
        let mut s = field_bytes(1, &rgb(0.0, 0.0, 0.0));
        s.extend(field_f32(2, 2.0));
        assert_eq!(stroke_of(&Msg::parse(&s).unwrap()).unwrap().style, BorderStyle::Solid);
        s.extend(field_bytes(6, &field_varint(1, 1)));
        assert_eq!(stroke_of(&Msg::parse(&s).unwrap()).unwrap().style, BorderStyle::Solid);
        let mut dashed = field_bytes(1, &rgb(0.0, 0.0, 0.0));
        dashed.extend(field_bytes(6, &field_varint(1, 0)));
        assert_eq!(stroke_of(&Msg::parse(&dashed).unwrap()).unwrap().style, BorderStyle::Dashed);
    }

    #[test]
    fn empty_fill_message_is_no_fill_but_present() {
        assert_eq!(fill_of(&Msg::parse(&[]).unwrap()), FillRes::None);
        let c = field_bytes(1, &rgb(1.0, 1.0, 1.0));
        assert_eq!(fill_of(&Msg::parse(&c).unwrap()), FillRes::Solid(Color::rgb(255, 255, 255)));
    }

    #[test]
    fn shadow_offsets_follow_the_angle() {
        let mut s = field_bytes(1, &rgb(0.0, 0.0, 0.0));
        s.extend(field_f32(2, 315.0));
        s.extend(field_f32(3, 10.0));
        s.extend(field_varint(4, 3));
        s.extend(field_f32(5, 0.5));
        s.extend(field_varint(6, 1));
        let sh = shadow_of(&Msg::parse(&s).unwrap()).unwrap();
        assert!((sh.dx - 7.07).abs() < 0.05 && (sh.dy - 7.07).abs() < 0.05, "{sh:?}");
        assert_eq!(sh.blur, 3.0);
        assert_eq!(sh.color.a, 128);
        let mut off = s.clone();
        off.extend(field_varint(6, 0));
        assert!(shadow_of(&Msg::parse(&off).unwrap()).is_none());
    }
}
