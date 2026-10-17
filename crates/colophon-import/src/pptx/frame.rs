//! Graphic frames: tables become HTML tables; charts, SmartArt and other embedded content are
//! reported and replaced by a visible placeholder.

use super::color::{Fill, LineSpec};
use super::convert::PartCtx;
use super::text::{self, BodyProps, RunLink, TextCtx, TextStyle};
use super::vector::{self, Affine, Placed, Xfrm};
use super::xml::{attr, attr_bool, attr_f64, child, children, name, path};
use super::Conv;
use colophon_core::geom::{Color, Rect};
use colophon_core::xhtml::escape_text;
use colophon_core::*;
use roxmltree::Node;
use std::io::{Read, Seek};

fn fmt(v: f64) -> String {
    colophon_core::geom::fmt_num(v as f32)
}

impl<R: Read + Seek> Conv<R> {
    /// A visible stand-in for something that cannot be imported.
    pub(super) fn placeholder(&mut self, what: &str, placed: Placed) -> Object {
        let mut t = TextBox::new(format!("<p style=\"margin:0;color:#b3261e\"><b>Not imported:</b> {}</p>", escape_text(what)));
        t.padding = 8.0;
        let frame = Rect::new(placed.x as f32, placed.y as f32, placed.w.max(40.0) as f32, placed.h.max(30.0) as f32);
        let mut o = Object::new(self.object_id(), what.to_string(), frame, Kind::Text(t));
        o.rotation = placed.rot as f32;
        o.appearance.fill = Some(Color::rgba(128, 128, 128, 40));
        o.appearance.border = Some(Border { color: Color::rgba(128, 128, 128, 160), width: 1.0, style: BorderStyle::Dashed });
        o
    }

    pub(super) fn frame(&mut self, cx: &PartCtx, gf: Node, m: &Affine, out: &mut Vec<Object>) {
        let cnv = path(gf, &["nvGraphicFramePr", "cNvPr"]);
        let frame_name = cnv.and_then(|c| attr(c, "name")).unwrap_or("").to_string();
        let hidden = cnv.and_then(|c| attr_bool(c, "hidden")).unwrap_or(false);
        let Some(xfrm) = child(gf, "xfrm").and_then(Xfrm::parse) else { return };
        let placed = vector::place(m, &xfrm);
        let data = path(gf, &["graphic", "graphicData"]);
        let uri = data.and_then(|d| attr(d, "uri")).unwrap_or("");
        let label = if frame_name.is_empty() { "A graphic frame".to_string() } else { frame_name.clone() };

        let mut made = None;
        if uri.ends_with("/table") {
            if let Some(tbl) = data.and_then(|d| child(d, "tbl")) {
                made = Some(self.table(cx, tbl, placed, &frame_name));
            }
        } else if uri.ends_with("/chart") || uri.ends_with("/chartex") {
            self.unsupported("chart");
            self.warn(format!("{label}: charts are not supported; a placeholder was added"));
            made = Some(self.placeholder("PowerPoint chart", placed));
        } else if uri.ends_with("/diagram") {
            self.unsupported("SmartArt diagram");
            self.warn(format!("{label}: SmartArt is not supported; a placeholder was added"));
            made = Some(self.placeholder("PowerPoint SmartArt", placed));
        } else if let Some(pic) = data.and_then(|d| d.descendants().find(|n| n.is_element() && name(*n) == "pic")) {
            // An embedded object (OLE) travels with a preview picture; show that.
            self.unsupported("embedded object (OLE) shown as its preview picture");
            self.warn(format!("{label}: an embedded object is shown as its preview picture only"));
            let before = out.len();
            self.picture_in_frame(cx, pic, &xfrm, m, out);
            if out.len() > before {
                return;
            }
            made = Some(self.placeholder("Embedded object", placed));
        } else if !uri.is_empty() {
            let what = uri.rsplit('/').next().unwrap_or(uri).to_string();
            self.unsupported(format!("graphic frame ({what})"));
            self.warn(format!("{label}: {what} content is not supported; a placeholder was added"));
            made = Some(self.placeholder(&format!("PowerPoint {what}"), placed));
        }
        if let Some(mut o) = made {
            o.hidden = hidden;
            out.push(o);
        }
    }

    /// Converts a preview picture that has no frame of its own by giving it the frame's.
    fn picture_in_frame(&mut self, cx: &PartCtx, pic: Node, frame: &Xfrm, m: &Affine, out: &mut Vec<Object>) {
        let has_own = path(pic, &["spPr", "xfrm"]).is_some();
        if has_own {
            self.picture(cx, pic, m, out);
        } else if let Some(fill) = child(pic, "blipFill").and_then(Fill::parse_node) {
            if let Fill::Blip(b) = fill {
                let placed = vector::place(m, frame);
                if let Some(o) = self.blip_object(cx, &b, placed, "Embedded object", "", b.crop) {
                    out.push(o);
                }
            }
        }
    }

