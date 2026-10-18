//! Page items (frames, shapes, pictures, groups, buttons) turned into Colophon objects.
//!
//! Everything is computed in *spread space* first (points scaled to px): the object's frame is
//! the item's path bounds pushed through its accumulated `ItemTransform`, with the rotation
//! pulled out. Placing an object on a page is then just a translation. Items whose transform
//! is not a plain rotation + scale (skew, mirror) and shapes that are not rectangles or
//! ellipses become inline SVG, with the transform baked into the path, so they stay exact.

use super::affine::{Affine, Bounds};
use super::color::Paint;
use super::package::{base64_decode, sniff_ext};
use super::styles::{Kids, Props, kids_of, props_of};
use super::text::Slot;
use super::{Behavior, Shared, State};
use colophon_core::geom::{Color, Rect, fmt_num};
use colophon_core::*;
use roxmltree::Node;
use std::fmt::Write;

pub(crate) const ITEMS: &[&str] = &["Rectangle", "Oval", "Polygon", "GraphicLine", "TextFrame", "Group", "Button", "MultiStateObject"];

/// Page items we know exist but cannot convert.
const UNSUPPORTED_ITEMS: &[&str] = &["EPSText", "CheckBox", "ComboBox", "ListBox", "RadioButton", "SignatureField", "TextBox", "FormField", "Flex"];

pub(crate) fn is_item(name: &str) -> bool {
    ITEMS.contains(&name)
}

#[derive(Clone)]
pub(crate) struct Ctx {
    /// Inner space of the parent -> spread space, in points.
    pub xf: Affine,
    pub hidden: bool,
    pub opacity: f64,
    pub tags: Vec<String>,
    pub locked: bool,
}

impl Ctx {
    pub fn root() -> Ctx {
        Ctx { xf: Affine::IDENTITY, hidden: false, opacity: 1.0, tags: vec![], locked: false }
    }

    /// Context for the contents of item `n` (also the context the item itself is drawn in).
    pub fn enter(&self, sh: &Shared, n: Node) -> Ctx {
        let mut c = self.clone();
        c.xf = Affine::parse(n.attribute("ItemTransform")).then(&self.xf);
        if n.attribute("Visible") == Some("false") || n.attribute("ItemLayer").is_some_and(|l| sh.layers.get(l) == Some(&false)) {
            c.hidden = true;
        }
        if n.attribute("Locked") == Some("true") {
            c.locked = true;
        }
        if n.tag_name().name() == "Group" {
            let k = kids_of(n);
            if let Some(o) = k.get("BlendingSetting").and_then(|b| b.get("Opacity")).and_then(|v| v.parse::<f64>().ok()) {
                c.opacity *= (o / 100.0).clamp(0.0, 1.0);
            }
            let name = n.attribute("Name").filter(|s| !s.is_empty() && !s.starts_with("$ID/")).map(slug).filter(|s| !s.is_empty());
            c.tags.push(match name {
                Some(nm) => format!("group-{nm}"),
                None => format!("group-{}", slug(n.attribute("Self").unwrap_or("x"))),
            });
        }
        c
    }
}

pub(crate) fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

/// An object ready to be put on a page: frame in spread-space px.
pub(crate) struct Placed {
    pub obj: Object,
    pub b: Bounds,
    /// Self of the IDML item (master items overridden on a page are matched by it).
    pub src: String,
    pub is_text: bool,
}

