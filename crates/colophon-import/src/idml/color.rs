//! Swatches (`Resources/Graphic.xml`): colours, tints and gradients, converted to sRGB.
//!
//! CMYK is converted by interpolating between the sRGB values InDesign shows for the eight
//! full-strength process combinations (the usual SWOP-to-sRGB look: cyan #00AEEF, magenta
//! #EC008C, yellow #FFF200 ...). It is an approximation, not a colour-managed conversion; pure
//! black (K only) maps to a plain grey ramp so black text stays #000000.

use colophon_core::geom::Color;
use roxmltree::Document;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Space {
    /// 0..100 each.
    Cmyk([f64; 4]),
    /// 0..255 each.
    Rgb([f64; 3]),
    /// L 0..100, a and b about -128..127 (D50).
    Lab([f64; 3]),
}

#[derive(Debug, Clone)]
enum Swatch {
    None,
    Paper,
    Solid(Space),
    Tint { base: String, pct: f64 },
    Gradient { radial: bool, stops: Vec<(String, f64)> },
    /// Mixed inks and anything else we cannot evaluate.
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    None,
    Solid(Color),
    Gradient { radial: bool, stops: Vec<(Color, f64)> },
}

#[derive(Debug, Default)]
pub struct Swatches {
    by_id: HashMap<String, Swatch>,
    /// Swatches that were referenced but could not be evaluated (for the report).
    pub unsupported: std::cell::RefCell<Vec<String>>,
}

impl Swatches {
    pub fn from_graphic(xml: Option<&str>) -> Swatches {
        let mut s = Swatches::default();
        s.by_id.insert("Swatch/None".into(), Swatch::None);
        s.by_id.insert("Color/Black".into(), Swatch::Solid(Space::Cmyk([0.0, 0.0, 0.0, 100.0])));
        s.by_id.insert("Color/Paper".into(), Swatch::Paper);
        s.by_id.insert("Color/Registration".into(), Swatch::Solid(Space::Cmyk([100.0, 100.0, 100.0, 100.0])));
        let Some(doc) = xml.and_then(|x| Document::parse(x).ok()) else { return s };
        for n in doc.root_element().children().filter(|c| c.is_element()) {
            let Some(id) = n.attribute("Self") else { continue };
            let nums = |k: &str| -> Vec<f64> { n.attribute(k).unwrap_or("").split_whitespace().filter_map(|v| v.parse().ok()).collect() };
            let sw = match n.tag_name().name() {
                "Color" => {
                    let v = nums("ColorValue");
                    match (n.attribute("Space").unwrap_or(""), v.as_slice()) {
                        ("CMYK", [c, m, y, k]) => Swatch::Solid(Space::Cmyk([*c, *m, *y, *k])),
                        ("RGB", [r, g, b]) => Swatch::Solid(Space::Rgb([*r, *g, *b])),
                        ("LAB", [l, a, b]) => Swatch::Solid(Space::Lab([*l, *a, *b])),
                        _ => Swatch::Other,
                    }
                }
                "Swatch" => Swatch::None,
                "Tint" => Swatch::Tint { base: n.attribute("BaseColor").unwrap_or("").to_string(), pct: n.attribute("TintValue").and_then(|v| v.parse().ok()).unwrap_or(100.0) },
                "Gradient" => {
                    let stops = n
                        .children()
                        .filter(|c| c.is_element() && c.tag_name().name() == "GradientStop")
                        .map(|g| (g.attribute("StopColor").unwrap_or("").to_string(), g.attribute("Location").and_then(|v| v.parse().ok()).unwrap_or(0.0)))
                        .collect();
                    Swatch::Gradient { radial: n.attribute("Type") == Some("Radial"), stops }
                }
                "MixedInk" | "MixedInkGroup" => Swatch::Other,
                _ => continue,
            };
            s.by_id.insert(id.to_string(), sw);
        }
        s
    }