    fn table(&mut self, cx: &PartCtx, tbl: Node, placed: Placed, frame_name: &str) -> Object {
        let k = self.k;
        let cols: Vec<f64> = child(tbl, "tblGrid").map(|g| children(g, "gridCol").map(|c| attr_f64(c, "w").unwrap_or(0.0) * k).collect()).unwrap_or_default();
        if child(tbl, "tblPr").and_then(|p| child(p, "tableStyleId")).is_some() {
            self.warn(format!("{}: the table's style (banding, header colours) is not applied; only formatting set on the cells is kept", if frame_name.is_empty() { "a table" } else { frame_name }));
        }
        let mut html = String::from("<table style=\"border-collapse:collapse;table-layout:fixed;");
        let total_w: f64 = cols.iter().sum();
        let total_h: f64 = children(tbl, "tr").map(|r| attr_f64(r, "h").unwrap_or(0.0) * k).sum();
        html.push_str(&format!("width:{}px;height:{}px\"><colgroup>", fmt(total_w.max(placed.w)), fmt(total_h.max(placed.h))));
        for w in &cols {
            html.push_str(&format!("<col style=\"width:{}px\"/>", fmt(*w)));
        }
        html.push_str("</colgroup>");
        let mut style = TextStyle::default();
        style.overlay(&self.styles_other_clone(cx));
        let body = BodyProps::resolve(&[]);
        for tr in children(tbl, "tr") {
            html.push_str(&format!("<tr style=\"height:{}px\">", fmt(attr_f64(tr, "h").unwrap_or(0.0) * k)));
            for tc in children(tr, "tc") {
                if attr_bool(tc, "hMerge") == Some(true) || attr_bool(tc, "vMerge") == Some(true) {
                    continue;
                }
                let mut td = String::from("<td");
                if let Some(s) = attr_f64(tc, "gridSpan").filter(|s| *s > 1.0) {
                    td.push_str(&format!(" colspan=\"{}\"", s as u32));
                }
                if let Some(s) = attr_f64(tc, "rowSpan").filter(|s| *s > 1.0) {
                    td.push_str(&format!(" rowspan=\"{}\"", s as u32));
                }
                let pr = child(tc, "tcPr");
                let pad = |a: &str, d: f64| pr.and_then(|p| attr_f64(p, a)).unwrap_or(d) * k;
                let mut css = format!("padding:{}px {}px {}px {}px;overflow:hidden;", fmt(pad("marT", 45720.0)), fmt(pad("marR", 91440.0)), fmt(pad("marB", 45720.0)), fmt(pad("marL", 91440.0)));
                css.push_str(match pr.and_then(|p| attr(p, "anchor")) {
                    Some("ctr") => "vertical-align:middle;",
                    Some("b") => "vertical-align:bottom;",
                    _ => "vertical-align:top;",
                });
                if let Some(c) = pr.and_then(Fill::parse_in).and_then(|f| f.flat(cx.env, None)) {
                    css.push_str(&format!("background-color:{};", c.css()));
                }
                for (side, tag) in [("top", "lnT"), ("right", "lnR"), ("bottom", "lnB"), ("left", "lnL")] {
                    if let Some(ln) = pr.and_then(|p| child(p, tag)) {
                        let spec = LineSpec::parse(ln);
                        if let Some(c) = spec.fill.as_ref().and_then(|f| f.flat(cx.env, None)) {
                            let w = (spec.w.unwrap_or(9525.0) * k).max(0.5);
                            let st = match vector::border_style(spec.dash.as_deref()) {
                                BorderStyle::Solid => "solid",
                                BorderStyle::Dashed => "dashed",
                                BorderStyle::Dotted => "dotted",
                            };
                            css.push_str(&format!("border-{side}:{}px {st} {};", fmt(w), c.css()));
                        }
                    }
                }
                let content = match child(tc, "txBody") {
                    Some(tb) => {
                        let mut none = |_: Node| RunLink::None;
                        let mut tcx = TextCtx { env: cx.env, px_per_pt: k * 12700.0, px_per_emu: k, style: &style, body: &body, default_color: None, resolve_link: &mut none };
                        let r = text::convert(tb, &mut tcx);
                        self.fonts.extend(r.fonts.iter().cloned());
                        r.html
                    }
                    None => String::new(),
                };
                td.push_str(&format!(" style=\"{css}\">{content}</td>"));
                html.push_str(&td);
            }
            html.push_str("</tr>");
        }
        html.push_str("</table>");
        let frame = Rect::new(placed.x as f32, placed.y as f32, placed.w as f32, placed.h as f32);
        let mut o = Object::new(self.object_id(), if frame_name.is_empty() { "Table".to_string() } else { frame_name.to_string() }, frame, Kind::Html(HtmlEmbed { html, scrollable: false }));
        o.rotation = placed.rot as f32;
        o.css = "overflow:visible;".into();
        o
    }

    fn styles_other_clone(&self, cx: &PartCtx) -> TextStyle {
        let mut s = cx.styles.default.clone();
        s.overlay(&cx.styles.other);
        s
    }
}
