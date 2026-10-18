//! Shapes, pictures and groups to Colophon objects.

use super::color::{ColorSpec, Env, Fill, Grad, LineSpec};
use super::pkg::Rels;
use super::text::{self, BodyProps, RunLink, TextCtx, TextStyle};
use super::vector::{self, Affine, Placed, Stroke, Xfrm};
use super::xml::{attr, attr_bool, attr_f64, child, children, elements, name, path, text_of};
use super::{Conv, Link, Mode};
use colophon_core::assets::{AssetKind, kind_of};
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::io::{Read, Seek};

/// Text styles of the presentation and its master.
#[derive(Debug, Default)]
pub struct Styles {
    pub default: TextStyle,
    pub title: TextStyle,
    pub body: TextStyle,
    pub other: TextStyle,
}

/// Everything needed to read one part (slide, layout or master).
pub struct PartCtx<'a> {
    #[allow(dead_code)]
    pub part: &'a str,
    pub rels: &'a Rels,
    pub env: Env<'a>,
    pub layout: Option<&'a Document<'a>>,
    pub master: Option<&'a Document<'a>>,
    pub styles: &'a Styles,
    /// Reading a layout or master: placeholders are templates, not content.
    pub template: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ph {
    pub kind: String,
    pub idx: String,
}

impl Ph {
    fn parse(n: Node) -> Ph {
        Ph { kind: attr(n, "type").unwrap_or("").to_string(), idx: attr(n, "idx").unwrap_or("0").to_string() }
    }

    /// Placeholders of one family inherit from each other (a subtitle from the master's body).
    fn family(&self) -> &str {
        match self.kind.as_str() {
            "title" | "ctrTitle" => "title",
            "" | "body" | "subTitle" | "obj" | "chart" | "tbl" | "clipArt" | "dgm" | "media" | "pic" => "body",
            other => other,
        }
    }
}

fn shapes_of<'a, 'b>(doc: &'a Document<'b>) -> Vec<Node<'a, 'b>> {
    doc.descendants().filter(|n| n.is_element() && name(*n) == "sp" && n.ancestors().any(|a| name(a) == "spTree")).collect()
}

fn ph_of_shape(sp: Node) -> Option<Ph> {
    let nv = elements(sp).find(|c| name(*c).starts_with("nv"))?;
    child(nv, "nvPr").and_then(|p| child(p, "ph")).map(Ph::parse)
}

fn find_ph<'a, 'b>(doc: &'a Document<'b>, ph: &Ph, by_idx: bool) -> Option<Node<'a, 'b>> {
    let all: Vec<(Node<'a, 'b>, Ph)> = shapes_of(doc).into_iter().filter_map(|s| ph_of_shape(s).map(|p| (s, p))).collect();
    if by_idx {
        if let Some((n, _)) = all.iter().find(|(_, p)| p.idx == ph.idx && p.family() == ph.family()) {
            return Some(*n);
        }
        if ph.idx != "0" {
            if let Some((n, _)) = all.iter().find(|(_, p)| p.idx == ph.idx) {
                return Some(*n);
            }
        }
    }
    all.iter().find(|(_, p)| p.family() == ph.family()).map(|(n, _)| *n)
}