    /// The paint a swatch reference stands for, with an optional extra tint (percent).
    /// `None` means the swatch is unknown or cannot be evaluated.
    pub fn paint(&self, id: &str, tint: Option<f64>) -> Option<Paint> {
        let tint = tint.filter(|t| *t >= 0.0 && *t < 100.0);
        match self.by_id.get(id)? {
            Swatch::None => Some(Paint::None),
            Swatch::Gradient { radial, stops } => {
                let mut out = vec![];
                for (c, loc) in stops {
                    match self.paint(c, tint)? {
                        Paint::Solid(col) => out.push((col, *loc)),
                        _ => return None,
                    }
                }
                (out.len() >= 2).then_some(Paint::Gradient { radial: *radial, stops: out })
            }
            _ => match self.space(id, 0)? {
                None => Some(Paint::Solid(Color::WHITE)),
                Some((space, pct)) => Some(Paint::Solid(to_srgb(space, pct * tint.unwrap_or(100.0) / 100.0))),
            },
        }
    }

    /// Solid colour only (text, strokes). Gradients fall back to their first stop.
    pub fn solid(&self, id: &str, tint: Option<f64>) -> Option<Option<Color>> {
        match self.paint(id, tint) {
            Some(Paint::None) => Some(None),
            Some(Paint::Solid(c)) => Some(Some(c)),
            Some(Paint::Gradient { stops, .. }) => Some(stops.first().map(|s| s.0)),
            None => {
                self.note_unsupported(id);
                None
            }
        }
    }

    pub fn note_unsupported(&self, id: &str) {
        let mut u = self.unsupported.borrow_mut();
        if !u.iter().any(|x| x == id) {
            u.push(id.to_string());
        }
    }

    /// `Some(None)`: paper (white); `Some(Some((space, tint%)))`: a colour; `None`: not a colour.
    #[allow(clippy::type_complexity)]
    fn space(&self, id: &str, depth: u8) -> Option<Option<(Space, f64)>> {
        if depth > 8 {
            return None;
        }
        match self.by_id.get(id)? {
            Swatch::Paper => Some(None),
            Swatch::Solid(s) => Some(Some((*s, 100.0))),
            Swatch::Tint { base, pct } => match self.space(base, depth + 1)? {
                None => Some(None),
                Some((s, p)) => Some(Some((s, p * pct / 100.0))),
            },
            _ => None,
        }
    }
}

/// Converts a colour at `tint` percent (100 = full strength) to sRGB.
pub fn to_srgb(space: Space, tint: f64) -> Color {
    let t = (tint / 100.0).clamp(0.0, 1.0);
    let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    match space {
        Space::Cmyk([c, m, y, k]) => {
            let (c, m, y, k) = ((c * t / 100.0).clamp(0.0, 1.0), (m * t / 100.0).clamp(0.0, 1.0), (y * t / 100.0).clamp(0.0, 1.0), (k * t / 100.0).clamp(0.0, 1.0));
            if c == 0.0 && m == 0.0 && y == 0.0 {
                let g = byte(255.0 * (1.0 - k));
                return Color::rgb(g, g, g);
            }
            let rgb = cmyk_to_rgb(c, m, y, k);
            Color::rgb(byte(rgb[0]), byte(rgb[1]), byte(rgb[2]))
        }
        Space::Rgb([r, g, b]) => Color::rgb(byte(255.0 - (255.0 - r) * t), byte(255.0 - (255.0 - g) * t), byte(255.0 - (255.0 - b) * t)),
        Space::Lab([l, a, b]) => {
            let l = 100.0 - (100.0 - l) * t;
            let [r, g, bl] = lab_to_srgb(l, a * t, b * t);
            Color::rgb(byte(r), byte(g), byte(bl))
        }
    }
}

/// sRGB of the process colour with the given 0..1 inks.
fn cmyk_to_rgb(c: f64, m: f64, y: f64, k: f64) -> [f64; 3] {
    // sRGB of CMY at full strength, indexed by bits (c, m, y).
    const CORNERS: [[f64; 3]; 8] = [
        [255.0, 255.0, 255.0], // none
        [255.0, 242.0, 0.0],   // y
        [236.0, 0.0, 140.0],   // m
        [237.0, 28.0, 36.0],   // m + y (red)
        [0.0, 174.0, 239.0],   // c
        [0.0, 166.0, 81.0],    // c + y (green)
        [46.0, 49.0, 146.0],   // c + m (blue)
        [55.0, 52.0, 53.0],    // c + m + y
    ];
    let mut rgb = [0.0; 3];
    for (i, corner) in CORNERS.iter().enumerate() {
        let w = (if i & 4 != 0 { c } else { 1.0 - c }) * (if i & 2 != 0 { m } else { 1.0 - m }) * (if i & 1 != 0 { y } else { 1.0 - y });
        for (o, v) in rgb.iter_mut().zip(corner) {
            *o += w * v;
        }
    }
    // Black ink darkens towards the "K only" level InDesign shows (about 14 % of white).
    let f = 1.0 - 0.863 * k;
    [rgb[0] * f, rgb[1] * f, rgb[2] * f]
}

