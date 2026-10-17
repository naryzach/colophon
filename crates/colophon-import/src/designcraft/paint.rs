//! Swatches, tints and gradients: DesignCraft colours to Colophon (sRGB) colours and CSS.
//!
//! CMYK is converted with a lookup table (`cmyk_srgb.lut`): the sRGB colours DesignCraft's default
//! colour settings (its generic CMYK profile) draw for a 6 x 6 x 6 x 6 grid of CMYK values, sampled
//! from a rendered chart, with quadrilinear interpolation between them. Plain `(1 - c)(1 - k)` would
//! turn plum into purple and process cyan into pure `#00ffff`. Documents that change DesignCraft's
//! colour settings will look slightly different.

use super::model::{ColorValue, Gradient, GradientStop, Swatch, SwatchValue};
use colophon_core::geom::{Color, fmt_num};
use std::collections::HashMap;

/// An sRGB colour with 0..1 components.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub fn color(self) -> Color {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Color::rgba(q(self.r), q(self.g), q(self.b), q(self.a))
    }

    pub fn css(self) -> String {
        self.color().css()
    }
}

const LUT_STEPS: usize = 6;
/// sRGB bytes for every grid point, indexed `((c * 6 + m) * 6 + y) * 6 + k`.
static CMYK_LUT: &[u8; LUT_STEPS * LUT_STEPS * LUT_STEPS * LUT_STEPS * 3] = include_bytes!("cmyk_srgb.lut");

/// Display sRGB (0..1) of a CMYK colour (components 0..1).
pub fn cmyk_to_srgb(c: f32, m: f32, y: f32, k: f32) -> [f32; 3] {
    let axis = |v: f32| {
        let t = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 } * (LUT_STEPS - 1) as f32;
        let i = (t.floor() as usize).min(LUT_STEPS - 2);
        (i, t - i as f32)
    };
    let ((ci, cf), (mi, mf), (yi, yf), (ki, kf)) = (axis(c), axis(m), axis(y), axis(k));
    let mut out = [0.0f32; 3];
    for corner in 0..16usize {
        let (dc, dm, dy, dk) = (corner >> 3 & 1, corner >> 2 & 1, corner >> 1 & 1, corner & 1);
        let w = (if dc == 1 { cf } else { 1.0 - cf }) * (if dm == 1 { mf } else { 1.0 - mf }) * (if dy == 1 { yf } else { 1.0 - yf }) * (if dk == 1 { kf } else { 1.0 - kf });
        let n = ((((ci + dc) * LUT_STEPS + mi + dm) * LUT_STEPS + yi + dy) * LUT_STEPS + ki + dk) * 3;
        for (j, o) in out.iter_mut().enumerate() {
            *o += w * f32::from(CMYK_LUT[n + j]) / 255.0;
        }
    }
    out
}

pub fn color_value_rgb(c: ColorValue) -> [f32; 3] {
    match c {
        ColorValue::Rgb { r, g, b } => [r, g, b],
        ColorValue::Cmyk { c, m, y, k } => cmyk_to_srgb(c, m, y, k),
        // InDesign's gray is an ink percentage: 0 is white, 1 is black.
        ColorValue::Gray { k } => [1.0 - k; 3],
    }
}

/// Ink percentage: CMYK and gray scale their components, RGB mixes towards white.
fn tinted(c: ColorValue, tint: f32) -> ColorValue {
    let t = tint.clamp(0.0, 1.0);
    if (t - 1.0).abs() < f32::EPSILON {
        return c;
    }
    match c {
        ColorValue::Cmyk { c, m, y, k } => ColorValue::Cmyk { c: c * t, m: m * t, y: y * t, k: k * t },
        ColorValue::Gray { k } => ColorValue::Gray { k: k * t },
        ColorValue::Rgb { r, g, b } => ColorValue::Rgb { r: 1.0 - (1.0 - r) * t, g: 1.0 - (1.0 - g) * t, b: 1.0 - (1.0 - b) * t },
    }
}

pub struct Paint {
    by_name: HashMap<String, usize>,
    swatches: Vec<Swatch>,
}

impl Paint {
    pub fn new(swatches: Vec<Swatch>) -> Paint {
        let by_name = swatches.iter().enumerate().map(|(i, s)| (s.name.clone(), i)).collect();
        Paint { by_name, swatches }
    }

