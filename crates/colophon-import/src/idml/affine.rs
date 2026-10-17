//! 2D affine maths for IDML `ItemTransform` matrices.
//!
//! IDML writes `a b c d tx ty` in the PostScript/SVG convention: `x' = a*x + c*y + tx`,
//! `y' = b*x + d*y + ty`, with y growing downwards. A positive rotation angle in InDesign's
//! UI is counter-clockwise, which shows up here as `b = -sin`, `c = +sin`.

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

    /// Parses `"a b c d tx ty"`; anything else (including an absent attribute) is the identity.
    pub fn parse(s: Option<&str>) -> Affine {
        let n: Vec<f64> = s.unwrap_or("").split_whitespace().filter_map(|v| v.parse().ok()).collect();
        match n.as_slice() {
            [a, b, c, d, e, f] => Affine { a: *a, b: *b, c: *c, d: *d, e: *e, f: *f },
            _ => Affine::IDENTITY,
        }
    }

    pub fn translate(x: f64, y: f64) -> Affine {
        Affine { e: x, f: y, ..Affine::IDENTITY }
    }

    pub fn scale(s: f64) -> Affine {
        Affine { a: s, d: s, ..Affine::IDENTITY }
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// The transform that applies `self` first and `outer` second.
    pub fn then(&self, outer: &Affine) -> Affine {
        Affine {
            a: outer.a * self.a + outer.c * self.b,
            b: outer.b * self.a + outer.d * self.b,
            c: outer.a * self.c + outer.c * self.d,
            d: outer.b * self.c + outer.d * self.d,
            e: outer.a * self.e + outer.c * self.f + outer.e,
            f: outer.b * self.e + outer.d * self.f + outer.f,
        }
    }

    pub fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    /// Length of the image of the x axis (horizontal scale factor).
    pub fn sx(&self) -> f64 {
        self.a.hypot(self.b)
    }

    /// Length of the image of the y axis (vertical scale factor).
    pub fn sy(&self) -> f64 {
        self.c.hypot(self.d)
    }

    /// Clockwise rotation in degrees (CSS convention), in `(-180, 180]`.
    pub fn rotation_deg(&self) -> f64 {
        let r = self.b.atan2(self.a).to_degrees();
        if r.abs() < 1e-3 { 0.0 } else { r }
    }

    /// True when the matrix is a rotation + uniform-or-not scale + translation, i.e. a
    /// rectangle stays a rectangle and the pieces above describe it exactly.
    pub fn is_simple(&self) -> bool {
        let (sx, sy) = (self.sx(), self.sy());
        if sx < 1e-9 || sy < 1e-9 || self.det() < 0.0 {
            return false;
        }
        // x and y axes must stay perpendicular.
        ((self.a * self.c + self.b * self.d) / (sx * sy)).abs() < 0.01
    }
}

/// An axis-aligned box in some coordinate space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub l: f64,
    pub t: f64,
    pub r: f64,
    pub b: f64,
}

impl Bounds {
    pub fn empty() -> Bounds {
        Bounds { l: f64::INFINITY, t: f64::INFINITY, r: f64::NEG_INFINITY, b: f64::NEG_INFINITY }
    }

    pub fn is_empty(&self) -> bool {
        self.l > self.r || self.t > self.b
    }

    pub fn add(&mut self, x: f64, y: f64) {
        self.l = self.l.min(x);
        self.t = self.t.min(y);
        self.r = self.r.max(x);
        self.b = self.b.max(y);
    }

    pub fn w(&self) -> f64 {
        self.r - self.l
    }

    pub fn h(&self) -> f64 {
        self.b - self.t
    }

    pub fn center(&self) -> (f64, f64) {
        ((self.l + self.r) / 2.0, (self.t + self.b) / 2.0)
    }

    pub fn overlap_area(&self, o: &Bounds) -> f64 {
        let w = (self.r.min(o.r) - self.l.max(o.l)).max(0.0);
        let h = (self.b.min(o.b) - self.t.max(o.t)).max(0.0);
        w * h
    }

    /// Bounds of this box after `m` (the box of its four transformed corners).
    pub fn transformed(&self, m: &Affine) -> Bounds {
        let mut o = Bounds::empty();
        for (x, y) in [(self.l, self.t), (self.r, self.t), (self.r, self.b), (self.l, self.b)] {
            let (px, py) = m.apply(x, y);
            o.add(px, py);
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn parse_and_apply() {
        let m = Affine::parse(Some("1 0 0 1 -612 -396"));
        assert_eq!(m.apply(36.0, 36.0), (-576.0, -360.0));
        assert_eq!(Affine::parse(None), Affine::IDENTITY);
        assert_eq!(Affine::parse(Some("1 2 3")), Affine::IDENTITY);
    }

    #[test]
    fn counter_clockwise_ui_rotation_is_negative_b() {
        // InDesign rotation of +90 (counter-clockwise): a=0 b=-1 c=1 d=0.
        let m = Affine::parse(Some("0 -1 1 0 0 0"));
        // The x axis points up on screen (y down), i.e. counter-clockwise: CSS rotation -90.
        assert_eq!(m.apply(1.0, 0.0), (0.0, -1.0));
        assert!(close(m.rotation_deg(), -90.0));
        assert!(m.is_simple());
    }

    #[test]
    fn composition_applies_inner_first() {
        let inner = Affine::scale(2.0);
        let outer = Affine::translate(10.0, 5.0);
        let both = inner.then(&outer);
        assert_eq!(both.apply(1.0, 1.0), (12.0, 7.0));
        assert_eq!(outer.then(&inner).apply(1.0, 1.0), (22.0, 12.0));
    }

    #[test]
    fn mirror_and_skew_are_not_simple() {
        assert!(!Affine::parse(Some("-1 0 0 1 0 0")).is_simple());
        assert!(!Affine::parse(Some("1 0 0.3 1 0 0")).is_simple());
        assert!(Affine::parse(Some("2 0 0 3 0 0")).is_simple());
    }

    #[test]
    fn bounds_math() {
        let b = Bounds { l: 0.0, t: 0.0, r: 10.0, b: 20.0 };
        let t = b.transformed(&Affine::parse(Some("0 1 -1 0 0 0")));
        assert!(close(t.l, -20.0) && close(t.r, 0.0) && close(t.t, 0.0) && close(t.b, 10.0));
        assert!(close(b.overlap_area(&Bounds { l: 5.0, t: 10.0, r: 15.0, b: 30.0 }), 50.0));
    }
}
