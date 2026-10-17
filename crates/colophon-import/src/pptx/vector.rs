//! Geometry: group transforms, custom shapes and lines as inline SVG.

use super::xml::{attr, attr_f64, child, children, elements, name};
use colophon_core::geom::{Color, fmt_num};
use roxmltree::Node;
use std::collections::HashMap;

// ---------------------------------------------------------------------------------------
// Transforms
// ---------------------------------------------------------------------------------------

/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f` (y grows downward, angles are clockwise).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn scale(sx: f64, sy: f64) -> Affine {
        Affine { a: sx, d: sy, ..Affine::IDENTITY }
    }

    pub fn translate(x: f64, y: f64) -> Affine {
        Affine { e: x, f: y, ..Affine::IDENTITY }
    }

    pub fn rotate(deg: f64) -> Affine {
        let (s, c) = deg.to_radians().sin_cos();
        Affine { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }

    /// The transform that applies `inner` first, then `self`.
    pub fn after(&self, inner: &Affine) -> Affine {
        Affine {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            e: self.a * inner.e + self.c * inner.f + self.e,
            f: self.b * inner.e + self.d * inner.f + self.f,
        }
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// Applies only the linear part (vectors, not points).
    pub fn apply_vec(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y, self.b * x + self.d * y)
    }
}

/// A shape's `xfrm`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Xfrm {
    pub off: (f64, f64),
    pub ext: (f64, f64),
    pub rot: f64,
    pub flip_h: bool,
    pub flip_v: bool,
    pub ch_off: (f64, f64),
    pub ch_ext: (f64, f64),
}

impl Xfrm {
    pub fn parse(x: Node) -> Option<Xfrm> {
        let pt = |n: Option<Node>, a: &str, b: &str| n.map(|n| (attr_f64(n, a).unwrap_or(0.0), attr_f64(n, b).unwrap_or(0.0)));
        let off = pt(child(x, "off"), "x", "y")?;
        let ext = pt(child(x, "ext"), "cx", "cy")?;
        Some(Xfrm {
            off,
            ext,
            rot: attr_f64(x, "rot").unwrap_or(0.0) / 60000.0,
            flip_h: attr(x, "flipH") == Some("1") || attr(x, "flipH") == Some("true"),
            flip_v: attr(x, "flipV") == Some("1") || attr(x, "flipV") == Some("true"),
            ch_off: pt(child(x, "chOff"), "x", "y").unwrap_or(off),
            ch_ext: pt(child(x, "chExt"), "cx", "cy").unwrap_or(ext),
        })
    }

    /// The map from this group's child space to its parent's space.
    pub fn group_map(&self) -> Affine {
        let sx = if self.ch_ext.0.abs() > f64::EPSILON { self.ext.0 / self.ch_ext.0 } else { 1.0 };
        let sy = if self.ch_ext.1.abs() > f64::EPSILON { self.ext.1 / self.ch_ext.1 } else { 1.0 };
        let center = (self.ext.0 / 2.0, self.ext.1 / 2.0);
        let flip = Affine::scale(if self.flip_h { -1.0 } else { 1.0 }, if self.flip_v { -1.0 } else { 1.0 });
        Affine::translate(self.off.0 + center.0, self.off.1 + center.1)
            .after(&Affine::rotate(self.rot))
            .after(&flip)
            .after(&Affine::translate(-center.0, -center.1))
            .after(&Affine::scale(sx, sy))
            .after(&Affine::translate(-self.ch_off.0, -self.ch_off.1))
    }
}

/// A shape's final place on the page, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// Unrotated frame.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Clockwise degrees in (-180, 180].
    pub rot: f64,
    /// The content is mirrored left-to-right (applied before the rotation).
    pub flip: bool,
}

/// Maps a shape through `m` (local EMU space to page pixels).
pub fn place(m: &Affine, x: &Xfrm) -> Placed {
    let c = m.apply(x.off.0 + x.ext.0 / 2.0, x.off.1 + x.ext.1 / 2.0);
    let rot = Affine::rotate(x.rot);
    let u = rot.apply_vec(if x.flip_h { -1.0 } else { 1.0 }, 0.0);
    let v = rot.apply_vec(0.0, if x.flip_v { -1.0 } else { 1.0 });
    let u = m.apply_vec(u.0, u.1);
    let v = m.apply_vec(v.0, v.1);
    let w = u.0.hypot(u.1) * x.ext.0;
    let h = v.0.hypot(v.1) * x.ext.1;
    let mut phi = v.1.atan2(v.0).to_degrees() - 90.0;
    while phi <= -180.0 {
        phi += 360.0;
    }
    while phi > 180.0 {
        phi -= 360.0;
    }
    if phi.abs() < 1e-6 {
        phi = 0.0;
    }
    Placed { x: c.0 - w / 2.0, y: c.1 - h / 2.0, w, h, rot: phi, flip: u.0 * v.1 - u.1 * v.0 < 0.0 }
}

// ---------------------------------------------------------------------------------------
// Custom geometry (a:custGeom) and preset outlines as SVG paths
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct SvgPath {
    /// Path data in EMU (the shape's own coordinate space).
    pub d: String,
    pub fill: bool,
    pub stroke: bool,
}

fn guide(n: &str, w: f64, h: f64) -> f64 {
    if let Ok(v) = n.trim().parse::<f64>() {
        return v;
    }
    match n.trim() {
        "l" | "t" => 0.0,
        "r" | "w" => w,
        "b" | "h" => h,
        "wd2" | "hc" => w / 2.0,
        "hd2" | "vc" => h / 2.0,
        "wd4" => w / 4.0,
        "hd4" => h / 4.0,
        "wd8" => w / 8.0,
        "hd8" => h / 8.0,
        "ss" => w.min(h),
        "ls" => w.max(h),
        _ => 0.0,
    }
}

fn num(v: f64) -> String {
    fmt_num(v as f32)
}

/// Converts the `pathLst` of a custom geometry. Coordinates are scaled from each path's own
/// `w`/`h` space to the shape's extent so that every path shares one view box.
pub fn cust_geom(g: Node, ext: (f64, f64)) -> Vec<SvgPath> {
    let mut out = vec![];
    let Some(list) = child(g, "pathLst") else { return out };
    for p in children(list, "path") {
        let pw = attr_f64(p, "w").filter(|v| *v > 0.0).unwrap_or(ext.0);
        let ph = attr_f64(p, "h").filter(|v| *v > 0.0).unwrap_or(ext.1);
        let (sx, sy) = (if pw > 0.0 { ext.0 / pw } else { 1.0 }, if ph > 0.0 { ext.1 / ph } else { 1.0 });
        let pt = |n: Node| -> (f64, f64) {
            (guide(attr(n, "x").unwrap_or("0"), pw, ph) * sx, guide(attr(n, "y").unwrap_or("0"), pw, ph) * sy)
        };
        let mut d = String::new();
        let mut cur = (0.0, 0.0);
        for cmd in elements(p) {
            let pts: Vec<(f64, f64)> = children(cmd, "pt").map(pt).collect();
            match name(cmd) {
                "moveTo" => {
                    if let Some(&(x, y)) = pts.first() {
                        d.push_str(&format!("M{} {}", num(x), num(y)));
                        cur = (x, y);
                    }
                }
                "lnTo" => {
                    if let Some(&(x, y)) = pts.first() {
                        d.push_str(&format!("L{} {}", num(x), num(y)));
                        cur = (x, y);
                    }
                }
                "quadBezTo" if pts.len() >= 2 => {
                    d.push_str(&format!("Q{} {} {} {}", num(pts[0].0), num(pts[0].1), num(pts[1].0), num(pts[1].1)));
                    cur = pts[1];
                }
                "cubicBezTo" if pts.len() >= 3 => {
                    d.push_str(&format!("C{} {} {} {} {} {}", num(pts[0].0), num(pts[0].1), num(pts[1].0), num(pts[1].1), num(pts[2].0), num(pts[2].1)));
                    cur = pts[2];
                }
                "arcTo" => {
                    let wr = guide(attr(cmd, "wR").unwrap_or("0"), pw, ph) * sx;
                    let hr = guide(attr(cmd, "hR").unwrap_or("0"), pw, ph) * sy;
                    let st = guide(attr(cmd, "stAng").unwrap_or("0"), pw, ph) / 60000.0;
                    let sw = guide(attr(cmd, "swAng").unwrap_or("0"), pw, ph) / 60000.0;
                    if wr > 0.0 && hr > 0.0 && sw != 0.0 {
                        // Visual angles to angles on the ellipse.
                        let param = |deg: f64| {
                            let r = deg.to_radians();
                            (wr * r.sin()).atan2(hr * r.cos())
                        };
                        let t0 = param(st);
                        let t1 = param(st + sw);
                        let center = (cur.0 - wr * t0.cos(), cur.1 - hr * t0.sin());
                        let end = (center.0 + wr * t1.cos(), center.1 + hr * t1.sin());
                        let large = sw.abs() > 180.0;
                        let sweep = sw > 0.0;
                        d.push_str(&format!("A{} {} 0 {} {} {} {}", num(wr), num(hr), u8::from(large), u8::from(sweep), num(end.0), num(end.1)));
                        cur = end;
                    }
                }
                "close" => d.push('Z'),
                _ => {}
            }
        }
        if !d.is_empty() {
            out.push(SvgPath { d, fill: attr(p, "fill") != Some("none"), stroke: attr(p, "stroke") != Some("0") && attr(p, "stroke") != Some("false") });
        }
    }
    out
}

/// Outlines of a few preset shapes, as paths in the shape's own EMU space.
pub fn preset_path(prst: &str, av: &HashMap<String, f64>, w: f64, h: f64) -> Option<SvgPath> {
    let adj = |k: &str, d: f64| av.get(k).copied().unwrap_or(d) / 100000.0;
    let d = match prst {
        "triangle" => {
            let x = w * adj("adj", 50000.0);
            format!("M0 {}L{} 0L{} {}Z", num(h), num(x), num(w), num(h))
        }
        "rtTriangle" => format!("M0 0L{} {}L0 {}Z", num(w), num(h), num(h)),
        "diamond" => format!("M{} 0L{} {}L{} {}L0 {}Z", num(w / 2.0), num(w), num(h / 2.0), num(w / 2.0), num(h), num(h / 2.0)),
        "parallelogram" => {
            let o = w.min(h) * adj("adj", 25000.0);
            format!("M{} 0L{} 0L{} {}L0 {}Z", num(o), num(w), num(w - o), num(h), num(h))
        }
        "trapezoid" => {
            let o = w.min(h) * adj("adj", 25000.0);
            format!("M{} 0L{} 0L{} {}L0 {}Z", num(o), num(w - o), num(w), num(h), num(h))
        }
        "hexagon" => {
            let o = w.min(h) * adj("adj", 25000.0);
            format!("M{} 0L{} 0L{} {}L{} {}L{} {}L0 {}Z", num(o), num(w - o), num(w), num(h / 2.0), num(w - o), num(h), num(o), num(h), num(h / 2.0))
        }
        _ => return None,
    };
    Some(SvgPath { d, fill: true, stroke: true })
}

// ---------------------------------------------------------------------------------------
// SVG output
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Stroke {
    pub color: Color,
    /// Pixels.
    pub width: f64,
    pub dash: Option<String>,
}

impl Stroke {
    fn attrs(&self) -> String {
        let mut s = format!(" stroke=\"#{:02x}{:02x}{:02x}\" stroke-width=\"{}\" vector-effect=\"non-scaling-stroke\" stroke-linejoin=\"round\"", self.color.r, self.color.g, self.color.b, num(self.width));
        if self.color.a != 255 {
            s.push_str(&format!(" stroke-opacity=\"{}\"", num(f64::from(self.color.a) / 255.0)));
        }
        if let Some(d) = self.dash.as_deref().and_then(|d| dash_array(d, self.width)) {
            s.push_str(&format!(" stroke-dasharray=\"{d}\""));
        }
        s
    }
}

fn dash_array(preset: &str, w: f64) -> Option<String> {
    let w = w.max(1.0);
    let pattern: &[f64] = match preset {
        "dot" | "sysDot" => &[1.0, 2.0],
        "dash" | "sysDash" => &[4.0, 3.0],
        "lgDash" => &[8.0, 3.0],
        "dashDot" | "sysDashDot" => &[4.0, 3.0, 1.0, 3.0],
        "lgDashDot" => &[8.0, 3.0, 1.0, 3.0],
        "lgDashDotDot" | "sysDashDotDot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
        _ => return None,
    };
    Some(pattern.iter().map(|p| num(p * w)).collect::<Vec<_>>().join(" "))
}

/// `dash` preset to a CSS border style where one exists.
pub fn border_style(preset: Option<&str>) -> colophon_core::BorderStyle {
    match preset {
        Some("dot" | "sysDot") => colophon_core::BorderStyle::Dotted,
        Some("dash" | "sysDash" | "lgDash" | "dashDot" | "lgDashDot" | "lgDashDotDot" | "sysDashDot" | "sysDashDotDot") => colophon_core::BorderStyle::Dashed,
        _ => colophon_core::BorderStyle::Solid,
    }
}

fn fill_attrs(c: Option<Color>) -> String {
    match c {
        None => " fill=\"none\"".to_string(),
        Some(c) => {
            let mut s = format!(" fill=\"#{:02x}{:02x}{:02x}\"", c.r, c.g, c.b);
            if c.a != 255 {
                s.push_str(&format!(" fill-opacity=\"{}\"", num(f64::from(c.a) / 255.0)));
            }
            s
        }
    }
}

/// An `<svg>` that fills its object. `view` is the coordinate space of `body`.
pub fn svg(view: (f64, f64), flip: bool, shadow: Option<&str>, body: &str, defs: &str) -> String {
    let filter = shadow.map(|f| format!("filter:{f};")).unwrap_or_default();
    let (open, close) = if flip { (format!("<g transform=\"matrix(-1 0 0 1 {} 0)\">", num(view.0)), "</g>") } else { (String::new(), "") };
    format!(
        "<svg viewBox=\"0 0 {} {}\" preserveAspectRatio=\"none\" style=\"display:block;width:100%;height:100%;overflow:visible;{filter}\"{}>{defs}{open}{body}{close}</svg>",
        num(view.0),
        num(view.1),
        " aria-hidden=\"true\""
    )
}

/// SVG for filled/stroked paths.
pub fn paths_svg(paths: &[SvgPath], view: (f64, f64), fill: Option<Color>, stroke: Option<&Stroke>, flip: bool, shadow: Option<&str>) -> String {
    let mut body = String::new();
    for p in paths {
        let f = if p.fill { fill } else { None };
        let s = if p.stroke { stroke.map(Stroke::attrs).unwrap_or_default() } else { String::new() };
        body.push_str(&format!("<path d=\"{}\" fill-rule=\"evenodd\"{}{s}/>", p.d, fill_attrs(f)));
    }
    svg(view, flip, shadow, &body, "")
}

/// SVG for a straight line from the top-left to the bottom-right corner, with optional arrowheads.
/// `flat` says that the width / height of the shape is zero, so the line runs through the middle.
pub fn line_svg(view: (f64, f64), flat: (bool, bool), stroke: &Stroke, head: Option<&(String, String, String)>, tail: Option<&(String, String, String)>, flip: bool, id: &str, shadow: Option<&str>) -> String {
    let mut defs = String::new();
    let mut ends = String::new();
    let mut marker = |which: &str, spec: &(String, String, String), attr_name: &str| {
        let size = |s: &str| match s {
            "sm" => 2.0,
            "lg" => 5.0,
            _ => 3.0,
        };
        let (mw, mh) = (size(&spec.1), size(&spec.2));
        let col = format!("#{:02x}{:02x}{:02x}", stroke.color.r, stroke.color.g, stroke.color.b);
        let shape = match spec.0.as_str() {
            "oval" => format!("<circle cx=\"5\" cy=\"5\" r=\"5\" fill=\"{col}\"/>"),
            "diamond" => format!("<path d=\"M5 0L10 5L5 10L0 5Z\" fill=\"{col}\"/>"),
            "stealth" => format!("<path d=\"M0 0L10 5L0 10L3 5Z\" fill=\"{col}\"/>"),
            "arrow" => format!("<path d=\"M0 0L10 5L0 10\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.6\"/>"),
            _ => format!("<path d=\"M0 0L10 5L0 10Z\" fill=\"{col}\"/>"),
        };
        defs.push_str(&format!(
            "<marker id=\"{id}-{which}\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"{}\" markerHeight=\"{}\" markerUnits=\"strokeWidth\" orient=\"auto-start-reverse\" overflow=\"visible\">{shape}</marker>",
            num(mw),
            num(mh)
        ));
        ends.push_str(&format!(" {attr_name}=\"url(#{id}-{which})\""));
    };
    if let Some(h) = head {
        marker("h", h, "marker-start");
    }
    if let Some(t) = tail {
        marker("t", t, "marker-end");
    }
    let (x1, x2) = if flat.0 { (view.0 / 2.0, view.0 / 2.0) } else { (0.0, view.0) };
    let (y1, y2) = if flat.1 { (view.1 / 2.0, view.1 / 2.0) } else { (0.0, view.1) };
    let body = format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" fill=\"none\"{}{ends}/>", num(x1), num(y1), num(x2), num(y2), stroke.attrs());
    // The stroke does not scale (vector-effect), so the EMU view box only places the end points.
    svg(view, flip, shadow, &body, &format!("<defs>{defs}</defs>"))
}

/// Shadow as a CSS `filter` value (follows the shape's outline, unlike `box-shadow`).
pub fn drop_shadow(dx: f64, dy: f64, blur: f64, c: Color) -> String {
    format!("drop-shadow({}px {}px {}px {})", num(dx), num(dy), num(blur / 2.0), c.css())
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    fn px(k: f64) -> Affine {
        Affine::scale(k, k)
    }

    #[test]
    fn plain_shapes_scale_into_pixels() {
        let x = Xfrm { off: (95250.0, 190500.0), ext: (952500.0, 476250.0), ..Default::default() };
        let p = place(&px(1.0 / 9525.0), &x);
        assert_eq!((p.x, p.y, p.w, p.h, p.rot, p.flip), (10.0, 20.0, 100.0, 50.0, 0.0, false));
    }

    #[test]
    fn rotation_keeps_the_centre() {
        let x = Xfrm { off: (0.0, 0.0), ext: (952500.0, 476250.0), rot: 90.0, ..Default::default() };
        let p = place(&px(1.0 / 9525.0), &x);
        assert_eq!((p.x + p.w / 2.0, p.y + p.h / 2.0), (50.0, 25.0));
        assert_eq!((p.w, p.h, p.rot), (100.0, 50.0, 90.0));
    }

    #[test]
    fn flips_become_a_mirror_and_a_rotation() {
        let h = place(&px(1.0), &Xfrm { ext: (10.0, 10.0), flip_h: true, ..Default::default() });
        assert!(h.flip && h.rot == 0.0);
        let v = place(&px(1.0), &Xfrm { ext: (10.0, 10.0), flip_v: true, ..Default::default() });
        assert!(v.flip && v.rot == 180.0, "flipV is a mirror plus a half turn: {v:?}");
    }

    #[test]
    fn group_children_are_scaled_and_rotated_with_the_group() {
        // A group at (100,100) sized 200x200 whose children live in a 100x100 space, turned 90 degrees.
        let g = Xfrm { off: (100.0, 100.0), ext: (200.0, 200.0), ch_off: (0.0, 0.0), ch_ext: (100.0, 100.0), rot: 90.0, ..Default::default() };
        let m = Affine::IDENTITY.after(&g.group_map());
        // A 10x10 child at the group's top-left corner ends up at the top-right after a clockwise quarter turn.
        let p = place(&m, &Xfrm { off: (0.0, 0.0), ext: (10.0, 10.0), ..Default::default() });
        assert!((p.w - 20.0).abs() < 1e-9 && (p.h - 20.0).abs() < 1e-9);
        assert!((p.x + p.w / 2.0 - 290.0).abs() < 1e-9, "centre x {}", p.x + p.w / 2.0);
        assert!((p.y + p.h / 2.0 - 110.0).abs() < 1e-9, "centre y {}", p.y + p.h / 2.0);
        assert_eq!(p.rot, 90.0);
    }

    #[test]
    fn nested_groups_compose() {
        let outer = Xfrm { off: (10.0, 10.0), ext: (100.0, 100.0), ch_off: (0.0, 0.0), ch_ext: (100.0, 100.0), ..Default::default() };
        let inner = Xfrm { off: (20.0, 20.0), ext: (50.0, 50.0), ch_off: (0.0, 0.0), ch_ext: (100.0, 100.0), ..Default::default() };
        let m = Affine::IDENTITY.after(&outer.group_map()).after(&inner.group_map());
        let p = place(&m, &Xfrm { off: (40.0, 40.0), ext: (20.0, 20.0), ..Default::default() });
        // inner scales by 0.5 and shifts by 20, outer shifts by 10.
        assert_eq!((p.x, p.y, p.w, p.h), (50.0, 50.0, 10.0, 10.0));
    }

    #[test]
    fn custom_geometry_becomes_one_view_box() {
        let doc = Document::parse(
            r#"<a:custGeom xmlns:a="a"><a:pathLst><a:path w="100" h="50"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="100" y="0"/></a:lnTo><a:cubicBezTo><a:pt x="100" y="25"/><a:pt x="50" y="50"/><a:pt x="0" y="50"/></a:cubicBezTo><a:close/></a:path></a:pathLst></a:custGeom>"#,
        )
        .unwrap();
        let paths = cust_geom(doc.root_element(), (1000.0, 500.0));
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].d, "M0 0L1000 0C1000 250 500 500 0 500Z");
        assert!(paths[0].fill && paths[0].stroke);
    }

    #[test]
    fn arcs_end_where_the_sweep_says() {
        let doc = Document::parse(r#"<a:custGeom xmlns:a="a"><a:pathLst><a:path w="100" h="100"><a:moveTo><a:pt x="100" y="50"/></a:moveTo><a:arcTo wR="50" hR="50" stAng="0" swAng="5400000"/></a:path></a:pathLst></a:custGeom>"#).unwrap();
        let p = cust_geom(doc.root_element(), (100.0, 100.0));
        // A quarter turn clockwise from the right-hand side ends at the bottom.
        assert_eq!(p[0].d, "M100 50A50 50 0 0 1 50 100");
    }

    #[test]
    fn preset_outlines_and_dashes() {
        let p = preset_path("diamond", &HashMap::new(), 100.0, 50.0).unwrap();
        assert_eq!(p.d, "M50 0L100 25L50 50L0 25Z");
        assert!(preset_path("star5", &HashMap::new(), 1.0, 1.0).is_none());
        assert_eq!(dash_array("dash", 2.0).as_deref(), Some("8 6"));
        assert_eq!(dash_array("solid", 2.0), None);
    }

    #[test]
    fn line_svg_carries_arrowheads() {
        let s = line_svg((100.0, 50.0), (false, false), &Stroke { color: Color::BLACK, width: 2.0, dash: None }, None, Some(&("triangle".into(), "med".into(), "med".into())), false, "o1", None);
        assert!(s.contains("marker-end=\"url(#o1-t)\"") && s.contains("<marker id=\"o1-t\""), "{s}");
        assert!(!s.contains("marker-start"));
        let normalised = colophon_core::xhtml::normalize_fragment(&s);
        assert!(normalised.contains("xmlns=\"http://www.w3.org/2000/svg\""), "{normalised}");
        assert!(normalised.contains("viewBox="), "{normalised}");
    }
}