    fn get(&self, name: &str) -> Option<&Swatch> {
        self.by_name.get(name).map(|i| &self.swatches[*i])
    }

    pub fn exists(&self, name: &str) -> bool {
        matches!(name, "[None]" | "[Black]" | "[Paper]" | "[Registration]") || self.by_name.contains_key(name)
    }

    /// True when the swatch (or the swatch a tint is based on) is a CMYK colour.
    pub fn is_cmyk(&self, name: &str) -> bool {
        self.is_cmyk_depth(name, 0)
    }

    fn is_cmyk_depth(&self, name: &str, depth: u8) -> bool {
        if depth > 8 {
            return false;
        }
        match self.get(name).map(|s| &s.value) {
            Some(SwatchValue::Color { color }) | Some(SwatchValue::Paper { color }) => matches!(color, ColorValue::Cmyk { .. }),
            Some(SwatchValue::Tint { base, .. }) => self.is_cmyk_depth(base, depth + 1),
            Some(SwatchValue::Gradient { gradient }) => gradient.stops.iter().any(|s| matches!(s.color, ColorValue::Cmyk { .. })),
            _ => false,
        }
    }

    /// The colour of a swatch at a tint. `None` for `[None]` and for unknown swatches.
    pub fn resolve(&self, name: &str, tint: f32) -> Option<Rgba> {
        self.resolve_depth(name, tint, 0)
    }

    fn resolve_depth(&self, name: &str, tint: f32, depth: u8) -> Option<Rgba> {
        if depth > 8 {
            return None;
        }
        let rgba = |c: ColorValue| {
            let [r, g, b] = color_value_rgb(c);
            Some(Rgba { r, g, b, a: 1.0 })
        };
        let Some(s) = self.get(name) else {
            return match name {
                "[Black]" => rgba(tinted(ColorValue::Cmyk { c: 0.0, m: 0.0, y: 0.0, k: 1.0 }, tint)),
                "[Paper]" => rgba(ColorValue::Rgb { r: 1.0, g: 1.0, b: 1.0 }),
                "[Registration]" => rgba(ColorValue::Rgb { r: 0.0, g: 0.0, b: 0.0 }),
                _ => None,
            };
        };
        match &s.value {
            SwatchValue::None | SwatchValue::Unknown => None,
            SwatchValue::Paper { color } => rgba(*color),
            SwatchValue::Registration => rgba(ColorValue::Rgb { r: 0.0, g: 0.0, b: 0.0 }),
            SwatchValue::Color { color } => rgba(tinted(*color, tint)),
            SwatchValue::Tint { base, tint: t } => self.resolve_depth(base, t * tint, depth + 1),
            SwatchValue::Gradient { gradient } => gradient.stops.first().and_then(|s| rgba(tinted(s.color, tint))),
        }
    }

    pub fn gradient(&self, name: &str) -> Option<&Gradient> {
        match self.get(name).map(|s| &s.value) {
            Some(SwatchValue::Gradient { gradient }) => Some(gradient),
            _ => None,
        }
    }

    /// The colour of a gradient stop with its own opacity.
    pub fn stop_color(stop: &GradientStop) -> Rgba {
        let [r, g, b] = color_value_rgb(stop.color);
        Rgba { r, g, b, a: stop.opacity.clamp(0.0, 1.0) }
    }
}

/// How a gradient is laid over a box.
#[derive(Debug, Clone, Copy)]
pub struct GradientGeometry {
    /// Linear: degrees counter-clockwise from the x axis (DesignCraft's convention).
    pub angle: f64,
    pub radial: bool,
}

/// Direction of a gradient as DesignCraft stores it: an explicit angle, or the direction of the
/// Gradient Swatch tool's vector (the length of that vector is not reproduced).
pub fn gradient_geometry(g: &Gradient, angle: Option<f64>, vector: Option<[f64; 4]>) -> GradientGeometry {
    let radial = g.kind.eq_ignore_ascii_case("radial");
    let angle = match (angle, vector) {
        (Some(a), _) => a,
        (None, Some([x0, y0, x1, y1])) => (-(y1 - y0)).atan2(x1 - x0).to_degrees(),
        _ => 0.0,
    };
    GradientGeometry { angle, radial }
}

fn stops_css(g: &Gradient) -> String {
    let mut stops: Vec<&GradientStop> = g.stops.iter().collect();
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    stops.iter().map(|s| format!("{} {}%", Paint::stop_color(s).css(), fmt_num((s.offset.clamp(0.0, 1.0) * 100.0) as f32))).collect::<Vec<_>>().join(",")
}