fn lab_to_srgb(l: f64, a: f64, b: f64) -> [f64; 3] {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let finv = |t: f64| {
        let t3 = t * t * t;
        if t3 > 216.0 / 24389.0 { t3 } else { (116.0 * t - 16.0) / (24389.0 / 27.0) }
    };
    // D50 white point.
    let (x, y, z) = (0.96422 * finv(fx), finv(fy), 0.82521 * finv(fz));
    // XYZ (D50) -> linear sRGB (Bradford-adapted).
    let lin = [3.1338561 * x - 1.6168667 * y - 0.4906146 * z, -0.9787684 * x + 1.9161415 * y + 0.0334540 * z, 0.0719453 * x - 0.2289914 * y + 1.4052427 * z];
    lin.map(|v| {
        let v = v.clamp(0.0, 1.0);
        255.0 * if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAPHIC: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Graphic xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="10.0">
  <Color Self="Color/Cyan" Name="Cyan" Model="Process" Space="CMYK" ColorValue="100 0 0 0"/>
  <Color Self="Color/Brand" Name="Brand" Model="Process" Space="RGB" ColorValue="1 164 189"/>
  <Color Self="Color/LabWhite" Name="LabWhite" Model="Process" Space="LAB" ColorValue="100 0 0"/>
  <Tint Self="Tint/half-black" Name="half" BaseColor="Color/Black" TintValue="50"/>
  <Gradient Self="Gradient/g1" Name="g" Type="Linear">
    <GradientStop Self="s1" StopColor="Color/Cyan" Location="0"/>
    <GradientStop Self="s2" StopColor="Color/Brand" Location="100" Midpoint="50"/>
  </Gradient>
  <Swatch Self="Swatch/None" Name="None"/>
</idPkg:Graphic>"##;

    #[test]
    fn built_ins_and_cmyk() {
        let s = Swatches::from_graphic(Some(GRAPHIC));
        assert_eq!(s.paint("Color/Black", None), Some(Paint::Solid(Color::rgb(0, 0, 0))));
        assert_eq!(s.paint("Color/Paper", None), Some(Paint::Solid(Color::WHITE)));
        assert_eq!(s.paint("Swatch/None", None), Some(Paint::None));
        assert_eq!(s.paint("Color/Cyan", None), Some(Paint::Solid(Color::rgb(0, 174, 239))));
        assert_eq!(s.paint("Color/Nope", None), None);
    }

    #[test]
    fn rgb_lab_and_tints() {
        let s = Swatches::from_graphic(Some(GRAPHIC));
        assert_eq!(s.paint("Color/Brand", None), Some(Paint::Solid(Color::rgb(1, 164, 189))));
        let Some(Paint::Solid(w)) = s.paint("Color/LabWhite", None) else { panic!() };
        assert!(w.r >= 253 && w.g >= 253 && w.b >= 253, "{w}");
        assert_eq!(s.paint("Tint/half-black", None), Some(Paint::Solid(Color::rgb(128, 128, 128))));
        // An extra tint on the object multiplies with the tint swatch.
        assert_eq!(s.paint("Color/Black", Some(25.0)), Some(Paint::Solid(Color::rgb(191, 191, 191))));
        // 100 % and "no tint" (-1 in IDML) leave the colour alone.
        assert_eq!(s.paint("Color/Brand", Some(-1.0)), Some(Paint::Solid(Color::rgb(1, 164, 189))));
    }

    #[test]
    fn gradients_resolve_their_stops() {
        let s = Swatches::from_graphic(Some(GRAPHIC));
        let Some(Paint::Gradient { radial, stops }) = s.paint("Gradient/g1", None) else { panic!() };
        assert!(!radial);
        assert_eq!(stops, vec![(Color::rgb(0, 174, 239), 0.0), (Color::rgb(1, 164, 189), 100.0)]);
    }

    #[test]
    fn missing_graphic_file_still_has_built_ins() {
        let s = Swatches::from_graphic(None);
        assert_eq!(s.paint("Color/Black", None), Some(Paint::Solid(Color::BLACK)));
    }
}