/// Visits every leaf item below `parent`, descending into groups.
pub(crate) fn walk_items(sh: &Shared, st: &mut State, parent: Node, ctx: &Ctx, visit: &mut dyn FnMut(&mut State, Node, &Ctx)) {
    for n in parent.children().filter(|c| c.is_element()) {
        let name = n.tag_name().name();
        if !is_item(name) {
            if UNSUPPORTED_ITEMS.contains(&name) {
                st.unsupported(format!("{name} (interactive form field or similar)"));
            }
            continue;
        }
        let c = ctx.enter(sh, n);
        match name {
            "Group" => {
                if let (Some(id), Some(tag)) = (n.attribute("Self"), c.tags.last()) {
                    // Buttons that show or hide a group address it through its tag.
                    st.targets.entry(id.to_string()).or_insert_with(|| Target::Tag(tag.clone()));
                }
                walk_items(sh, st, n, &c, visit)
            }
            "MultiStateObject" => {
                // Only the first state is kept.
                st.report.unsupported.entry("multi-state object (kept first state)".into()).and_modify(|n| *n += 1).or_insert(1);
                let first = n.descendants().find(|d| d.is_element() && d.tag_name().name() == "State").unwrap_or(n);
                walk_items(sh, st, first, &c, visit);
            }
            _ => visit(st, n, &c),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub(crate) struct Pt {
    pub a: (f64, f64),
    pub l: (f64, f64),
    pub r: (f64, f64),
}

#[derive(Clone, Debug)]
pub(crate) struct Sub {
    pub pts: Vec<Pt>,
    pub open: bool,
}

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

fn pair(s: Option<&str>) -> Option<(f64, f64)> {
    let mut it = s?.split_whitespace().filter_map(|v| v.parse::<f64>().ok());
    Some((it.next()?, it.next()?))
}

pub(crate) fn read_paths(n: Node) -> Vec<Sub> {
    let mut out = vec![];
    let Some(pg) = child(n, "Properties").and_then(|p| child(p, "PathGeometry")) else { return out };
    for gp in pg.children().filter(|c| c.is_element() && c.tag_name().name() == "GeometryPathType") {
        let open = gp.attribute("PathOpen") == Some("true");
        let mut pts = vec![];
        if let Some(arr) = child(gp, "PathPointArray") {
            for pp in arr.children().filter(|c| c.is_element() && c.tag_name().name() == "PathPointType") {
                let Some(a) = pair(pp.attribute("Anchor")) else { continue };
                pts.push(Pt { a, l: pair(pp.attribute("LeftDirection")).unwrap_or(a), r: pair(pp.attribute("RightDirection")).unwrap_or(a) });
            }
        }
        if !pts.is_empty() {
            out.push(Sub { pts, open });
        }
    }
    out
}

fn is_curved(a: &Pt, b: &Pt) -> bool {
    let d = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() > 1e-6 || (p.1 - q.1).abs() > 1e-6;
    d(a.r, a.a) || d(b.l, b.a)
}

fn cubic(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64), t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let f = |a: f64, b: f64, c: f64, d: f64| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
    (f(p0.0, p1.0, p2.0, p3.0), f(p0.1, p1.1, p2.1, p3.1))
}

/// Bounds of the paths after `m` (curves sampled).
pub(crate) fn path_bounds(paths: &[Sub], m: &Affine) -> Bounds {
    let mut b = Bounds::empty();
    for s in paths {
        let n = s.pts.len();
        let segs = if s.open { n.saturating_sub(1) } else { n };
        for p in &s.pts {
            let (x, y) = m.apply(p.a.0, p.a.1);
            b.add(x, y);
        }
        for i in 0..segs {
            let (p, q) = (&s.pts[i], &s.pts[(i + 1) % n]);
            if is_curved(p, q) {
                for step in 1..16 {
                    let (x, y) = cubic(p.a, p.r, q.l, q.a, f64::from(step) / 16.0);
                    let (x, y) = m.apply(x, y);
                    b.add(x, y);
                }
            }
        }
    }
    b
}

/// When the paths are one axis-aligned rectangle (straight edges), its bounds.
fn axis_rect(paths: &[Sub]) -> Option<Bounds> {
    let [s] = paths else { return None };
    let mut pts: Vec<Pt> = s.pts.clone();
    if pts.len() == 5 && (pts[0].a.0 - pts[4].a.0).abs() < 1e-6 && (pts[0].a.1 - pts[4].a.1).abs() < 1e-6 {
        pts.pop();
    }
    if pts.len() != 4 || s.open || (0..4).any(|i| is_curved(&pts[i], &pts[(i + 1) % 4])) {
        return None;
    }
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let ok = (0..4).all(|i| {
        let (p, q) = (pts[i].a, pts[(i + 1) % 4].a);
        near(p.0, q.0) || near(p.1, q.1)
    });
    if !ok {
        return None;
    }
    let mut b = Bounds::empty();
    for p in &pts {
        b.add(p.a.0, p.a.1);
    }
    Some(b)
}

/// Frame of an item whose inner bounds are `ib`, under `m` (points -> spread px).
struct Framed {
    rect: Rect,
    rotation: f32,
    /// Axis-aligned bounds in spread px.
    bounds: Bounds,
    sx: f64,
    sy: f64,
}

fn framed(ib: &Bounds, m: &Affine) -> Framed {
    let (cx, cy) = m.apply(ib.center().0, ib.center().1);
    let (sx, sy) = (m.sx(), m.sy());
    let (w, h) = (ib.w() * sx, ib.h() * sy);
    Framed { rect: Rect::new((cx - w / 2.0) as f32, (cy - h / 2.0) as f32, w as f32, h as f32), rotation: m.rotation_deg() as f32, bounds: ib.transformed(m), sx, sy }
}

// ---------------------------------------------------------------------------------------
// Item properties
// ---------------------------------------------------------------------------------------

/// The item's own attributes over its object style.
fn item_props(sh: &Shared, n: Node) -> (Props, Kids) {
    let default_style = match n.tag_name().name() {
        "TextFrame" => "ObjectStyle/$ID/[Normal Text Frame]",
        "Rectangle" | "Oval" | "Polygon" => "ObjectStyle/$ID/[Normal Graphics Frame]",
        _ => "ObjectStyle/$ID/[None]",
    };
    let id = n.attribute("AppliedObjectStyle").unwrap_or(default_style);
    let (mut p, mut k) = sh.styles.obj(id);
    p.extend(props_of(n));
    for (name, bag) in kids_of(n) {
        k.entry(name).or_default().extend(bag);
    }
    (p, k)
}

fn f(p: &Props, key: &str) -> Option<f64> {
    p.get(key).and_then(|v| v.trim().parse::<f64>().ok())
}

struct Stroke {
    color: Color,
    width: f64,
    style: BorderStyle,
    /// Share of the stroke that lies outside the path: 0.5 centred, 0 inside, 1 outside.
    outside: f64,
    cap: &'static str,
    join: &'static str,
}

fn stroke_of(sh: &Shared, st: &mut State, p: &Props) -> Option<Stroke> {
    let w = f(p, "StrokeWeight").unwrap_or(0.0);
    let id = p.get("StrokeColor")?;
    if w <= 0.0 {
        return None;
    }
    let paint = sh.swatches.paint(id, f(p, "StrokeTint"));
    let color = match paint {
        Some(Paint::Solid(c)) => c,
        Some(Paint::Gradient { stops, .. }) => {
            st.warn("gradient strokes were replaced by the first gradient colour");
            stops.first()?.0
        }
        Some(Paint::None) => return None,
        None => {
            st.warn(format!("stroke colour {id} could not be read; the stroke was dropped"));
            return None;
        }
    };
    let ty = p.get("StrokeType").map(String::as_str).unwrap_or("");
    let style = if ty.contains("Dashed") {
        BorderStyle::Dashed
    } else if ty.contains("Dotted") || ty.contains("Japanese Dots") {
        BorderStyle::Dotted
    } else {
        if !ty.is_empty() && !ty.contains("Solid") && !ty.ends_with("None") {
            st.unsupported("stroke style other than solid, dashed or dotted (drawn solid)");
        }
        BorderStyle::Solid
    };
    let outside = match p.get("StrokeAlignment").map(String::as_str) {
        Some("InsideAlignment") => 0.0,
        Some("OutsideAlignment") => 1.0,
        _ => 0.5,
    };
    let cap = match p.get("EndCap").map(String::as_str) {
        Some("RoundEndCap") => "round",
        Some("ProjectingEndCap") => "square",
        _ => "butt",
    };
    let join = match p.get("EndJoin").map(String::as_str) {
        Some("RoundEndJoin") => "round",
        Some("BevelEndJoin") => "bevel",
        _ => "miter",
    };
    Some(Stroke { color, width: w * sh.k, style, outside, cap, join })
}

/// Fill as a plain colour, or a CSS gradient declaration for `background-image`.
fn fill_of(sh: &Shared, st: &mut State, p: &Props, local: Option<(&Bounds, &Affine, f64, f64)>) -> (Option<Color>, String) {
    let Some(id) = p.get("FillColor") else { return (None, String::new()) };
    match sh.swatches.paint(id, f(p, "FillTint")) {
        Some(Paint::Solid(c)) => (Some(c), String::new()),
        Some(Paint::None) => (None, String::new()),
        Some(Paint::Gradient { radial, stops }) => {
            let (w, h) = local.map_or((100.0, 100.0), |l| (l.2, l.3));
            let css = gradient_css(radial, &stops, p, local, w, h, sh.k);
            (None, css)
        }
        None => {
            st.warn(format!("fill colour {id} could not be read; the fill was dropped"));
            (None, String::new())
        }
    }
}

/// `background-image` for an IDML gradient on a box of `w` x `h` px.
fn gradient_css(radial: bool, stops: &[(Color, f64)], p: &Props, local: Option<(&Bounds, &Affine, f64, f64)>, w: f64, h: f64, k: f64) -> String {
    let (ib, m) = match local {
        Some((ib, m, _, _)) => (*ib, *m),
        None => (Bounds { l: 0.0, t: 0.0, r: w, b: h }, Affine::IDENTITY),
    };
    let (sx, sy) = if local.is_some() { (m.sx() / k, m.sy() / k) } else { (1.0, 1.0) };
    let avg = (sx + sy) / 2.0;
    let (icx, icy) = ib.center();
    // Start point in box px (origin top-left of the box).
    let start = pair(p.get("GradientFillStart").map(String::as_str)).map(|(x, y)| ((x - icx) * sx * k + w / 2.0, (y - icy) * sy * k + h / 2.0)).unwrap_or((0.0, h / 2.0));
    let len = f(p, "GradientFillLength").map_or(w, |l| l * avg * k).max(0.01);
    let alpha = f(p, "GradientFillAngle").unwrap_or(0.0).to_radians();
    let mut s = String::new();
    if radial {
        let _ = write!(s, "background-image:radial-gradient(circle {}px at {}px {}px", fmt_num(len as f32), fmt_num(start.0 as f32), fmt_num(start.1 as f32));
        for (c, loc) in stops {
            let _ = write!(s, ",{} {}px", c.css(), fmt_num((len * loc / 100.0) as f32));
        }
    } else {
        let dir = (alpha.cos(), -alpha.sin());
        let css_deg = 90.0 - alpha.to_degrees();
        let css_len = (w * dir.0).abs() + (h * dir.1).abs();
        let css_start = (w / 2.0 - dir.0 * css_len / 2.0, h / 2.0 - dir.1 * css_len / 2.0);
        let t0 = (start.0 - css_start.0) * dir.0 + (start.1 - css_start.1) * dir.1;
        let _ = write!(s, "background-image:linear-gradient({}deg", fmt_num(css_deg as f32));
        for (c, loc) in stops {
            let _ = write!(s, ",{} {}px", c.css(), fmt_num((t0 + len * loc / 100.0) as f32));
        }
    }
    s.push_str(");");
    s
}

fn corner_radius(sh: &Shared, st: &mut State, p: &Props) -> f64 {
    let mut radii = vec![];
    for c in ["TopLeft", "TopRight", "BottomLeft", "BottomRight"] {
        match p.get(&format!("{c}CornerOption")).map(String::as_str) {
            None | Some("None") => radii.push(0.0),
            Some("RoundedCorner") => radii.push(f(p, &format!("{c}CornerRadius")).unwrap_or(0.0)),
            Some(_) => {
                st.unsupported("corner option other than rounded (drawn square)");
                radii.push(0.0);
            }
        }
    }
    let max = radii.iter().cloned().fold(0.0, f64::max);
    if radii.iter().any(|r| (r - radii[0]).abs() > 0.01) {
        st.warn("a shape has different radii on its corners; the largest was used for all");
    }
    max * sh.k
}

/// Drop shadow, object opacity and the effects we cannot reproduce.
fn effects(sh: &Shared, st: &mut State, kids: &Kids, ctx: &Ctx, o: &mut Object, svg: bool) {
    let mut opacity = ctx.opacity;
    if let Some(v) = kids.get("BlendingSetting").and_then(|b| b.get("Opacity")).and_then(|v| v.parse::<f64>().ok()) {
        opacity *= (v / 100.0).clamp(0.0, 1.0);
    }
    if let Some(mode) = kids.get("BlendingSetting").and_then(|b| b.get("BlendMode")).filter(|m| *m != "Normal") {
        st.unsupported(format!("blend mode {mode}"));
    }
    o.opacity = opacity as f32;
    if let Some(d) = kids.get("DropShadowSetting").filter(|d| d.get("Mode").is_some_and(|m| m == "Drop")) {
        if svg {
            st.unsupported("drop shadow on a free-form shape");
        } else {
            let (mut dx, mut dy) = (f(d, "XOffset"), f(d, "YOffset"));
            if dx.is_none()
                && dy.is_none()
                && let (Some(dist), Some(ang)) = (f(d, "Distance"), f(d, "Angle"))
            {
                dx = Some(dist * ang.to_radians().cos());
                dy = Some(-dist * ang.to_radians().sin());
            }
            let col = d.get("EffectColor").and_then(|id| sh.swatches.solid(id, None)).flatten().unwrap_or(Color::BLACK);
            let a = f(d, "Opacity").unwrap_or(75.0) / 100.0;
            o.appearance.shadow = Some(Shadow {
                color: Color::rgba(col.r, col.g, col.b, (a.clamp(0.0, 1.0) * 255.0).round() as u8),
                dx: (dx.unwrap_or(7.0) * sh.k) as f32,
                dy: (dy.unwrap_or(7.0) * sh.k) as f32,
                blur: (f(d, "Size").unwrap_or(5.0) * sh.k) as f32,
                spread: (f(d, "Spread").unwrap_or(0.0) / 100.0 * f(d, "Size").unwrap_or(5.0) * sh.k) as f32,
            });
        }
    }
    for fx in ["FeatherSetting", "InnerShadowSetting", "OuterGlowSetting", "InnerGlowSetting", "BevelAndEmbossSetting", "SatinSetting", "DirectionalFeatherSetting", "GradientFeatherSetting"] {
        if kids.get(fx).and_then(|d| d.get("Mode")).is_some_and(|m| m != "None") {
            st.unsupported(format!("effect {}", fx.trim_end_matches("Setting")));
        }
    }
    if kids.get("TextWrapPreference").and_then(|d| d.get("TextWrapMode")).is_some_and(|m| m != "None") {
        st.unsupported("text wrap around objects");
    }
}

fn common(st: &mut State, n: Node, ctx: &Ctx, kids: &Kids, framed: &Framed, kind: Kind) -> Object {
    let id = st.id();
    let name = n.attribute("Name").filter(|s| !s.is_empty() && !s.starts_with("$ID/")).unwrap_or("").to_string();
    let mut o = Object::new(id, name, framed.rect, kind);
    o.rotation = framed.rotation;
    o.hidden = ctx.hidden;
    o.locked = ctx.locked;
    o.tags = ctx.tags.clone();
    if let Some(alt) = kids.get("ObjectExportOption").and_then(|e| e.get("CustomAltText")).filter(|a| !a.is_empty()) {
        o.alt = alt.clone();
    }
    o
}

// ---------------------------------------------------------------------------------------
// Leaves
// ---------------------------------------------------------------------------------------

pub(crate) fn leaf(sh: &Shared, st: &mut State, n: Node, ctx: &Ctx, out: &mut Vec<Placed>) {
    let tag = n.tag_name().name();
    let paths = read_paths(n);
    let src = n.attribute("Self").unwrap_or("").to_string();
    if tag == "Button" {
        return button(sh, st, n, ctx, out);
    }
    if paths.is_empty() {
        st.unsupported(format!("{tag} without a path"));
        return;
    }
    let (p, kids) = item_props(sh, n);
    let m = ctx.xf.then(&Affine::scale(sh.k));
    let ib = path_bounds(&paths, &Affine::IDENTITY);
    if ib.is_empty() {
        return;
    }
    if n.descendants().any(|d| d.is_element() && d.tag_name().name() == "TextPath") {
        st.unsupported("text on a path");
    }
    let graphic = n.children().find(|c| c.is_element() && matches!(c.tag_name().name(), "Image" | "EPS" | "PDF" | "PICT" | "WMF" | "ImportedPage"));
    let rect_like = axis_rect(&paths).is_some() || tag == "Oval";
    let simple = m.is_simple() && rect_like;

    let placed: Option<Placed> = match tag {
        "TextFrame" => {
            if !simple {
                st.unsupported("text frame that is skewed, mirrored or not a rectangle (drawn as a plain text box)");
            }
            text_frame(sh, st, n, ctx, &p, &kids, &ib, &m, &src)
        }
        _ if simple => {
            let fr = framed(&ib, &m);
            let stroke = stroke_of(sh, st, &p);
            let (fill, grad) = fill_of(sh, st, &p, Some((&ib, &m, f64::from(fr.rect.w), f64::from(fr.rect.h))));
            let media = n.children().find(|c| c.is_element() && matches!(c.tag_name().name(), "Movie" | "Sound"));
            let kind = match (media, graphic) {
                (Some(mv), _) => media_kind(st, mv),
                (None, Some(g)) => image_kind(sh, st, g, &ib, &m, &fr, f64::from(fr.rect.w), f64::from(fr.rect.h), tag),
                (None, None) => Kind::Shape(ShapeBox { geometry: if tag == "Oval" { ShapeGeometry::Ellipse } else { ShapeGeometry::Rect }, pattern: None }),
            };
            let mut o = common(st, n, ctx, &kids, &fr, kind);
            if matches!(&o.kind, Kind::Text(_)) {
                // Placeholder for a missing picture keeps its own look.
            } else {
                o.appearance.fill = fill;
            }
            if !grad.is_empty() {
                o.css.push_str(&grad);
            }
            if tag != "Oval" {
                o.appearance.radius = corner_radius(sh, st, &p) as f32;
            } else if matches!(o.kind, Kind::Image(_)) {
                o.css.push_str("border-radius:50%;");
            }
            if let Some(s) = &stroke {
                let grow = s.width * s.outside;
                o.frame = Rect::new(o.frame.x - grow as f32, o.frame.y - grow as f32, o.frame.w + 2.0 * grow as f32, o.frame.h + 2.0 * grow as f32);
                if matches!(&o.kind, Kind::Image(_)) {
                    // The picture keeps the frame's own size: its crop was computed for it.
                    o.frame = fr.rect;
                    o.appearance.border = Some(Border { color: s.color, width: s.width as f32, style: s.style });
                } else if matches!(&o.kind, Kind::Shape(_)) {
                    o.appearance.border = Some(Border { color: s.color, width: s.width as f32, style: s.style });
                    if tag != "Oval" && o.appearance.radius > 0.0 {
                        o.appearance.radius += (s.width * s.outside) as f32;
                    }
                }
            }
            effects(sh, st, &kids, ctx, &mut o, false);
            Some(Placed { obj: o, b: fr.bounds, src: src.clone(), is_text: false })
        }
        _ => svg_object(sh, st, n, ctx, &p, &kids, &paths, &m, &src, graphic),
    };
    if let Some(mut pl) = placed {
        attach_links(sh, st, n, &mut pl.obj);
        st.report.objects += 1;
        out.push(pl);
    }
}

fn attach_links(sh: &Shared, st: &mut State, n: Node, o: &mut Object) {
    let mut targets = vec![];
    for c in n.children().filter(|c| c.is_element() && c.tag_name().name() == "HyperlinkPageItemSource") {
        if let Some(t) = c.attribute("Self").and_then(|s| sh.links.get(s)) {
            targets.push(t.clone());
        }
    }
    if let Some(t) = n.attribute("Self").and_then(|s| sh.item_links.get(s)) {
        targets.push(t.clone());
    }
    for t in targets {
        match sh.action_for(&t) {
            Some(a) => o.bindings.push(Binding { on: Trigger::Tap, actions: vec![a] }),
            None => st.warn(format!("a hyperlink on object {} points somewhere that could not be resolved", o.id)),
        }
    }
    if let Some(self_id) = n.attribute("Self") {
        let t = if o.tags.is_empty() || n.tag_name().name() != "Group" { Target::Object(o.id.clone()) } else { Target::Tag(o.tags.last().cloned().unwrap_or_default()) };
        st.targets.entry(self_id.to_string()).or_insert(t);
    }
}

// -- text frames --

pub(crate) struct FrameRec {
    pub id: String,
    /// Axis-aligned bounds in spread px (to find the page it sits on).
    pub bounds: Bounds,
    pub story: String,
    pub prev: Option<String>,
    pub next: Option<String>,
    pub slot: Slot,
}

fn insets(kids: &Kids) -> [f64; 4] {
    let v: Vec<f64> = kids.get("TextFramePreference").and_then(|t| t.get("InsetSpacing")).map(|s| s.split_whitespace().filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
    match v.as_slice() {
        [a, b, c, d] => [*a, *b, *c, *d],
        [a] => [*a; 4],
        _ => [0.0; 4],
    }
}

fn columns(kids: &Kids) -> (u32, f64) {
    let t = kids.get("TextFramePreference");
    let c = t.and_then(|t| t.get("TextColumnCount")).and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).clamp(1, 12);
    let g = t.and_then(|t| t.get("TextColumnGutter")).and_then(|v| v.parse::<f64>().ok()).unwrap_or(12.0);
    (c, g)
}

/// Geometry of a text frame for flowing its story across a thread.
pub(crate) fn frame_rec(sh: &Shared, n: Node, ctx: &Ctx) -> Option<FrameRec> {
    let story = n.attribute("ParentStory").filter(|s| !s.is_empty() && *s != "n")?.to_string();
    let paths = read_paths(n);
    if paths.is_empty() {
        return None;
    }
    let (p, kids) = item_props(sh, n);
    let m = ctx.xf.then(&Affine::scale(sh.k));
    let ib = path_bounds(&paths, &Affine::IDENTITY);
    let fr = framed(&ib, &m);
    let ins = insets(&kids);
    let sw = f(&p, "StrokeWeight").unwrap_or(0.0) * sh.k;
    let w = (f64::from(fr.rect.w) - (ins[1] + ins[3]) * sh.k - sw).max(1.0);
    let h = (f64::from(fr.rect.h) - (ins[0] + ins[2]) * sh.k - sw).max(1.0);
    let (cols, gutter) = columns(&kids);
    let w = (w - gutter * sh.k * f64::from(cols - 1)).max(1.0);
    let link = |a: Option<&str>| a.filter(|s| !s.is_empty() && *s != "n").map(String::from);
    Some(FrameRec { id: n.attribute("Self")?.to_string(), bounds: fr.bounds, story, prev: link(n.attribute("PreviousTextFrame")), next: link(n.attribute("NextTextFrame")), slot: Slot { w, h, columns: cols } })
}

#[allow(clippy::too_many_arguments)]
fn text_frame(sh: &Shared, st: &mut State, n: Node, ctx: &Ctx, p: &Props, kids: &Kids, ib: &Bounds, m: &Affine, src: &str) -> Option<Placed> {
    let fr = framed(ib, m);
    let stroke = stroke_of(sh, st, p);
    let (fill, grad) = fill_of(sh, st, p, Some((ib, m, f64::from(fr.rect.w), f64::from(fr.rect.h))));
    let html = n.attribute("Self").and_then(|s| sh.chunks.get(s)).cloned().unwrap_or_default();
    let styled = fill.is_some() || !grad.is_empty() || stroke.is_some();
    if html.is_empty() && !styled {
        return None;
    }
    let ins = insets(kids);
    let (cols, gutter) = columns(kids);
    let grow = stroke.as_ref().map_or(0.0, |s| s.width * s.outside);
    let border = stroke.as_ref().map_or(0.0, |s| s.width);
    // The CSS border sits inside the box; text is inset from the path, so subtract what the border takes.
    let inner = |v: f64| (v * sh.k - (border - grow)).max(0.0);
    let (t, l, b, r) = (inner(ins[0]), inner(ins[1]), inner(ins[2]), inner(ins[3]));
    let mut tb = TextBox::new(html);
    if (t - l).abs() < 0.01 && (t - b).abs() < 0.01 && (t - r).abs() < 0.01 {
        tb.padding = t as f32;
    } else {
        tb.html = format!("<div style=\"padding:{}px {}px {}px {}px\">{}</div>", fmt_num(t as f32), fmt_num(r as f32), fmt_num(b as f32), fmt_num(l as f32), tb.html);
    }
    tb.valign = match kids.get("TextFramePreference").and_then(|t| t.get("VerticalJustification")).map(String::as_str) {
        Some("CenterAlign") => VAlign::Middle,
        Some("BottomAlign") => VAlign::Bottom,
        _ => VAlign::Top,
    };
    tb.columns = cols as u8;
    tb.column_gap = (gutter * sh.k) as f32;
    tb.next_box = n.attribute("NextTextFrame").filter(|s| *s != "kInvalidRef" && *s != "n").map(String::from);
    let mut o = common(st, n, ctx, kids, &fr, Kind::Text(tb));
    o.appearance.fill = fill;
    o.css.push_str(&grad);
    o.appearance.radius = corner_radius(sh, st, p) as f32;
    if let Some(s) = &stroke {
        o.appearance.border = Some(Border { color: s.color, width: s.width as f32, style: s.style });
        if o.appearance.radius > 0.0 {
            o.appearance.radius += grow as f32;
        }
        o.frame = Rect::new(o.frame.x - grow as f32, o.frame.y - grow as f32, o.frame.w + 2.0 * grow as f32, o.frame.h + 2.0 * grow as f32);
    }
    effects(sh, st, kids, ctx, &mut o, false);
    Some(Placed { obj: o, b: fr.bounds, src: src.to_string(), is_text: true })
}

// -- pictures --

/// What kind of file we can show: formats a web view displays.
fn web_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg")
}

struct Pic {
    path: String,
    /// Natural aspect ratio (width / height) from the graphic bounds.
    aspect: f64,
}

/// Brings the picture inside a frame into the project's assets. `Err` carries what to say.
fn load_picture(st: &mut State, g: Node) -> Result<Pic, String> {
    let link = g.children().find(|c| c.is_element() && c.tag_name().name() == "Link");
    let uri = link.and_then(|l| l.attribute("LinkResourceURI")).unwrap_or("").to_string();
    let name_from_uri = super::package::uri_to_path(&uri).rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let props = child(g, "Properties");
    let embedded: Option<Vec<u8>> = props.and_then(|p| child(p, "Contents")).and_then(|c| c.text()).and_then(base64_decode);
    let gb = props.and_then(|p| child(p, "GraphicBounds"));
    let num = |k: &str| gb.and_then(|b| b.attribute(k)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let (gw, gh) = ((num("Right") - num("Left")).abs(), (num("Bottom") - num("Top")).abs());
    let aspect = if gw > 0.0 && gh > 0.0 { gw / gh } else { 1.0 };
    let (name, bytes, key) = match embedded {
        Some(b) if !b.is_empty() => {
            let key = format!("embedded:{:016x}", fnv(&b));
            let name = if name_from_uri.is_empty() { format!("embedded-image.{}", sniff_ext(&b).unwrap_or("bin")) } else { name_from_uri.clone() };
            (name, b, key)
        }
        _ => {
            if uri.is_empty() {
                return Err("a placed picture has no link".into());
            }
            if let Some(path) = st.assets.get(&uri) {
                return Ok(Pic { path: path.clone(), aspect });
            }
            match st.pkg.link_bytes(&uri) {
                Some((name, b)) => (name, b, uri.clone()),
                None => {
                    // InDesign keeps a low-resolution preview of linked pictures; better than nothing.
                    let preview = g.attribute("Self").and_then(|id| st.previews.get(id)).and_then(|i| st.preview_data.get(*i)).cloned();
                    let Some(data) = preview else {
                        return Err(format!("linked picture {name_from_uri} was not found (looked in the package, next to it, and at {})", super::package::uri_to_path(&uri)));
                    };
                    st.warn(format!("linked picture {name_from_uri} was not found; InDesign's stored low-resolution preview was used instead"));
                    let stem = name_from_uri.rsplit_once('.').map_or(name_from_uri.as_str(), |(s, _)| s);
                    (format!("{stem}-preview"), data, format!("preview:{uri}"))
                }
            }
        }
    };
    if let Some(path) = st.assets.get(&key) {
        return Ok(Pic { path: path.clone(), aspect });
    }
    let mut ext = sniff_ext(&bytes).map(str::to_string).or_else(|| name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())).unwrap_or_default();
    let mut bytes = bytes;
    if matches!(ext.as_str(), "tif" | "tiff" | "bmp") {
        // Web views cannot show TIFF or BMP; re-encode as PNG.
        match to_png(&bytes) {
            Some(png) => {
                st.warn("TIFF and BMP pictures were converted to PNG (colour profiles are not applied)");
                bytes = png;
                ext = "png".into();
            }
            None => return Err(format!("picture {name} is a {} file that could not be converted (CMYK or unusual TIFFs may need exporting as PNG or JPEG from another tool)", ext.to_ascii_uppercase())),
        }
    }
    if !web_ext(&ext) {
        return Err(format!("picture {name} is a {} file, which a book reader cannot show; export it as PNG or JPEG and replace it", if ext.is_empty() { "unknown-format".to_string() } else { ext.to_ascii_uppercase() }));
    }
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
    let path = st.add_asset(&key, &format!("{stem}.{ext}"), &bytes).ok_or_else(|| format!("could not store picture {name}"))?;
    Ok(Pic { path, aspect })
}

fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for x in b {
        h ^= u64::from(*x);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The object kind for a frame holding a picture: an image with the crop as zoom and pan, or a
/// visible placeholder when the picture is unavailable.
#[allow(clippy::too_many_arguments)]
fn image_kind(sh: &Shared, st: &mut State, g: Node, fib: &Bounds, fm: &Affine, fr: &Framed, w: f64, h: f64, tag: &str) -> Kind {
    let _ = (sh, tag);
    match load_picture(st, g) {
        Err(why) => {
            st.unsupported("picture that could not be placed (placeholder added)");
            st.warn(why.clone());
            let label = colophon_core::xhtml::escape_text(&why);
            let mut t = TextBox::new(format!("<p style=\"margin:0;font:12px sans-serif;color:#b3261e\"><b>Picture missing:</b> {label}</p>"));
            t.padding = 8.0;
            Kind::Text(t)
        }
        Ok(pic) => {
            let mut img = ImageBox::new(pic.path);
            // Where the picture sits inside the frame, from its own transform and bounds.
            let gb = child(g, "Properties").and_then(|p| child(p, "GraphicBounds"));
            let num = |k: &str| gb.and_then(|b| b.attribute(k)).and_then(|v| v.parse::<f64>().ok());
            let gt = Affine::parse(g.attribute("ItemTransform"));
            if let (Some(l), Some(t), Some(r), Some(b)) = (num("Left"), num("Top"), num("Right"), num("Bottom")) {
                let ib = Bounds { l, t, r, b }.transformed(&gt);
                let upright = gt.b.abs() < 1e-6 && gt.c.abs() < 1e-6 && gt.a > 0.0 && gt.d > 0.0;
                if !upright {
                    st.warn("a picture is rotated or flipped inside its frame; the rotation was not reproduced");
                }
                if upright && !ib.is_empty() && ib.w() > 0.0 && ib.h() > 0.0 {
                    let (iw, ih) = (ib.w() * fr.sx, ib.h() * fr.sy);
                    let (fcx, fcy) = fib.center();
                    let (icx, icy) = ib.center();
                    let nat = pic.aspect;
                    // Cover scales the picture's shorter side to the frame; zoom corrects from there.
                    let s0 = (w / nat).max(h);
                    let z = if s0 > 0.0 { (iw / (nat * s0) + ih / s0) / 2.0 } else { 1.0 };
                    if z.is_finite() && z > 0.0 {
                        img.zoom = if (z - 1.0).abs() < 0.003 { 1.0 } else { z as f32 };
                        let (px, py) = ((icx - fcx) * fr.sx, (icy - fcy) * fr.sy);
                        if px.abs() > 0.5 || py.abs() > 0.5 {
                            img.pan_x = px as f32;
                            img.pan_y = py as f32;
                        }
                    }
                    let distortion = (iw / ih) / nat;
                    if (distortion - 1.0).abs() > 0.03 {
                        st.warn("a picture is stretched unevenly in its frame; it was shown with its natural proportions");
                    }
                }
            }
            let _ = fm;
            img.fit = Fit::Cover;
            Kind::Image(img)
        }
    }
}

/// A placed movie or sound as a media object (or a placeholder when the file is not there).
fn media_kind(st: &mut State, m: Node) -> Kind {
    let uri = child(m, "Link").and_then(|l| l.attribute("LinkResourceURI")).unwrap_or("").to_string();
    let found = if uri.is_empty() { None } else { st.pkg.link_bytes(&uri) };
    let result = match found {
        None => Err(format!("linked {} {} was not found", if m.tag_name().name() == "Sound" { "sound" } else { "movie" }, super::package::uri_to_path(&uri).rsplit(['/', '\\']).next().unwrap_or(""))),
        Some((name, bytes)) => match colophon_core::assets::kind_of(&name) {
            k @ (colophon_core::assets::AssetKind::Video | colophon_core::assets::AssetKind::Audio) => match st.assets.get(&uri).cloned().or_else(|| st.add_asset(&uri, &name, &bytes)) {
                Some(path) => Ok((path, k == colophon_core::assets::AssetKind::Audio)),
                None => Err(format!("could not store {name}")),
            },
            _ => Err(format!("{name} is not a format a book reader plays (use MP4 or M4V for video, MP3 or M4A for audio)")),
        },
    };
    match result {
        Ok((src, audio)) => Kind::Media(Media { media: if audio { MediaKind::Audio } else { MediaKind::Video }, src, poster: None, controls: true, autoplay: false, looping: false, muted: false }),
        Err(why) => {
            st.unsupported("movie or sound that could not be placed (placeholder added)");
            st.warn(why.clone());
            let label = colophon_core::xhtml::escape_text(&why);
            let mut t = TextBox::new(format!("<p style=\"margin:0;font:12px sans-serif;color:#b3261e\"><b>Media missing:</b> {label}</p>"));
            t.padding = 8.0;
            Kind::Text(t)
        }
    }
}

/// `<img>` for a picture anchored inside text; `None` when the object is not a plain picture frame.
pub(crate) fn inline_object(sh: &Shared, st: &mut State, n: Node) -> Option<String> {
    let g = n.children().find(|c| c.is_element() && matches!(c.tag_name().name(), "Image" | "EPS" | "PDF" | "PICT" | "WMF" | "ImportedPage"))?;
    let paths = read_paths(n);
    let ib = path_bounds(&paths, &Affine::IDENTITY);
    if ib.is_empty() {
        return None;
    }
    let m = Affine::parse(n.attribute("ItemTransform"));
    let (w, h) = (ib.w() * m.sx() * sh.k, ib.h() * m.sy() * sh.k);
    match load_picture(st, g) {
        Ok(pic) => Some(format!("<img src=\"assets/{}\" alt=\"\" style=\"width:{}px;height:{}px;object-fit:cover;vertical-align:bottom\"/>", colophon_core::xhtml::escape_attr(&pic.path), fmt_num(w as f32), fmt_num(h as f32))),
        Err(why) => {
            st.warn(why);
            None
        }
    }
}

// -- free-form shapes as SVG --

#[allow(clippy::too_many_arguments)]
fn svg_object(sh: &Shared, st: &mut State, n: Node, ctx: &Ctx, p: &Props, kids: &Kids, paths: &[Sub], m: &Affine, src: &str, graphic: Option<Node>) -> Option<Placed> {
    if graphic.is_some() {
        st.warn("a picture inside a free-form frame was shown as a plain shape (the frame's outline is not applied)");
    }
    let stroke = stroke_of(sh, st, p);
    let fill = match p.get("FillColor").and_then(|id| sh.swatches.paint(id, f(p, "FillTint"))) {
        Some(paint) => paint,
        None => Paint::None,
    };
    let open_all = paths.iter().all(|s| s.open);
    let pb = path_bounds(paths, m);
    if pb.is_empty() {
        return None;
    }
    let half = stroke.as_ref().map_or(0.0, |s| s.width) * 1.5 + 1.0;
    let (ox, oy) = (pb.l - half, pb.t - half);
    let (w, h) = (pb.w() + 2.0 * half, pb.h() + 2.0 * half);
    let local = m.then(&Affine::translate(-ox, -oy));
    let mut d = String::new();
    for s in paths {
        let n = s.pts.len();
        let t = |q: (f64, f64)| local.apply(q.0, q.1);
        let (x0, y0) = t(s.pts[0].a);
        let _ = write!(d, "M{} {}", fmt_num(x0 as f32), fmt_num(y0 as f32));
        let segs = if s.open { n - 1 } else { n };
        for i in 0..segs {
            let (a, b) = (&s.pts[i], &s.pts[(i + 1) % n]);
            if is_curved(a, b) {
                let (c1, c2, e) = (t(a.r), t(b.l), t(b.a));
                let _ = write!(d, "C{} {} {} {} {} {}", fmt_num(c1.0 as f32), fmt_num(c1.1 as f32), fmt_num(c2.0 as f32), fmt_num(c2.1 as f32), fmt_num(e.0 as f32), fmt_num(e.1 as f32));
            } else if s.open || i + 1 < n {
                let e = t(b.a);
                let _ = write!(d, "L{} {}", fmt_num(e.0 as f32), fmt_num(e.1 as f32));
            }
        }
        if !s.open {
            d.push('Z');
        }
    }
    let mut defs = String::new();
    let fill_attr = match &fill {
        Paint::None => "none".to_string(),
        Paint::Solid(c) => c.css(),
        Paint::Gradient { radial, stops } => {
            // Gradient vector in the item's inner space, pushed through the same transform.
            let start = pair(p.get("GradientFillStart").map(String::as_str)).unwrap_or_else(|| {
                let ib = path_bounds(paths, &Affine::IDENTITY);
                (ib.l, ib.center().1)
            });
            let ib = path_bounds(paths, &Affine::IDENTITY);
            let len_pt = f(p, "GradientFillLength").unwrap_or(ib.w().max(1.0));
            let ang = f(p, "GradientFillAngle").unwrap_or(0.0).to_radians();
            let s = local.apply(start.0, start.1);
            let e = local.apply(start.0 + len_pt * ang.cos(), start.1 - len_pt * ang.sin());
            let stops_xml: String = stops.iter().map(|(c, l)| format!("<stop offset=\"{}%\" stop-color=\"{}\"/>", fmt_num(*l as f32), c.css())).collect();
            if *radial {
                let r = (e.0 - s.0).hypot(e.1 - s.1);
                let _ = write!(defs, "<radialGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" cx=\"{}\" cy=\"{}\" r=\"{}\">{stops_xml}</radialGradient>", fmt_num(s.0 as f32), fmt_num(s.1 as f32), fmt_num(r as f32));
            } else {
                let _ = write!(defs, "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">{stops_xml}</linearGradient>", fmt_num(s.0 as f32), fmt_num(s.1 as f32), fmt_num(e.0 as f32), fmt_num(e.1 as f32));
            }
            "url(#g)".to_string()
        }
    };
    let mut path_attrs = format!("d=\"{d}\" fill=\"{fill_attr}\" fill-rule=\"evenodd\"");
    if let Some(s) = &stroke {
        let _ = write!(path_attrs, " stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\"", s.color.css(), fmt_num(s.width as f32), s.cap, s.join);
        match s.style {
            BorderStyle::Dashed => {
                let _ = write!(path_attrs, " stroke-dasharray=\"{} {}\"", fmt_num((s.width * 3.0) as f32), fmt_num((s.width * 2.0) as f32));
            }
            BorderStyle::Dotted => {
                let _ = write!(path_attrs, " stroke-dasharray=\"0 {}\" stroke-linecap=\"round\"", fmt_num((s.width * 2.0) as f32));
            }
            BorderStyle::Solid => {}
        }
    } else if open_all {
        // An open path with no stroke draws nothing.
        return None;
    }
    if ["LeftLineEnd", "RightLineEnd"].iter().any(|k| p.get(*k).is_some_and(|v| v != "None")) {
        st.unsupported("arrow heads on lines");
    }
    let html = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" style=\"display:block;overflow:visible\"><defs>{defs}</defs><path {path_attrs}/></svg>", w = fmt_num(w as f32), h = fmt_num(h as f32));
    let fr = Framed { rect: Rect::new(ox as f32, oy as f32, w as f32, h as f32), rotation: 0.0, bounds: pb, sx: 1.0, sy: 1.0 };
    let mut o = common(st, n, ctx, kids, &fr, Kind::Html(HtmlEmbed { html, scrollable: false }));
    effects(sh, st, kids, ctx, &mut o, true);
    o.decorative = true;
    Some(Placed { obj: o, b: pb, src: src.to_string(), is_text: false })
}

// -- buttons --

fn button(sh: &Shared, st: &mut State, n: Node, ctx: &Ctx, out: &mut Vec<Placed>) {
    // The button's artwork: page items nested inside it (in its normal state when there are states).
    let mut art = vec![];
    let inner = n.descendants().find(|d| d.is_element() && d.tag_name().name() == "State").unwrap_or(n);
    walk_items(sh, st, inner, ctx, &mut |st, c, cc| leaf(sh, st, c, cc, &mut art));
    let own = leaf_button_frame(sh, n, ctx);
    let behaviors = behaviors_of(n);
    let b = art.iter().fold(Bounds::empty(), |mut acc, p| {
        acc.add(p.b.l, p.b.t);
        acc.add(p.b.r, p.b.b);
        acc
    });
    let first_art_id = art.first().map(|p| p.obj.id.clone());
    out.append(&mut art);
    let Some((fr, fb)) = own.or_else(|| (!b.is_empty()).then(|| (Rect::new(b.l as f32, b.t as f32, b.w() as f32, b.h() as f32), b))) else { return };
    let id = st.id();
    let name = n.attribute("Name").filter(|s| !s.is_empty() && !s.starts_with("$ID/")).unwrap_or("Button").to_string();
    let mut o = Object::new(id.clone(), name, fr, Kind::Shape(ShapeBox::default()));
    o.hidden = ctx.hidden;
    o.locked = ctx.locked;
    o.tags = ctx.tags.clone();
    o.decorative = true;
    if let Some(alt) = kids_of(n).get("ObjectExportOption").and_then(|e| e.get("CustomAltText")).filter(|a| !a.is_empty()) {
        o.alt = alt.clone();
        o.decorative = false;
    }
    attach_links(sh, st, n, &mut o);
    if behaviors.is_empty() && o.bindings.is_empty() {
        if first_art_id.is_none() {
            st.unsupported("button without actions or artwork");
        }
        return;
    }
    if !behaviors.is_empty() {
        st.pending.push((id.clone(), behaviors));
    }
    st.report.objects += 1;
    if let Some(self_id) = n.attribute("Self") {
        st.targets.insert(self_id.to_string(), Target::Object(id));
    }
    out.push(Placed { obj: o, b: fb, src: n.attribute("Self").unwrap_or("").to_string(), is_text: false });
}

fn leaf_button_frame(sh: &Shared, n: Node, ctx: &Ctx) -> Option<(Rect, Bounds)> {
    let paths = read_paths(n);
    if paths.is_empty() {
        return None;
    }
    let m = ctx.xf.then(&Affine::scale(sh.k));
    let ib = path_bounds(&paths, &Affine::IDENTITY);
    let fr = framed(&ib, &m);
    Some((fr.rect, fr.bounds))
}

/// `Behavior` children of a button, tolerant about how InDesign names the details.
fn behaviors_of(n: Node) -> Vec<Behavior> {
    let mut out = vec![];
    for b in n.descendants().filter(|d| d.is_element() && d.tag_name().name().ends_with("Behavior")) {
        let p = props_of(b);
        if p.get("Enabled").or_else(|| p.get("EnableBehavior")).is_some_and(|v| v == "false") {
            continue;
        }
        if let Some(ev) = p.get("BehaviorEvent").or_else(|| p.get("Event"))
            && !matches!(ev.as_str(), "MouseUp" | "MouseDown" | "Click")
        {
            continue;
        }
        let refs = |key: &str| -> Vec<String> {
            b.descendants()
                .filter(|d| d.is_element() && d.tag_name().name() == key)
                .flat_map(|d| {
                    let own: Vec<String> = d.text().into_iter().map(str::to_string).collect();
                    let items: Vec<String> = d.children().filter(|c| c.is_element()).filter_map(|c| c.text()).map(str::to_string).collect();
                    own.into_iter().chain(items)
                })
                .flat_map(|s| s.split_whitespace().map(|x| x.rsplit('/').next().unwrap_or(x).to_string()).collect::<Vec<_>>())
                .collect()
        };
        match b.tag_name().name() {
            "GotoURLBehavior" => {
                if let Some(u) = p.get("URL").or_else(|| p.get("Url")).or_else(|| p.get("DestinationURL")) {
                    out.push(Behavior::Url(u.clone()));
                }
            }
            "GotoNextPageBehavior" => out.push(Behavior::Next),
            "GotoPreviousPageBehavior" => out.push(Behavior::Prev),
            "GotoFirstPageBehavior" => out.push(Behavior::First),
            "GotoLastPageBehavior" => out.push(Behavior::Last),
            "GotoPageBehavior" => {
                if let Some(pg) = p.values().find(|v| v.starts_with("Page/")).or_else(|| p.get("Page")) {
                    out.push(Behavior::Page(pg.rsplit('/').next().unwrap_or(pg).to_string()));
                }
            }
            "ShowHideFieldsBehavior" => {
                let (show, hide, toggle) = (refs("FieldsToShow"), refs("FieldsToHide"), refs("FieldsToToggle"));
                if !show.is_empty() {
                    out.push(Behavior::Show(show));
                }
                if !hide.is_empty() {
                    out.push(Behavior::Hide(hide));
                }
                if !toggle.is_empty() {
                    out.push(Behavior::Toggle(toggle));
                }
            }
            other => out.push(Behavior::Unsupported(other.trim_end_matches("Behavior").to_string())),
        }
    }
    out
}
