//! Drawable geometry and shape outlines.
//!
//! Every drawable (`TSD.DrawableArchive`) has a frame (`position`, `size`, `angle`). Shapes carry a
//! path source: a rounded rectangle, a polygon, an arrow, or a Bezier outline. Rectangles, rounded
//! rectangles and ellipses become native Colophon shapes; any other outline is drawn as an inline
//! SVG (an HTML object), which keeps its look but not its editability.

use super::proto::Msg;
use colophon_core::geom::{Color, fmt_num};

/// A drawable's frame in its parent's coordinate space (the slide, or the parent group).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geo {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Degrees, counter-clockwise as Keynote shows them.
    pub angle: f32,
}

pub fn geometry(drawable: &Msg) -> Option<Geo> {
    let g = drawable.msg(1)?;
    let (x, y) = g.pair(1).unwrap_or((0.0, 0.0));
    let (w, h) = g.pair(2).unwrap_or((0.0, 0.0));
    Some(Geo { x, y, w, h, angle: g.f32(4).unwrap_or(0.0) })
}

/// The CSS rotation (clockwise degrees, -180..180) for a Keynote angle.
pub fn css_rotation(angle: f32) -> f32 {
    let mut r = -angle % 360.0;
    if r > 180.0 {
        r -= 360.0;
    } else if r < -180.0 {
        r += 360.0;
    }
    if r.abs() < 0.01 { 0.0 } else { r }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outline {
    Rect,
    /// Corner radius in frame pixels.
    RoundRect(f32),
    Ellipse,
    /// Anything else: an SVG path; `bbox` (x, y, w, h) is its tight bounding box, which Keynote
    /// stretches over the shape's frame (`flip` = mirrored x / y).
    Path { d: String, bbox: (f32, f32, f32, f32), closed: bool, flip: (bool, bool) },
    /// Could not be read (an editable path with no cached outline, a callout, ...): drawn as a rectangle.
    Unknown(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

fn segments(path: &Msg) -> Vec<Seg> {
    let mut out = vec![];
    for e in path.msgs(1) {
        let pts: Vec<(f32, f32)> = e.msgs(2).iter().map(|p| (p.f32(1).unwrap_or(0.0), p.f32(2).unwrap_or(0.0))).collect();
        match (e.u64(1), pts.as_slice()) {
            (Some(1), [p, ..]) => out.push(Seg::Move(p.0, p.1)),
            (Some(2), [p, ..]) => out.push(Seg::Line(p.0, p.1)),
            (Some(3), [c, p, ..]) => out.push(Seg::Quad(c.0, c.1, p.0, p.1)),
            (Some(4), [c1, c2, p, ..]) => out.push(Seg::Cubic(c1.0, c1.1, c2.0, c2.1, p.0, p.1)),
            (Some(5), _) => out.push(Seg::Close),
            _ => {}
        }
    }
    out
}

fn near(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn classify(segs: &[Seg], bb: (f32, f32, f32, f32)) -> Option<Outline> {
    let (bx, by, nw, nh) = bb;
    // Drop a trailing stray moveTo (Keynote writes one after closeSubpath).
    let mut s = segs.to_vec();
    while matches!(s.last(), Some(Seg::Move(..))) {
        s.pop();
    }
    // Rectangle: move + 3 or 4 lines (+ close), every point a corner of the points' own bounding box
    // (the stored natural size is not always the extent of the path).
    if matches!(s.first(), Some(Seg::Move(..))) && s.len() >= 4 {
        let mut pts = vec![];
        let mut ok = true;
        for seg in &s {
            match seg {
                Seg::Move(x, y) | Seg::Line(x, y) => pts.push((*x, *y)),
                Seg::Close => {}
                _ => ok = false,
            }
        }
        if ok && (pts.len() == 4 || pts.len() == 5) {
            let (x0, x1) = pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
            let (y0, y1) = pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
            let tol = ((x1 - x0).max(y1 - y0) * 0.005).max(0.05);
            if pts.iter().all(|(x, y)| (near(*x, x0, tol) || near(*x, x1, tol)) && (near(*y, y0, tol) || near(*y, y1, tol))) {
                return Some(Outline::Rect);
            }
        }
    }
    // Ellipse: four Bezier curves whose end points lie on the ellipse inscribed in the natural size.
    let curves: Vec<&Seg> = s.iter().filter(|x| matches!(x, Seg::Cubic(..))).collect();
    if curves.len() == 4 && nw > 0.0 && nh > 0.0 && s.iter().all(|x| matches!(x, Seg::Move(..) | Seg::Cubic(..) | Seg::Close)) {
        let on_ellipse = |x: f32, y: f32| {
            let (u, v) = ((x - bx - nw / 2.0) / (nw / 2.0), (y - by - nh / 2.0) / (nh / 2.0));
            (u * u + v * v - 1.0).abs() < 0.08
        };
        if curves.iter().all(|c| if let Seg::Cubic(.., x, y) = c { on_ellipse(*x, *y) } else { false }) {
            return Some(Outline::Ellipse);
        }
    }
    None
}

/// Tight bounding box `(x, y, w, h)` of a path (curves are sampled), never degenerate.
fn bbox(segs: &[Seg]) -> (f32, f32, f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut add = |x: f32, y: f32| {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    };
    let mut cur = (0.0f32, 0.0f32);
    for s in segs {
        match *s {
            Seg::Move(x, y) | Seg::Line(x, y) => {
                add(x, y);
                cur = (x, y);
            }
            Seg::Quad(cx, cy, x, y) => {
                for i in 0..=16 {
                    let t = i as f32 / 16.0;
                    let u = 1.0 - t;
                    add(u * u * cur.0 + 2.0 * u * t * cx + t * t * x, u * u * cur.1 + 2.0 * u * t * cy + t * t * y);
                }
                cur = (x, y);
            }
            Seg::Cubic(a, b, c, d, x, y) => {
                for i in 0..=24 {
                    let t = i as f32 / 24.0;
                    let u = 1.0 - t;
                    add(u * u * u * cur.0 + 3.0 * u * u * t * a + 3.0 * u * t * t * c + t * t * t * x, u * u * u * cur.1 + 3.0 * u * u * t * b + 3.0 * u * t * t * d + t * t * t * y);
                }
                cur = (x, y);
            }
            Seg::Close => {}
        }
    }
    if x0 > x1 {
        return (0.0, 0.0, 1.0, 1.0);
    }
    let (mut w, mut h) = (x1 - x0, y1 - y0);
    if w < 0.01 {
        x0 -= 0.5;
        w = 1.0;
    }
    if h < 0.01 {
        y0 -= 0.5;
        h = 1.0;
    }
    (x0, y0, w, h)
}

fn svg_d(segs: &[Seg]) -> (String, bool) {
    let mut d = String::new();
    let mut closed = false;
    for s in segs {
        match s {
            Seg::Move(x, y) => d.push_str(&format!("M{} {}", fmt_num(*x), fmt_num(*y))),
            Seg::Line(x, y) => d.push_str(&format!("L{} {}", fmt_num(*x), fmt_num(*y))),
            Seg::Quad(cx, cy, x, y) => d.push_str(&format!("Q{} {} {} {}", fmt_num(*cx), fmt_num(*cy), fmt_num(*x), fmt_num(*y))),
            Seg::Cubic(a, b, c, e, x, y) => d.push_str(&format!("C{} {} {} {} {} {}", fmt_num(*a), fmt_num(*b), fmt_num(*c), fmt_num(*e), fmt_num(*x), fmt_num(*y))),
            Seg::Close => {
                d.push('Z');
                closed = true;
            }
        }
    }
    (d, closed)
}

/// Subpaths of an editable path: nodes with in/out control points joined by cubic curves.
fn editable_segments(e: &Msg) -> Vec<Seg> {
    let pt = |m: &Msg, n: u32| m.pair(n).unwrap_or((0.0, 0.0));
    let mut out = vec![];
    for sp in e.msgs(1) {
        let nodes = sp.msgs(1);
        if nodes.len() < 2 {
            continue;
        }
        let first = pt(&nodes[0], 2);
        out.push(Seg::Move(first.0, first.1));
        let join = |out: &mut Vec<Seg>, a: &Msg, b: &Msg| {
            let (oc, ic, p) = (pt(a, 3), pt(b, 1), pt(b, 2));
            out.push(if oc == pt(a, 2) && ic == p { Seg::Line(p.0, p.1) } else { Seg::Cubic(oc.0, oc.1, ic.0, ic.1, p.0, p.1) });
        };
        for w in nodes.windows(2) {
            join(&mut out, &w[0], &w[1]);
        }
        if sp.bool(2) == Some(true) {
            join(&mut out, &nodes[nodes.len() - 1], &nodes[0]);
            out.push(Seg::Close);
        }
    }
    out
}

/// An arrow outline in a `w` x `h` box (`kind`: 0 left single, 1 right single, 10 double).
fn arrow_path(kind: u64, nw: f32, nh: f32, head: f32) -> Vec<Seg> {
    let shaft_top = nh * 0.3;
    let shaft_bot = nh * 0.7;
    let hd = head.clamp(1.0, nw * 0.9);
    match kind {
        0 => vec![Seg::Move(0.0, nh / 2.0), Seg::Line(hd, 0.0), Seg::Line(hd, shaft_top), Seg::Line(nw, shaft_top), Seg::Line(nw, shaft_bot), Seg::Line(hd, shaft_bot), Seg::Line(hd, nh), Seg::Close],
        10 => vec![
            Seg::Move(0.0, nh / 2.0),
            Seg::Line(hd, 0.0),
            Seg::Line(hd, shaft_top),
            Seg::Line(nw - hd, shaft_top),
            Seg::Line(nw - hd, 0.0),
            Seg::Line(nw, nh / 2.0),
            Seg::Line(nw - hd, nh),
            Seg::Line(nw - hd, shaft_bot),
            Seg::Line(hd, shaft_bot),
            Seg::Line(hd, nh),
            Seg::Close,
        ],
        _ => vec![Seg::Move(nw, nh / 2.0), Seg::Line(nw - hd, 0.0), Seg::Line(nw - hd, shaft_top), Seg::Line(0.0, shaft_top), Seg::Line(0.0, shaft_bot), Seg::Line(nw - hd, shaft_bot), Seg::Line(nw - hd, nh), Seg::Close],
    }
}

fn polygon(sides: usize, nw: f32, nh: f32) -> Vec<Seg> {
    let n = sides.clamp(3, 24);
    let (cx, cy) = (nw / 2.0, nh / 2.0);
    let mut v = vec![];
    for i in 0..n {
        let a = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / n as f32;
        let p = (cx + cx * a.cos(), cy + cy * a.sin());
        v.push(if i == 0 { Seg::Move(p.0, p.1) } else { Seg::Line(p.0, p.1) });
    }
    v.push(Seg::Close);
    v
}

fn star(nw: f32, nh: f32, points: usize) -> Vec<Seg> {
    let n = points.clamp(3, 24);
    let (cx, cy) = (nw / 2.0, nh / 2.0);
    let mut v = vec![];
    for i in 0..n * 2 {
        let r = if i % 2 == 0 { 1.0 } else { 0.42 };
        let a = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / n as f32;
        let p = (cx + cx * r * a.cos(), cy + cy * r * a.sin());
        v.push(if i == 0 { Seg::Move(p.0, p.1) } else { Seg::Line(p.0, p.1) });
    }
    v.push(Seg::Close);
    v
}

/// The outline described by a `TSD.PathSourceArchive` for a frame of `w` x `h`.
pub fn outline(src: &Msg, w: f32, h: f32) -> Outline {
    let flip = (src.bool(1).unwrap_or(false), src.bool(2).unwrap_or(false));
    let finish = |segs: Vec<Seg>| -> Outline {
        let bb = bbox(&segs);
        if let Some(o) = classify(&segs, bb) {
            return o;
        }
        let (d, closed) = svg_d(&segs);
        Outline::Path { d, bbox: bb, closed, flip }
    };
    if let Some(b) = src.msg(5) {
        let segs = b.msg(3).map(|p| segments(&p)).unwrap_or_default();
        if segs.is_empty() {
            return Outline::Unknown("empty path");
        }
        return finish(segs);
    }
    if let Some(c) = src.msg(7) {
        let b = c.msg(1).unwrap_or_default();
        let segs = b.msg(3).map(|p| segments(&p)).unwrap_or_default();
        if segs.is_empty() {
            return Outline::Unknown("empty connection line");
        }
        return finish(segs);
    }
    if let Some(s) = src.msg(4) {
        let natural = s.pair(3).unwrap_or((w, h));
        let scalar = s.f32(2).unwrap_or(0.0);
        return match s.u64(1).unwrap_or(0) {
            0 => {
                if scalar <= 0.5 {
                    Outline::Rect
                } else {
                    Outline::RoundRect(scalar.min(w.min(h) / 2.0))
                }
            }
            1 => finish(polygon(scalar.round().max(3.0) as usize, natural.0, natural.1)),
            _ => Outline::Unknown("chevron"),
        };
    }
    if let Some(p) = src.msg(3) {
        let natural = p.pair(3).unwrap_or((w, h));
        let kind = p.u64(1).unwrap_or(0);
        let head = p.pair(2).map_or(natural.1 * 0.5, |pt| if kind == 0 { pt.0 } else { natural.0 - pt.0 });
        return match kind {
            0 | 1 | 10 => finish(arrow_path(kind, natural.0, natural.1, head)),
            100 => finish(star(natural.0, natural.1, p.pair(2).map_or(5, |pt| pt.0.round() as usize))),
            _ => Outline::Unknown("point shape"),
        };
    }
    if src.has(6) {
        return Outline::Unknown("callout");
    }
    if let Some(e) = src.msg(8) {
        let segs = editable_segments(&e);
        if segs.is_empty() {
            return Outline::Unknown("empty editable path");
        }
        return finish(segs);
    }
    Outline::Rect
}

/// Inline SVG for a path outline. `fill` of `None` means unfilled; `stroke` is `(colour, width, dash)`.
pub fn svg(d: &str, bbox: (f32, f32, f32, f32), flip: (bool, bool), fill: Option<Color>, stroke: Option<(Color, f32, &str)>, closed: bool, shadow: Option<&colophon_core::Shadow>) -> String {
    let (bx, by, bw, bh) = bbox;
    let transform = (flip.0 || flip.1).then(|| {
        let (sx, sy) = (if flip.0 { -1 } else { 1 }, if flip.1 { -1 } else { 1 });
        // Mirror about the centre of the box.
        let (tx, ty) = (if flip.0 { 2.0 * bx + bw } else { 0.0 }, if flip.1 { 2.0 * by + bh } else { 0.0 });
        format!(" transform=\"translate({} {}) scale({sx} {sy})\"", fmt_num(tx), fmt_num(ty))
    });
    let fill_attr = match fill.filter(|_| closed) {
        Some(c) => format!("fill=\"{}\"", c.css()),
        None => "fill=\"none\"".to_string(),
    };
    let stroke_attr = match stroke {
        Some((c, w, dash)) => format!(" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" vector-effect=\"non-scaling-stroke\"{dash}", c.css(), fmt_num(w)),
        None => String::new(),
    };
    // The shadow follows the drawn outline (a box-shadow would outline the rectangle instead).
    let filter = shadow.map(|s| format!(";filter:drop-shadow({}px {}px {}px {})", fmt_num(s.dx), fmt_num(s.dy), fmt_num(s.blur / 2.0), s.color.css())).unwrap_or_default();
    format!(
        "<svg viewBox=\"{} {} {} {}\" width=\"100%\" height=\"100%\" preserveAspectRatio=\"none\" style=\"overflow:visible;display:block{filter}\"><path d=\"{}\" {fill_attr}{stroke_attr}{}/></svg>",
        fmt_num(bx),
        fmt_num(by),
        fmt_num(bw),
        fmt_num(bh),
        d,
        transform.unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::super::proto::tests::*;
    use super::*;

    fn point(x: f32, y: f32) -> Vec<u8> {
        let mut p = field_f32(1, x);
        p.extend(field_f32(2, y));
        p
    }
    fn element(t: u64, pts: &[(f32, f32)]) -> Vec<u8> {
        let mut e = field_varint(1, t);
        for (x, y) in pts {
            e.extend(field_bytes(2, &point(*x, *y)));
        }
        field_bytes(1, &e)
    }
    fn bezier_source(elements: Vec<u8>, w: f32, h: f32) -> Vec<u8> {
        let mut b = field_bytes(2, &point(w, h));
        b.extend(field_bytes(3, &elements));
        field_bytes(5, &b)
    }

    #[test]
    fn rectangles_ellipses_and_free_paths_are_told_apart() {
        let mut rect = vec![];
        for (t, p) in [(1, (0.0, 0.0)), (2, (100.0, 0.0)), (2, (100.0, 50.0)), (2, (0.0, 50.0))] {
            rect.extend(element(t, &[p]));
        }
        rect.extend(element(5, &[]));
        rect.extend(element(1, &[(0.0, 0.0)]));
        let src = bezier_source(rect, 100.0, 50.0);
        assert_eq!(outline(&Msg::parse(&src).unwrap(), 100.0, 50.0), Outline::Rect);

        let k = 0.5523;
        let (w, h) = (100.0f32, 60.0f32);
        let mut oval = element(1, &[(w / 2.0, 0.0)]);
        oval.extend(element(4, &[(w / 2.0 + k * w / 2.0, 0.0), (w, h / 2.0 - k * h / 2.0), (w, h / 2.0)]));
        oval.extend(element(4, &[(w, h / 2.0 + k * h / 2.0), (w / 2.0 + k * w / 2.0, h), (w / 2.0, h)]));
        oval.extend(element(4, &[(w / 2.0 - k * w / 2.0, h), (0.0, h / 2.0 + k * h / 2.0), (0.0, h / 2.0)]));
        oval.extend(element(4, &[(0.0, h / 2.0 - k * h / 2.0), (w / 2.0 - k * w / 2.0, 0.0), (w / 2.0, 0.0)]));
        oval.extend(element(5, &[]));
        let src = bezier_source(oval, w, h);
        assert_eq!(outline(&Msg::parse(&src).unwrap(), w, h), Outline::Ellipse);

        let mut tri = element(1, &[(0.0, 50.0)]);
        tri.extend(element(2, &[(50.0, 0.0)]));
        tri.extend(element(2, &[(100.0, 50.0)]));
        tri.extend(element(5, &[]));
        let src = bezier_source(tri, 100.0, 50.0);
        match outline(&Msg::parse(&src).unwrap(), 100.0, 50.0) {
            Outline::Path { d, bbox, closed, flip } => {
                assert_eq!(flip, (false, false));
                assert_eq!(d, "M0 50L50 0L100 50Z");
                assert_eq!(bbox, (0.0, 0.0, 100.0, 50.0));
                assert!(closed);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_circle_stored_with_end_points_at_45_degrees_is_an_ellipse() {
        // Taken from a Keynote label circle: 160 x 157, curves end on the diagonals.
        let pts: [[(f32, f32); 3]; 4] = [
            [(167.81, 53.65), (167.81, 103.35), (136.57, 134.01)],
            [(105.33, 164.66), (54.67, 164.66), (23.43, 134.01)],
            [(-7.81, 103.35), (-7.81, 53.65), (23.43, 22.99)],
            [(54.67, -7.66), (105.33, -7.66), (136.57, 22.99)],
        ];
        let mut path = element(1, &[(136.57, 22.99)]);
        for c in pts {
            path.extend(element(4, &c));
        }
        path.extend(element(5, &[]));
        let src = bezier_source(path, 160.0, 157.0);
        assert_eq!(outline(&Msg::parse(&src).unwrap(), 160.0, 157.0), Outline::Ellipse);
    }

    #[test]
    fn the_stock_oval_is_stretched_over_its_frame() {
        // Keynote's oval is a 0..100 path whose stored natural size is the (larger) frame size.
        let mut path = element(1, &[(85.36, 14.64)]);
        path.extend(element(4, &[(104.88, 34.17), (104.88, 65.83), (85.36, 85.36)]));
        path.extend(element(4, &[(65.83, 104.88), (34.17, 104.88), (14.64, 85.36)]));
        path.extend(element(4, &[(-4.88, 65.83), (-4.88, 34.17), (14.64, 14.64)]));
        path.extend(element(4, &[(34.17, -4.88), (65.83, -4.88), (85.36, 14.64)]));
        path.extend(element(5, &[]));
        let src = bezier_source(path, 156.5, 156.5);
        assert_eq!(outline(&Msg::parse(&src).unwrap(), 156.5, 156.5), Outline::Ellipse);
    }

    #[test]
    fn a_free_path_uses_its_tight_box_as_viewbox() {
        let mut path = element(1, &[(10.0, 20.0)]);
        path.extend(element(2, &[(60.0, 20.0)]));
        path.extend(element(2, &[(35.0, 80.0)]));
        path.extend(element(5, &[]));
        let src = bezier_source(path, 500.0, 500.0);
        match outline(&Msg::parse(&src).unwrap(), 50.0, 60.0) {
            Outline::Path { bbox, .. } => assert_eq!(bbox, (10.0, 20.0, 50.0, 60.0)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_rectangle_whose_natural_size_differs_from_its_points_is_still_a_rectangle() {
        let mut rect = vec![];
        for (t, p) in [(1, (0.0, 0.0)), (2, (1043.8, 0.0)), (2, (1043.8, 780.7)), (2, (0.0, 780.7))] {
            rect.extend(element(t, &[p]));
        }
        rect.extend(element(5, &[]));
        let src = bezier_source(rect, 901.5, 731.4);
        assert_eq!(outline(&Msg::parse(&src).unwrap(), 901.5, 731.4), Outline::Rect);
    }

    #[test]
    fn editable_paths_become_curves_and_lines() {
        let node = |ic: (f32, f32), p: (f32, f32), oc: (f32, f32)| {
            let mut n = field_bytes(1, &point(ic.0, ic.1));
            n.extend(field_bytes(2, &point(p.0, p.1)));
            n.extend(field_bytes(3, &point(oc.0, oc.1)));
            n.extend(field_varint(4, 0));
            field_bytes(1, &n)
        };
        let mut sub = node((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
        sub.extend(node((10.0, 0.0), (10.0, 0.0), (10.0, 0.0)));
        sub.extend(node((5.0, 10.0), (5.0, 10.0), (5.0, 10.0)));
        sub.extend(field_varint(2, 1));
        let mut e = field_bytes(1, &sub);
        e.extend(field_bytes(2, &point(10.0, 10.0)));
        let src = field_bytes(8, &e);
        match outline(&Msg::parse(&src).unwrap(), 10.0, 10.0) {
            Outline::Path { d, closed, .. } => {
                assert_eq!(d, "M0 0L10 0L5 10L0 0Z");
                assert!(closed);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rounded_rectangles_keep_their_radius() {
        let mut s = field_varint(1, 0);
        s.extend(field_f32(2, 12.0));
        s.extend(field_bytes(3, &point(200.0, 100.0)));
        let src = field_bytes(4, &s);
        assert_eq!(outline(&Msg::parse(&src).unwrap(), 200.0, 100.0), Outline::RoundRect(12.0));
        // The radius never exceeds half the short side.
        assert_eq!(outline(&Msg::parse(&src).unwrap(), 200.0, 10.0), Outline::RoundRect(5.0));
    }

    #[test]
    fn rotation_is_clockwise_in_css() {
        assert_eq!(css_rotation(0.0), 0.0);
        assert_eq!(css_rotation(90.0), -90.0);
        assert!((css_rotation(338.2) - 21.8).abs() < 0.01);
        assert!((css_rotation(4.0) + 4.0).abs() < 0.01);
    }

    #[test]
    fn exported_svg_is_well_formed_xml() {
        // The exporter serialises embedded HTML as XML: html5ever adds the SVG namespace itself, so a
        // hand-written xmlns attribute would come out as ":xmlns" and break the page.
        let s = svg("M0 0L10 0L5 5Z", (0.0, 0.0, 10.0, 5.0), (false, true), Some(Color::WHITE), Some((Color::BLACK, 1.0, " stroke-dasharray=\"8 5\"")), true, None);
        let xhtml = colophon_core::xhtml::normalize_fragment(&s);
        let doc = roxmltree::Document::parse(&xhtml).unwrap_or_else(|e| panic!("{e}: {xhtml}"));
        assert_eq!(doc.root_element().tag_name().namespace(), Some("http://www.w3.org/2000/svg"));
        assert!(xhtml.contains("<path"), "{xhtml}");
    }

    #[test]
    fn svg_applies_flips_and_strokes() {
        let s = svg("M0 0L10 0", (0.0, 0.0, 10.0, 5.0), (true, false), None, Some((Color::BLACK, 2.0, "")), false, None);
        assert!(s.contains("viewBox=\"0 0 10 5\""));
        assert!(s.contains("transform=\"translate(10 0) scale(-1 1)\""), "{s}");
        assert!(s.contains("fill=\"none\"") && s.contains("stroke-width=\"2\""));
        let shadow = colophon_core::Shadow { color: Color::rgba(0, 0, 0, 128), dx: 3.0, dy: 4.0, blur: 6.0, spread: 0.0 };
        let s = svg("M0 0L10 0", (0.0, 0.0, 10.0, 5.0), (false, false), None, None, false, Some(&shadow));
        assert!(s.contains("filter:drop-shadow(3px 4px 3px rgba(0,0,0,0.502))"), "{s}");
    }
}
