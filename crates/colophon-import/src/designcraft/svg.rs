//! Polygons, free paths and dashed lines have no native Colophon shape, so they are written as small
//! SVG files and placed as images (SVG is a core EPUB image type and keeps gradients and dashes).

use super::model::PathData;
use colophon_core::geom::fmt_num;

/// How the outline is drawn.
pub struct StrokeSpec {
    pub color: String,
    pub opacity: f32,
    pub width: f64,
    pub dash: Option<Vec<f64>>,
    /// `butt`, `round` or `square`.
    pub cap: &'static str,
    /// `miter`, `round` or `bevel`.
    pub join: &'static str,
    pub miter_limit: f64,
}

pub struct SvgShape<'a> {
    /// Total size of the picture in pixels (the shape plus room for its stroke).
    pub width: f64,
    pub height: f64,
    /// Where the shape's own box starts inside the picture (the stroke outset).
    pub offset: (f64, f64),
    pub defs: String,
    pub path: &'a PathData,
    /// Maps a point of the path to picture coordinates relative to the shape's box.
    pub map: &'a dyn Fn([f64; 2]) -> [f64; 2],
    /// `none`, a colour, or `url(#id)`.
    pub fill: String,
    pub fill_opacity: f32,
    pub stroke: Option<StrokeSpec>,
    pub even_odd: bool,
}

fn n(v: f64) -> String {
    fmt_num(v as f32)
}

pub fn path_data(path: &PathData, map: &dyn Fn([f64; 2]) -> [f64; 2]) -> String {
    let mut d = String::new();
    for sp in &path.subpaths {
        let count = sp.anchors.len();
        if count == 0 {
            continue;
        }
        let p0 = map(sp.anchors[0].p);
        d.push_str(&format!("M{} {}", n(p0[0]), n(p0[1])));
        let seg = |d: &mut String, a: &super::model::Anchor, b: &super::model::Anchor| {
            let (bp, o, i) = (map(b.p), map(a.h_out), map(b.h_in));
            if a.has_handles() || b.has_handles() {
                d.push_str(&format!("C{} {} {} {} {} {}", n(o[0]), n(o[1]), n(i[0]), n(i[1]), n(bp[0]), n(bp[1])));
            } else {
                d.push_str(&format!("L{} {}", n(bp[0]), n(bp[1])));
            }
        };
        for i in 1..count {
            seg(&mut d, &sp.anchors[i - 1], &sp.anchors[i]);
        }
        if sp.closed {
            if count > 1 && (sp.anchors[count - 1].has_handles() || sp.anchors[0].has_handles()) {
                seg(&mut d, &sp.anchors[count - 1], &sp.anchors[0]);
            }
            d.push('Z');
        }
    }
    d
}

pub fn document(s: &SvgShape) -> String {
    let d = path_data(s.path, s.map);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">",
        w = n(s.width),
        h = n(s.height)
    );
    if !s.defs.is_empty() {
        out.push_str(&format!("<defs>{}</defs>", s.defs));
    }
    out.push_str(&format!("<g transform=\"translate({} {})\"><path d=\"{d}\" fill=\"{}\"", n(s.offset.0), n(s.offset.1), s.fill));
    if s.fill != "none" && s.fill_opacity < 1.0 {
        out.push_str(&format!(" fill-opacity=\"{}\"", n(f64::from(s.fill_opacity))));
    }
    if s.even_odd {
        out.push_str(" fill-rule=\"evenodd\"");
    }
    if let Some(st) = &s.stroke {
        out.push_str(&format!(" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\"", st.color, n(st.width), st.cap, st.join));
        if st.join == "miter" {
            out.push_str(&format!(" stroke-miterlimit=\"{}\"", n(st.miter_limit.max(1.0))));
        }
        if st.opacity < 1.0 {
            out.push_str(&format!(" stroke-opacity=\"{}\"", n(f64::from(st.opacity))));
        }
        if let Some(dash) = &st.dash {
            out.push_str(&format!(" stroke-dasharray=\"{}\"", dash.iter().map(|v| n(*v)).collect::<Vec<_>>().join(" ")));
        }
    }
    out.push_str("/></g></svg>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::designcraft::model::{Anchor, SubPath};

    fn line_path() -> PathData {
        PathData { subpaths: vec![SubPath { anchors: vec![Anchor { p: [0.0, 0.0], h_in: [0.0, 0.0], h_out: [0.0, 0.0] }, Anchor { p: [10.0, 5.0], h_in: [10.0, 5.0], h_out: [10.0, 5.0] }], closed: false }] }
    }

    #[test]
    fn straight_segments_use_lines_and_curves_use_cubics() {
        let p = line_path();
        assert_eq!(path_data(&p, &|q| q), "M0 0L10 5");
        let curved = PathData {
            subpaths: vec![SubPath {
                anchors: vec![Anchor { p: [0.0, 0.0], h_in: [0.0, 0.0], h_out: [0.0, 4.0] }, Anchor { p: [10.0, 10.0], h_in: [6.0, 10.0], h_out: [10.0, 10.0] }],
                closed: true,
            }],
        };
        assert_eq!(path_data(&curved, &|q| q), "M0 0C0 4 6 10 10 10C10 10 0 0 0 0Z");
    }

    #[test]
    fn a_dashed_stroke_document() {
        let p = line_path();
        let svg = document(&SvgShape {
            width: 30.0,
            height: 20.0,
            offset: (2.0, 3.0),
            defs: String::new(),
            path: &p,
            map: &|q| q,
            fill: "none".into(),
            fill_opacity: 1.0,
            stroke: Some(StrokeSpec { color: "#000000".into(), opacity: 1.0, width: 2.0, dash: Some(vec![6.0, 3.0]), cap: "butt", join: "miter", miter_limit: 4.0 }),
            even_odd: false,
        });
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"30\" height=\"20\" viewBox=\"0 0 30 20\">"), "{svg}");
        assert!(svg.contains("translate(2 3)") && svg.contains("stroke-dasharray=\"6 3\"") && svg.contains("fill=\"none\""), "{svg}");
        assert!(colophon_core::assets::svg_size(&svg) == Some((30, 20)));
    }
}