fn clean_alt(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Everything about how a shape is drawn, resolved through placeholders and styles.
struct Look {
    fill: Fill,
    /// Colour that `phClr` stands for in the fill.
    fill_ph: Option<Color>,
    line: LineSpec,
    line_ph: Option<Color>,
    shadow: Option<(f64, f64, f64, Color)>,
    reflection: bool,
    font_color: Option<Color>,
}

impl<R: Read + Seek> Conv<R> {
    pub(super) fn tree(&mut self, cx: &PartCtx, tree: Node, m: &Affine, out: &mut Vec<Object>) {
        for n in elements(tree) {
            self.node(cx, n, m, out);
        }
    }

    fn node(&mut self, cx: &PartCtx, n: Node, m: &Affine, out: &mut Vec<Object>) {
        match name(n) {
            "sp" | "cxnSp" => self.shape(cx, n, m, out),
            "pic" => self.picture(cx, n, m, out),
            "grpSp" => self.group(cx, n, m, out),
            "graphicFrame" => self.frame(cx, n, m, out),
            "AlternateContent" => {
                if let Some(pick) = child(n, "Fallback").or_else(|| child(n, "Choice")) {
                    for c in elements(pick) {
                        self.node(cx, c, m, out);
                    }
                }
            }
            "contentPart" => {
                self.unsupported("ink or embedded content");
                self.warn("an ink or embedded-content object was not imported");
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------------------
    // Resolution helpers
    // -----------------------------------------------------------------------------------

    /// The shape followed by the layout and master placeholders it inherits from.
    fn chain<'a>(&self, cx: &PartCtx<'a>, sp: Node<'a, 'a>, ph: Option<&Ph>) -> Vec<Node<'a, 'a>> {
        let mut chain = vec![sp];
        if let (Some(ph), false) = (ph, cx.template) {
            let layout_ph = cx.layout.and_then(|d| find_ph(d, ph, true));
            if let Some(n) = layout_ph {
                chain.push(n);
            }
            if let Some(n) = cx.master.and_then(|d| find_ph(d, ph, false)) {
                chain.push(n);
            }
        }
        chain
    }

    fn style_ref<'a>(chain: &[Node<'a, 'a>]) -> Option<Node<'a, 'a>> {
        chain.iter().find_map(|n| child(*n, "style"))
    }

    fn look(&self, cx: &PartCtx, chain: &[Node]) -> Look {
        let env = cx.env;
        let sty = Self::style_ref(chain);
        let ref_color = |which: &str| -> (Option<usize>, Option<Color>) {
            let Some(r) = sty.and_then(|s| child(s, which)) else { return (None, None) };
            let idx = attr_f64(r, "idx").map(|v| v as usize);
            (idx, ColorSpec::in_parent(r).map(|c| c.resolve(env, None)))
        };

        let (fill_idx, fill_ph) = ref_color("fillRef");
        let mut fill = None;
        for n in chain {
            if let Some(f) = child(*n, "spPr").and_then(Fill::parse_in) {
                fill = Some(f);
                break;
            }
        }
        let fill = fill.unwrap_or_else(|| match fill_idx {
            Some(i) if i >= 1001 => env.theme.bg_fills.get(i - 1001).cloned().unwrap_or(Fill::None),
            Some(i) if i >= 1 => env.theme.fills.get(i - 1).cloned().unwrap_or(Fill::None),
            _ => Fill::None,
        });

        let (line_idx, line_ph) = ref_color("lnRef");
        let mut line = match line_idx {
            Some(i) if i >= 1 => env.theme.lines.get(i - 1).cloned().unwrap_or_default(),
            _ => LineSpec { fill: Some(Fill::None), ..Default::default() },
        };
        for n in chain.iter().rev() {
            if let Some(ln) = child(*n, "spPr").and_then(|p| child(p, "ln")) {
                line.overlay(&LineSpec::parse(ln));
            }
        }

        let mut shadow = None;
        let mut reflection = false;
        for n in chain {
            if let Some(fx) = child(*n, "spPr").and_then(|p| child(p, "effectLst")) {
                reflection |= child(fx, "reflection").is_some();
                if let Some(s) = child(fx, "outerShdw") {
                    let dist = attr_f64(s, "dist").unwrap_or(0.0) * self.k;
                    let dir = attr_f64(s, "dir").unwrap_or(0.0) / 60000.0;
                    let blur = attr_f64(s, "blurRad").unwrap_or(0.0) * self.k;
                    let c = ColorSpec::in_parent(s).map_or(Color::rgba(0, 0, 0, 100), |c| c.resolve(env, None));
                    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
                    shadow = Some((r3(dist * dir.to_radians().cos()), r3(dist * dir.to_radians().sin()), r3(blur), c));
                }
                break;
            }
        }

        let (_, font_color) = ref_color("fontRef");
        Look { fill, fill_ph, line, line_ph, shadow, reflection, font_color }
    }

    fn line_stroke(&self, cx: &PartCtx, look: &Look) -> Option<Stroke> {
        let fill = look.line.fill.as_ref()?;
        let color = fill.flat(cx.env, look.line_ph)?;
        let w = look.line.w.unwrap_or(9525.0) * self.k;
        (w > 0.0).then(|| Stroke { color, width: w.max(0.5), dash: look.line.dash.clone() })
    }

    pub(super) fn gradient_style(g: &Grad, env: Env, ph: Option<Color>) -> String {
        let mut stops = g.stops.clone();
        stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let list = stops.iter().map(|(p, c)| format!("{} {}%", c.resolve(env, ph).css(), (p * 100.0 * 10.0).round() / 10.0)).collect::<Vec<_>>().join(",");
        match g.angle {
            Some(a) => format!("background-image:linear-gradient({}deg,{list});", ((a + 90.0) * 10.0).round() / 10.0),
            None => format!("background-image:radial-gradient(circle at center,{list});"),
        }
    }

    // -----------------------------------------------------------------------------------
    // Links
    // -----------------------------------------------------------------------------------

    /// Reads an `a:hlinkClick` element.
    pub(super) fn link_of(&mut self, cx: &PartCtx, h: Node) -> Option<Link> {
        let action = attr(h, "action").unwrap_or("");
        let rid = attr(h, "id").filter(|s| !s.is_empty());
        if let Some(jump) = action.strip_prefix("ppaction://hlinkshowjump?jump=") {
            return match jump {
                "nextslide" => Some(Link::Next),
                "previousslide" | "lastslideviewed" => Some(Link::Prev),
                "firstslide" => Some(Link::First),
                "lastslide" => Some(Link::Last),
                _ => {
                    self.warn("an \"end show\" link was ignored");
                    None
                }
            };
        }
        if action == "ppaction://noaction" {
            return None;
        }
        if action.starts_with("ppaction://") && !action.starts_with("ppaction://hlinksldjump") {
            self.unsupported(format!("hyperlink action {}", action.trim_start_matches("ppaction://")));
            self.warn(format!("a {} action is not supported and was ignored", action.trim_start_matches("ppaction://")));
            return None;
        }
        let rel = cx.rels.get(rid?)?;
        if rel.external {
            return Some(Link::Url(rel.target.clone()));
        }
        match self.slide_parts.iter().position(|p| p.eq_ignore_ascii_case(&rel.target)) {
            Some(i) => Some(Link::Slide(i)),
            None => {
                self.warn(format!("a link to {} was ignored (it is not a slide of this deck)", rel.target));
                None
            }
        }
    }

    fn hlink_on(&mut self, cx: &PartCtx, cnv: Option<Node>) -> Option<Link> {
        let h = cnv.and_then(|c| child(c, "hlinkClick"))?;
        self.link_of(cx, h)
    }

    // -----------------------------------------------------------------------------------
    // Shapes
    // -----------------------------------------------------------------------------------

    fn shape(&mut self, cx: &PartCtx, sp: Node, m: &Affine, out: &mut Vec<Object>) {
        let nv = elements(sp).find(|c| name(*c).starts_with("nv"));
        let cnv = nv.and_then(|n| child(n, "cNvPr"));
        let ph = nv.and_then(|n| child(n, "nvPr")).and_then(|p| child(p, "ph")).map(Ph::parse);
        if cx.template && ph.is_some() {
            return;
        }
        let shape_name = cnv.and_then(|c| attr(c, "name")).unwrap_or("").to_string();
        let alt = cnv.and_then(|c| attr(c, "descr")).map(clean_alt).unwrap_or_default();
        let hidden = cnv.and_then(|c| attr_bool(c, "hidden")).unwrap_or(false);
        let chain = self.chain(cx, sp, ph.as_ref());

        let Some(xfrm) = chain.iter().find_map(|n| path(*n, &["spPr", "xfrm"]).and_then(Xfrm::parse)) else { return };
        let placed = vector::place(m, &xfrm);
        let look = self.look(cx, &chain);
        if look.reflection {
            self.unsupported("reflection effect");
        }

        // Geometry.
        let geom_node = chain.iter().find_map(|n| child(*n, "spPr").and_then(|p| child(p, "prstGeom").or_else(|| child(p, "custGeom"))));
        let prst = geom_node.filter(|g| name(*g) == "prstGeom").and_then(|g| attr(g, "prst")).unwrap_or("rect").to_string();
        let adj: HashMap<String, f64> = geom_node
            .and_then(|g| child(g, "avLst"))
            .map(|l| children(l, "gd").filter_map(|gd| Some((attr(gd, "name")?.to_string(), attr(gd, "fmla")?.strip_prefix("val ")?.trim().parse::<f64>().ok()?))).collect())
            .unwrap_or_default();
        let is_cxn = name(sp) == "cxnSp";
        let is_line = is_cxn || matches!(prst.as_str(), "line" | "straightConnector1") || prst.starts_with("bentConnector") || prst.starts_with("curvedConnector");

        let stroke = self.line_stroke(cx, &look);
        let fill_color = look.fill.flat(cx.env, look.fill_ph);

        // Text.
        let link = self.hlink_on(cx, cnv);
        let mut run_links: Vec<Link> = vec![];
        let mut text_out = None;
        let mut body_props = BodyProps::resolve(&[]);
        if let Some(tb) = child(sp, "txBody") {
            let bodies: Vec<Node> = chain.iter().filter_map(|n| child(*n, "txBody").and_then(|t| child(t, "bodyPr"))).collect();
            body_props = BodyProps::resolve(&bodies);
            let mut style = cx.styles.default.clone();
            match &ph {
                Some(p) => {
                    style.overlay(match p.family() {
                        "title" => &cx.styles.title,
                        "body" => &cx.styles.body,
                        _ => &cx.styles.other,
                    });
                    for n in chain.iter().skip(1).rev() {
                        if let Some(l) = child(*n, "txBody").and_then(|t| child(t, "lstStyle")) {
                            style.overlay(&TextStyle::parse(l, cx.env));
                        }
                    }
                }
                None => style.overlay(&cx.styles.other),
            }
            if let Some(l) = child(tb, "lstStyle") {
                style.overlay(&TextStyle::parse(l, cx.env));
            }
            let k = self.k;
            let scale_pt = k * 12700.0;
            let result = {
                let mut resolve = |h: Node| -> RunLink {
                    match self.link_of(cx, h) {
                        Some(Link::Url(u)) => RunLink::Url(u),
                        Some(l) => {
                            run_links.push(l);
                            RunLink::Internal(run_links.len() - 1)
                        }
                        None => RunLink::None,
                    }
                };
                let mut tcx = TextCtx { env: cx.env, px_per_pt: scale_pt, px_per_emu: k, style: &style, body: &body_props, default_color: look.font_color, resolve_link: &mut resolve };
                text::convert(tb, &mut tcx)
            };
            self.fonts.extend(result.fonts.iter().cloned());
            if !result.empty {
                text_out = Some(result);
            }
        }
        let has_text = text_out.is_some();
        if let (Some(t), Some(p)) = (&text_out, &ph) {
            if matches!(p.kind.as_str(), "title" | "ctrTitle") && self.title.is_none() {
                self.title = Some(t.first_line.chars().take(120).collect());
            }
        }

        // The tap action: the shape's own link, else one found inside the text.
        let mut action_link = link;
        if action_link.is_none() {
            if let Some(first) = run_links.first() {
                if run_links.iter().any(|l| l != first) {
                    self.warn(format!("{}: several different links inside one text box; only the first is kept", name_or(&shape_name, "a text box")));
                }
                action_link = Some(first.clone());
            }
        }

        // Fill that cannot be a flat colour.
        let gradient = match &look.fill {
            Fill::Grad(g) => Some(Self::gradient_style(g, cx.env, look.fill_ph)),
            _ => None,
        };
        let picture_fill = match &look.fill {
            Fill::Blip(b) => Some(b.clone()),
            _ => None,
        };
        if matches!(look.fill, Fill::Patt(_)) {
            self.warn(format!("{}: pattern fill drawn as a solid colour", name_or(&shape_name, "a shape")));
        }

        let visible = fill_color.is_some() || gradient.is_some() || picture_fill.is_some() || stroke.is_some();
        if !visible && !has_text && action_link.is_none() {
            return; // an empty placeholder or an invisible, inert shape
        }

        // Special outlines drawn as SVG: custom shapes, a few presets and lines.
        let mut svg_paths: Option<Vec<vector::SvgPath>> = None;
        let mut line_object = false;
        let mut approximated: Option<String> = None;
        if is_line {
            line_object = true;
            if prst.starts_with("bentConnector") || prst.starts_with("curvedConnector") {
                approximated = Some(format!("connector {prst} (drawn as a straight line)"));
            }
        } else if let Some(g) = geom_node.filter(|g| name(*g) == "custGeom") {
            let paths = vector::cust_geom(g, xfrm.ext);
            if paths.is_empty() {
                approximated = Some("custom shape without a path (drawn as a rectangle)".into());
            } else {
                svg_paths = Some(paths);
            }
        } else if let Some(p) = vector::preset_path(&prst, &adj, xfrm.ext.0, xfrm.ext.1) {
            svg_paths = Some(vec![p]);
        } else if !matches!(prst.as_str(), "rect" | "roundRect" | "ellipse" | "flowChartProcess" | "flowChartAlternateProcess" | "textBox" | "flowChartConnector") {
            approximated = Some(format!("autoshape {prst} (drawn as a rectangle)"));
        }
        if let Some(a) = approximated {
            self.unsupported(a.clone());
            self.warn(format!("{}: {a}", name_or(&shape_name, "a shape")));
        }

        let mut made: Vec<Object> = vec![];

        // A picture used as the fill of a shape sits underneath.
        if let Some(b) = &picture_fill {
            if let Some(mut o) = self.blip_object(cx, b, placed, &shape_name, &alt, [0.0; 4]) {
                o.hidden = hidden;
                made.push(o);
            }
        }

        let frame = Rect::new(placed.x as f32, placed.y as f32, placed.w.max(0.0) as f32, placed.h.max(0.0) as f32);
        let shadow_css = look.shadow.map(|(dx, dy, blur, c)| vector::drop_shadow(dx, dy, blur, c));

        if line_object || svg_paths.is_some() {
            let id = self.take_id();
            let (mut fw, mut fh) = (placed.w, placed.h);
            let (mut fx, mut fy) = (placed.x, placed.y);
            let svg_html = if line_object {
                let st = stroke.clone().unwrap_or(Stroke { color: Color::BLACK, width: 1.0, dash: None });
                // A flat line still needs room for its width.
                if fh < st.width {
                    fy -= (st.width - fh) / 2.0;
                    fh = st.width;
                }
                if fw < st.width {
                    fx -= (st.width - fw) / 2.0;
                    fw = st.width;
                }
                let end = |e: &Option<super::color::ArrowEnd>| e.as_ref().map(|a| (a.kind.clone(), a.w.clone(), a.len.clone()));
                let view = (xfrm.ext.0.max(1.0), xfrm.ext.1.max(1.0));
                let flat = (xfrm.ext.0 < 1.0, xfrm.ext.1 < 1.0);
                vector::line_svg(view, flat, &st, end(&look.line.head).as_ref(), end(&look.line.tail).as_ref(), placed.flip, &format!("mk{id}"), shadow_css.as_deref())
            } else {
                let paths = svg_paths.as_deref().unwrap_or(&[]);
                vector::paths_svg(paths, (xfrm.ext.0.max(1.0), xfrm.ext.1.max(1.0)), fill_color, stroke.as_ref(), placed.flip, shadow_css.as_deref())
            };
            let mut o = Object::new(format!("o{id}"), name_or(&shape_name, if line_object { "Line" } else { "Shape" }), Rect::new(fx as f32, fy as f32, fw as f32, fh as f32), Kind::Html(HtmlEmbed { html: svg_html, scrollable: false }));
            o.rotation = placed.rot as f32;
            o.css = "overflow:visible;".into();
            o.hidden = hidden;
            if !alt.is_empty() {
                o.alt = alt.clone();
            } else {
                o.decorative = true;
            }
            made.push(o);
            if let Some(t) = text_out {
                let o = self.text_object(&shape_name, frame, placed, &t, &body_props, None, None, 0.0, hidden);
                made.push(o);
            }
        } else {
            let ellipse = prst == "ellipse" || prst == "flowChartConnector";
            let radius_frac = if prst == "roundRect" || prst == "flowChartAlternateProcess" { adj.get("adj").copied().unwrap_or(16667.0).clamp(0.0, 50000.0) / 100000.0 } else { 0.0 };
            let radius = radius_frac * placed.w.min(placed.h);
            let lw = stroke.as_ref().map_or(0.0, |s| s.width);
            let mut appearance = Appearance { fill: if picture_fill.is_some() { None } else { fill_color }, ..Default::default() };
            if gradient.is_some() {
                appearance.fill = None;
            }
            if let Some(s) = &stroke {
                appearance.border = Some(Border { color: s.color, width: s.width as f32, style: vector::border_style(s.dash.as_deref()) });
            }
            appearance.radius = radius as f32;
            if visible {
                if let Some((dx, dy, blur, c)) = look.shadow {
                    appearance.shadow = Some(Shadow { color: c, dx: dx as f32, dy: dy as f32, blur: blur as f32, spread: 0.0 });
                }
            }
            // The border is drawn inside the frame by CSS, but centred on the edge by PowerPoint.
            let grown = Rect::new((placed.x - lw / 2.0) as f32, (placed.y - lw / 2.0) as f32, (placed.w + lw) as f32, (placed.h + lw) as f32);
            let mut o = if let Some(t) = text_out {
                let mut o = self.text_object(&shape_name, grown, placed, &t, &body_props, Some(appearance), None, lw, hidden);
                if ellipse {
                    o.css.push_str("border-radius:50%;");
                }
                o
            } else {
                let kind = Kind::Shape(ShapeBox { geometry: if ellipse { ShapeGeometry::Ellipse } else { ShapeGeometry::Rect }, pattern: None });
                let mut o = Object::new(self.object_id(), name_or(&shape_name, "Shape"), grown, kind);
                o.rotation = placed.rot as f32;
                o.appearance = appearance;
                o.hidden = hidden;
                o
            };
            if let Some(g) = gradient {
                o.css.push_str(&g);
            }
            made.push(o);
        }

        if let Some(l) = &action_link {
            let label = if made.iter().any(|o| matches!(o.kind, Kind::Text(_))) { None } else { Some(l) };
            let _ = label;
            if let Some(top) = made.last_mut() {
                let b = self.binding_for(l);
                if let Some(b) = b {
                    top.bindings.push(b);
                }
                if !visible && !has_text {
                    top.name = format!("Tap: {}", self.describe(l));
                }
            }
        }
        out.extend(made);
    }

    /// A text object for a shape's text.
    #[allow(clippy::too_many_arguments)]
    fn text_object(&mut self, shape_name: &str, frame: Rect, placed: Placed, t: &text::TextOut, body: &BodyProps, appearance: Option<Appearance>, extra_css: Option<&str>, border: f64, hidden: bool) -> Object {
        let k = self.k;
        let half = border / 2.0;
        let ins: Vec<f64> = body.insets.iter().map(|v| (v * k - half).max(0.0)).collect();
        let uniform = ins.iter().all(|v| (v - ins[0]).abs() < 0.01);
        let mut html = t.html.clone();
        let mut tb = TextBox::new("");
        if uniform {
            tb.padding = ins[0] as f32;
        } else {
            html = format!("<div style=\"padding:{}px {}px {}px {}px\">{html}</div>", fmt(ins[1]), fmt(ins[2]), fmt(ins[3]), fmt(ins[0]));
        }
        tb.html = html;
        tb.valign = body.anchor;
        tb.columns = body.columns;
        tb.column_gap = (body.col_gap * k) as f32;
        tb.font_family = t.first_font.clone();
        tb.font_size = t.first_size_px.map(|v| v as f32);
        tb.color = t.first_color;
        let mut o = Object::new(self.object_id(), name_or(shape_name, "Text"), frame, Kind::Text(tb));
        o.rotation = placed.rot as f32;
        o.hidden = hidden;
        if let Some(a) = appearance {
            o.appearance = a;
        }
        // Text may run past its box in PowerPoint; let it show instead of clipping.
        o.css = "overflow:visible;".into();
        if let Some(c) = extra_css {
            o.css.push_str(c);
        }
        o
    }

    // -----------------------------------------------------------------------------------
    // Pictures
    // -----------------------------------------------------------------------------------

    pub(super) fn picture(&mut self, cx: &PartCtx, pic: Node, m: &Affine, out: &mut Vec<Object>) {
        let nv = child(pic, "nvPicPr");
        let cnv = nv.and_then(|n| child(n, "cNvPr"));
        let nvpr = nv.and_then(|n| child(n, "nvPr"));
        let shape_name = cnv.and_then(|c| attr(c, "name")).unwrap_or("").to_string();
        let alt = cnv.and_then(|c| attr(c, "descr")).map(clean_alt).unwrap_or_default();
        let hidden = cnv.and_then(|c| attr_bool(c, "hidden")).unwrap_or(false);
        let Some(xfrm) = path(pic, &["spPr", "xfrm"]).and_then(Xfrm::parse) else { return };
        let placed = vector::place(m, &xfrm);
        let link = self.hlink_on(cx, cnv);

        // Video and audio carry their poster as the picture.
        let media_node = nvpr.and_then(|n| elements(n).find(|c| matches!(name(*c), "videoFile" | "audioFile")));
        if let Some(mn) = media_node {
            let audio = name(mn) == "audioFile";
            if let Some(o) = self.media_object(cx, pic, mn, audio, placed, &shape_name, &alt, hidden) {
                out.push(o);
            }
            return;
        }

        let Some(fill) = child(pic, "blipFill").and_then(Fill::parse_node) else { return };
        let Fill::Blip(b) = fill else { return };
        let mut o = match self.blip_object(cx, &b, placed, &shape_name, &alt, b.crop) {
            Some(o) => o,
            None => return,
        };
        o.hidden = hidden;
        // Shape of the picture and its outline.
        let prst = path(pic, &["spPr", "prstGeom"]).and_then(|g| attr(g, "prst")).unwrap_or("rect");
        match prst {
            "ellipse" => o.css.push_str("border-radius:50%;"),
            "roundRect" => {
                let a = path(pic, &["spPr", "prstGeom", "avLst"]).and_then(|l| children(l, "gd").find_map(|g| attr(g, "fmla")?.strip_prefix("val ")?.trim().parse::<f64>().ok())).unwrap_or(16667.0);
                o.appearance.radius = (a.clamp(0.0, 50000.0) / 100000.0 * placed.w.min(placed.h)) as f32;
            }
            "rect" => {}
            other => {
                self.warn(format!("{}: picture shape {other} drawn as a rectangle", name_or(&shape_name, "a picture")));
            }
        }
        if let Some(ln) = path(pic, &["spPr", "ln"]) {
            let spec = LineSpec::parse(ln);
            let env = cx.env;
            if let Some(c) = spec.fill.as_ref().and_then(|f| f.flat(env, None)) {
                let w = spec.w.unwrap_or(9525.0) * self.k;
                if w > 0.0 {
                    o.appearance.border = Some(Border { color: c, width: w as f32, style: vector::border_style(spec.dash.as_deref()) });
                }
            }
        }
        if placed.flip {
            o.css.push_str(&format!("transform:rotate({}deg) scaleX(-1);", fmt(placed.rot)));
            o.rotation = 0.0;
        }
        if let Some(l) = link {
            if let Some(b) = self.binding_for(&l) {
                o.bindings.push(b);
            }
        }
        if path(pic, &["blipFill", "blip", "duotone"]).is_some() || path(pic, &["blipFill", "blip", "lum"]).is_some() || path(pic, &["blipFill", "blip", "clrChange"]).is_some() {
            self.warn(format!("{}: picture recolour/brightness effects were not applied", name_or(&shape_name, "a picture")));
        }
        out.push(o);
    }

    /// Copies the picture of a blip fill and returns an image object for it.
    pub(super) fn blip_object(&mut self, cx: &PartCtx, b: &super::color::BlipFill, placed: Placed, shape_name: &str, alt: &str, crop: [f64; 4]) -> Option<Object> {
        let rel_id = b.svg_rid.as_deref().filter(|id| cx.rels.get(id).is_some_and(|r| !r.external && self.pkg.has(&r.target))).unwrap_or(&b.rid);
        let Some(rel) = cx.rels.get(rel_id) else {
            self.warn(format!("{}: picture {rel_id} is missing", name_or(shape_name, "a picture")));
            return None;
        };
        let label = name_or(shape_name, "Picture");
        if rel.external {
            self.unsupported("linked picture");
            self.warn(format!("{label}: the picture is linked to {} instead of stored in the file", rel.target));
            return Some(self.placeholder("Linked picture", placed));
        }
        let ext = rel.target.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if matches!(ext.as_str(), "emf" | "wmf") {
            self.unsupported("EMF/WMF picture");
            self.warn(format!("{label}: EMF/WMF pictures cannot be shown; a placeholder was added"));
            return Some(self.placeholder("EMF/WMF picture", placed));
        }
        if kind_of(&rel.target) != AssetKind::Image {
            self.unsupported(format!("picture format {ext}"));
            self.warn(format!("{label}: .{ext} pictures cannot be shown in a book; a placeholder was added"));
            return Some(self.placeholder("Unsupported picture", placed));
        }
        if b.tile {
            self.warn(format!("{label}: a tiled picture fill was stretched instead"));
        }
        let target = rel.target.clone();
        let src = self.asset(&target)?;
        let mut img = ImageBox::new(src.clone());
        img.fit = Fit::Fill;
        let has_crop = crop.iter().any(|c| c.abs() > 1e-6);
        if has_crop {
            match colophon_core::assets::image_size(&self.assets_dir.join(&src)) {
                Some((iw, ih)) => {
                    let (iw, ih) = (f64::from(iw), f64::from(ih));
                    let (zoom, px, py, uniform) = crop_view(placed.w, placed.h, iw, ih, crop);
                    img.fit = Fit::Contain;
                    img.zoom = zoom as f32;
                    img.pan_x = px as f32;
                    img.pan_y = py as f32;
                    if !uniform {
                        self.warn(format!("{label}: the picture is cropped and stretched at the same time; the crop was approximated"));
                    }
                }
                None => self.warn(format!("{label}: the size of {src} is unknown, so its crop was not applied")),
            }
        }
        let frame = Rect::new(placed.x as f32, placed.y as f32, placed.w as f32, placed.h as f32);
        let mut o = Object::new(self.object_id(), label, frame, Kind::Image(img));
        o.rotation = placed.rot as f32;
        o.alt = alt.to_string();
        o.decorative = alt.is_empty() && false;
        if let Some(a) = b.alpha {
            o.opacity = a.clamp(0.0, 1.0) as f32;
        }
        Some(o)
    }

    #[allow(clippy::too_many_arguments)]
    fn media_object(&mut self, cx: &PartCtx, pic: Node, mn: Node, audio: bool, placed: Placed, shape_name: &str, alt: &str, hidden: bool) -> Option<Object> {
        let label = name_or(shape_name, if audio { "Audio" } else { "Video" });
        let rel = attr(mn, "link").and_then(|id| cx.rels.get(id));
        let embedded = child(path(pic, &["nvPicPr", "nvPr", "extLst"]).unwrap_or(pic), "ext").is_some();
        let _ = embedded;
        match rel {
            Some(r) if !r.external && self.pkg.has(&r.target) && kind_of(&r.target) != AssetKind::Other => {
                let target = r.target.clone();
                let src = self.asset(&target)?;
                let poster = child(pic, "blipFill").and_then(Fill::parse_node).and_then(|f| match f {
                    Fill::Blip(b) => cx.rels.get(&b.rid).filter(|r| !r.external && kind_of(&r.target) == AssetKind::Image).map(|r| r.target.clone()),
                    _ => None,
                });
                let poster = poster.and_then(|p| self.asset(&p));
                let frame = Rect::new(placed.x as f32, placed.y as f32, placed.w as f32, placed.h as f32);
                let media = Media { media: if audio { MediaKind::Audio } else { MediaKind::Video }, src, poster, controls: true, autoplay: false, looping: false, muted: false };
                let mut o = Object::new(self.object_id(), label, frame, Kind::Media(media));
                o.rotation = placed.rot as f32;
                o.hidden = hidden;
                o.alt = alt.to_string();
                Some(o)
            }
            _ => {
                let what = if audio { "audio" } else { "video" };
                self.unsupported(format!("{what} (linked or unsupported format)"));
                self.warn(format!("{label}: the {what} is not stored in the file in a format a book can play; a placeholder was added"));
                Some(self.placeholder(if audio { "Audio" } else { "Video" }, placed))
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // Groups
    // -----------------------------------------------------------------------------------

    fn group(&mut self, cx: &PartCtx, g: Node, m: &Affine, out: &mut Vec<Object>) {
        let Some(xfrm) = path(g, &["grpSpPr", "xfrm"]).and_then(Xfrm::parse) else { return };
        let cnv = path(g, &["nvGrpSpPr", "cNvPr"]);
        let hidden = cnv.and_then(|c| attr_bool(c, "hidden")).unwrap_or(false);
        let group_name = cnv.and_then(|c| attr(c, "name")).unwrap_or("").to_string();
        let link = self.hlink_on(cx, cnv);
        let inner = m.after(&xfrm.group_map());
        let start = out.len();
        for n in elements(g) {
            if matches!(name(n), "sp" | "cxnSp" | "pic" | "grpSp" | "graphicFrame" | "AlternateContent" | "contentPart") {
                self.node(cx, n, &inner, out);
            }
        }
        if hidden {
            for o in &mut out[start..] {
                o.hidden = true;
            }
        }
        if let Some(l) = link {
            let Some(binding) = self.binding_for(&l) else { return };
            if out[start..].iter().all(|o| o.bindings.is_empty()) {
                // The whole group is the button: an invisible tap target over it.
                let p = vector::place(m, &xfrm);
                let frame = Rect::new(p.x as f32, p.y as f32, p.w as f32, p.h as f32);
                let mut t = Object::new(self.object_id(), format!("Tap: {}", self.describe(&l)), frame, Kind::Shape(ShapeBox::default()));
                t.rotation = p.rot as f32;
                t.hidden = hidden;
                t.bindings.push(binding);
                let _ = &group_name;
                out.push(t);
            } else {
                // Some members have links of their own; the others pass the group's link on.
                for o in &mut out[start..] {
                    if o.bindings.is_empty() {
                        o.bindings.push(binding.clone());
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // Link actions
    // -----------------------------------------------------------------------------------

    pub(super) fn describe(&self, l: &Link) -> String {
        match l {
            Link::Slide(i) => format!("slide {}", i + 1),
            Link::Next => "next slide".into(),
            Link::Prev => "previous slide".into(),
            Link::First => "first slide".into(),
            Link::Last => "last slide".into(),
            Link::Url(u) => u.clone(),
        }
    }

    /// The tap binding for a link, or `None` when it points nowhere (next slide on the last slide).
    pub(super) fn binding_for(&mut self, l: &Link) -> Option<Binding> {
        let n = self.slide_parts.len();
        let cur = self.cur_slide;
        let target: Option<usize> = match l {
            Link::Slide(i) => Some(*i),
            Link::Next => (cur + 1 < n).then_some(cur + 1),
            Link::Prev => cur.checked_sub(1),
            Link::First => Some(0),
            Link::Last => Some(n.saturating_sub(1)),
            Link::Url(u) => {
                return Some(Binding { on: Trigger::Tap, actions: vec![Action::OpenUrl { url: u.clone() }] });
            }
        };
        let t = target?;
        let actions = match &self.mode {
            Mode::Pages => match l {
                Link::Next => vec![Action::NextPage],
                Link::Prev => vec![Action::PrevPage],
                _ => vec![Action::GoToPage { page: page_id(t) }],
            },
            Mode::Deck { key } => vec![
                Action::Hide { targets: vec![Target::Tag(format!("dk-{key}"))], effect: Effect::default() },
                Action::Show { targets: vec![Target::Tag(format!("dk-{key}-s{}", t + 1))], effect: Effect::default() },
            ],
        };
        Some(Binding { on: Trigger::Tap, actions })
    }
}

pub(super) fn page_id(slide: usize) -> String {
    format!("p{}", slide + 1)
}

fn name_or(n: &str, fallback: &str) -> String {
    if n.trim().is_empty() { fallback.to_string() } else { n.to_string() }
}

fn fmt(v: f64) -> String {
    colophon_core::geom::fmt_num(v as f32)
}

/// Zoom and pan that show the cropped part of a picture exactly in a frame.
///
/// The picture is drawn with `object-fit: contain` and then `translate(pan) scale(zoom)` about the
/// frame centre. `crop` is left, top, right, bottom as fractions of the picture. The last value
/// tells whether the crop keeps the picture's proportions (otherwise it is approximated).
pub fn crop_view(frame_w: f64, frame_h: f64, img_w: f64, img_h: f64, crop: [f64; 4]) -> (f64, f64, f64, bool) {
    let [l, t, r, b] = crop;
    let vis_w = (1.0 - l - r).max(0.01);
    let vis_h = (1.0 - t - b).max(0.01);
    let sx = frame_w / (img_w * vis_w);
    let sy = frame_h / (img_h * vis_h);
    let uniform = (sx / sy - 1.0).abs() < 0.03;
    let s = if uniform { (sx + sy) / 2.0 } else { sx.min(sy) };
    let contain = (frame_w / img_w).min(frame_h / img_h);
    let zoom = s / contain;
    let cx = (l + (1.0 - r)) / 2.0;
    let cy = (t + (1.0 - b)) / 2.0;
    (zoom, -(cx - 0.5) * img_w * s, -(cy - 0.5) * img_h * s, uniform)
}

/// Text of an element, trimmed (used by tests and table cells).
#[allow(dead_code)]
pub(super) fn plain(n: Node) -> String {
    text_of(n).trim().to_string()
}