/// A CSS `background-image` value for a gradient swatch, or `None` when it has no stops.
pub fn css_gradient(g: &Gradient, geom: GradientGeometry) -> Option<String> {
    if g.stops.is_empty() {
        return None;
    }
    if g.stops.len() == 1 {
        let c = Paint::stop_color(&g.stops[0]).css();
        return Some(format!("linear-gradient({c},{c})"));
    }
    let stops = stops_css(g);
    Some(if geom.radial {
        format!("radial-gradient(ellipse closest-side at 50% 50%,{stops})")
    } else {
        // CSS angles run clockwise from "up"; DesignCraft's run counter-clockwise from "right".
        let css_angle = 90.0 - geom.angle;
        format!("linear-gradient({}deg,{stops})", fmt_num(css_angle as f32))
    })
}

/// SVG `<linearGradient>`/`<radialGradient>` markup (in user space of a `w` x `h` box) with the id `id`.
pub fn svg_gradient(g: &Gradient, geom: GradientGeometry, id: &str, w: f64, h: f64) -> Option<String> {
    if g.stops.is_empty() {
        return None;
    }
    let mut stops: Vec<&GradientStop> = g.stops.iter().collect();
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    let stop_tags: String = stops
        .iter()
        .map(|s| {
            let c = Paint::stop_color(s);
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            format!("<stop offset=\"{}\" stop-color=\"#{:02x}{:02x}{:02x}\" stop-opacity=\"{}\"/>", fmt_num(s.offset.clamp(0.0, 1.0)), q(c.r), q(c.g), q(c.b), fmt_num(c.a))
        })
        .collect();
    if geom.radial {
        let (cx, cy) = ((w / 2.0) as f32, (h / 2.0) as f32);
        let k = (h / w.max(1e-6)) as f32;
        return Some(format!(
            "<radialGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" cx=\"{}\" cy=\"{}\" r=\"{}\" gradientTransform=\"translate({} {}) scale(1 {}) translate({} {})\">{stop_tags}</radialGradient>",
            fmt_num(cx),
            fmt_num(cy),
            fmt_num(cx),
            fmt_num(cx),
            fmt_num(cy),
            fmt_num(k),
            fmt_num(-cx),
            fmt_num(-cy)
        ));
    }
    let a = geom.angle.to_radians();
    let half = (w * a.cos().abs() + h * a.sin().abs()) / 2.0;
    let (dx, dy) = (a.cos() * half, -a.sin() * half);
    let (cx, cy) = (w / 2.0, h / 2.0);
    Some(format!(
        "<linearGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">{stop_tags}</linearGradient>",
        fmt_num((cx - dx) as f32),
        fmt_num((cy - dy) as f32),
        fmt_num((cx + dx) as f32),
        fmt_num((cy + dy) as f32)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint() -> Paint {
        let sw = |name: &str, value: SwatchValue| Swatch { name: name.into(), value };
        Paint::new(vec![
            sw("[None]", SwatchValue::None),
            sw("[Paper]", SwatchValue::Paper { color: ColorValue::Rgb { r: 1.0, g: 1.0, b: 1.0 } }),
            sw("[Black]", SwatchValue::Color { color: ColorValue::Cmyk { c: 0.0, m: 0.0, y: 0.0, k: 1.0 } }),
            sw("Sunset", SwatchValue::Color { color: ColorValue::Cmyk { c: 0.0, m: 0.62, y: 0.78, k: 0.0 } }),
            sw("Half", SwatchValue::Tint { base: "Sunset".into(), tint: 0.5 }),
            sw("Mid", SwatchValue::Color { color: ColorValue::Gray { k: 0.5 } }),
            sw("Fade", SwatchValue::Gradient {
                gradient: Gradient {
                    kind: "Linear".into(),
                    stops: vec![
                        GradientStop { offset: 0.0, color: ColorValue::Rgb { r: 1.0, g: 0.0, b: 0.0 }, opacity: 1.0 },
                        GradientStop { offset: 1.0, color: ColorValue::Rgb { r: 0.0, g: 0.0, b: 1.0 }, opacity: 0.5 },
                    ],
                },
            }),
        ])
    }

    #[test]
    fn cmyk_gray_and_tints_become_srgb() {
        let p = paint();
        // DesignCraft draws K=100 as a warm near-black, not pure black.
        assert_eq!(p.resolve("[Black]", 1.0).unwrap().css(), "#1c1c1b");
        assert_eq!(p.resolve("[Paper]", 1.0).unwrap().css(), "#ffffff");
        assert_eq!(p.resolve("Sunset", 1.0).unwrap().css(), "#ef783e");
        // A 50% tint of Sunset scales the inks.
        assert_eq!(p.resolve("Half", 1.0).unwrap().css(), p.resolve("Sunset", 0.5).unwrap().css());
        assert_eq!(p.resolve("Mid", 1.0).unwrap().css(), "#808080");
        let k70 = p.resolve("[Black]", 0.7).unwrap();
        assert!(k70.r > 0.2 && k70.r < 0.45 && (k70.r - k70.g).abs() < 0.02, "{k70:?}");
        assert!(p.resolve("[None]", 1.0).is_none());
        assert!(p.resolve("missing", 1.0).is_none());
        assert!(p.is_cmyk("Half") && !p.is_cmyk("Mid"));
    }

    #[test]
    fn missing_special_swatches_still_resolve() {
        let p = Paint::new(vec![]);
        assert_eq!(p.resolve("[Black]", 1.0).unwrap().css(), "#1c1c1b");
        assert_eq!(p.resolve("[Paper]", 1.0).unwrap().css(), "#ffffff");
        assert!(p.resolve("[None]", 1.0).is_none());
    }

    #[test]
    fn gradients_map_to_css_with_the_angle_convention_flipped() {
        let p = paint();
        let g = p.gradient("Fade").unwrap();
        let css = css_gradient(g, gradient_geometry(g, Some(0.0), None)).unwrap();
        assert_eq!(css, "linear-gradient(90deg,#ff0000 0%,rgba(0,0,255,0.502) 100%)");
        let up = css_gradient(g, gradient_geometry(g, Some(90.0), None)).unwrap();
        assert!(up.starts_with("linear-gradient(0deg,"), "{up}");
        let radial = Gradient { kind: "Radial".into(), stops: g.stops.clone() };
        assert!(css_gradient(&radial, gradient_geometry(&radial, None, None)).unwrap().starts_with("radial-gradient(ellipse closest-side"));
        assert!(css_gradient(&Gradient::default(), GradientGeometry { angle: 0.0, radial: false }).is_none());
    }

    #[test]
    fn the_cmyk_table_matches_what_designcraft_draws() {
        // Values read from DesignCraft's own rendering of its sample magazine.
        let px = |c, m, y, k| {
            let [r, g, b] = cmyk_to_srgb(c, m, y, k);
            [(r * 255.0).round() as i32, (g * 255.0).round() as i32, (b * 255.0).round() as i32]
        };
        let near = |a: [i32; 3], b: [i32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1);
        assert!(near(px(0.62, 0.95, 0.30, 0.25), [103, 37, 89]));
        assert!(near(px(0.0, 0.62, 0.78, 0.0), [239, 121, 63]));
        assert_eq!(px(1.0, 0.0, 0.0, 0.0), [0, 159, 227]);
        assert!(near(px(0.0, 0.03, 0.08, 0.0), [255, 248, 238]));
        assert_eq!(px(0.0, 0.0, 0.0, 0.0), [255, 255, 255]);
        // Out-of-range input is clamped instead of reading outside the table.
        assert_eq!(px(2.0, -1.0, f32::NAN, 0.0), px(1.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn a_gradient_vector_gives_the_direction() {
        let g = Gradient { kind: "Linear".into(), stops: vec![] };
        // Straight down in y-down coordinates is -90 degrees counter-clockwise.
        let geom = gradient_geometry(&g, None, Some([0.0, 0.0, 0.0, 100.0]));
        assert!((geom.angle + 90.0).abs() < 1e-9);
    }

    #[test]
    fn svg_linear_gradient_spans_the_box_diagonal_for_an_angle() {
        let p = paint();
        let g = p.gradient("Fade").unwrap();
        let svg = svg_gradient(g, GradientGeometry { angle: 0.0, radial: false }, "g1", 200.0, 100.0).unwrap();
        assert!(svg.contains("x1=\"0\" y1=\"50\" x2=\"200\" y2=\"50\""), "{svg}");
        assert!(svg.contains("stop-opacity=\"0.5\""));
    }
}
