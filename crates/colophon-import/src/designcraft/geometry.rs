//! Affine maths and path bounds in DesignCraft's coordinate system (points, y down).

use super::model::{Item, PathData};

/// `[a, b, c, d, e, f]`: `x' = a*x + c*y + e`, `y' = b*x + d*y + f` (the order kurbo and
/// DesignCraft serialise).
pub type Affine = [f64; 6];

pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a * b`: applies `b` first, then `a`.
pub fn mul(a: &Affine, b: &Affine) -> Affine {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

pub fn apply(m: &Affine, p: [f64; 2]) -> [f64; 2] {
    [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
}

pub fn det(m: &Affine) -> f64 {
    m[0] * m[3] - m[1] * m[2]
}

pub fn finite(m: &Affine) -> bool {
    m.iter().all(|v| v.is_finite())
}

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Bounds {
    pub fn from_points(pts: impl IntoIterator<Item = [f64; 2]>) -> Option<Bounds> {
        let mut b: Option<Bounds> = None;
        for p in pts {
            if !p[0].is_finite() || !p[1].is_finite() {
                continue;
            }
            b = Some(match b {
                None => Bounds { x0: p[0], y0: p[1], x1: p[0], y1: p[1] },
                Some(b) => Bounds { x0: b.x0.min(p[0]), y0: b.y0.min(p[1]), x1: b.x1.max(p[0]), y1: b.y1.max(p[1]) },
            });
        }
        b
    }

    pub fn union(self, o: Bounds) -> Bounds {
        Bounds { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    pub fn center(&self) -> [f64; 2] {
        [(self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0]
    }

    pub fn intersect_area(&self, o: &Bounds) -> f64 {
        let w = (self.x1.min(o.x1) - self.x0.max(o.x0)).max(0.0);
        let h = (self.y1.min(o.y1) - self.y0.max(o.y0)).max(0.0);
        w * h
    }

    pub fn corners(&self) -> [[f64; 2]; 4] {
        [[self.x0, self.y0], [self.x1, self.y0], [self.x1, self.y1], [self.x0, self.y1]]
    }

    pub fn transformed(&self, m: &Affine) -> Bounds {
        Bounds::from_points(self.corners().into_iter().map(|c| apply(m, c))).unwrap_or(*self)
    }
}

/// Bounds of a cubic Bezier segment (exact: the end points plus the extrema of each axis).
fn cubic_bounds(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], p3: [f64; 2], pts: &mut Vec<[f64; 2]>) {
    pts.push(p0);
    pts.push(p3);
    for axis in 0..2 {
        // Derivative of the cubic: a*t^2 + b*t + c (times 3).
        let (a0, a1, a2, a3) = (p0[axis], p1[axis], p2[axis], p3[axis]);
        let a = -a0 + 3.0 * a1 - 3.0 * a2 + a3;
        let b = 2.0 * (a0 - 2.0 * a1 + a2);
        let c = a1 - a0;
        let mut roots = vec![];
        if a.abs() < 1e-12 {
            if b.abs() > 1e-12 {
                roots.push(-c / b);
            }
        } else {
            let disc = b * b - 4.0 * a * c;
            if disc >= 0.0 {
                let s = disc.sqrt();
                roots.push((-b + s) / (2.0 * a));
                roots.push((-b - s) / (2.0 * a));
            }
        }
        for t in roots.into_iter().filter(|t| *t > 0.0 && *t < 1.0) {
            let mt = 1.0 - t;
            let at = |i: usize| {
                mt * mt * mt * p0[i] + 3.0 * mt * mt * t * p1[i] + 3.0 * mt * t * t * p2[i] + t * t * t * p3[i]
            };
            pts.push([at(0), at(1)]);
        }
    }
}

/// Sample points that bound a path under `m` (anchors plus exact curve extrema).
pub fn path_points(path: &PathData, m: &Affine) -> Vec<[f64; 2]> {
    let mut pts = vec![];
    for sp in &path.subpaths {
        let n = sp.anchors.len();
        for i in 0..n {
            let a = &sp.anchors[i];
            pts.push(apply(m, a.p));
            let next = if i + 1 < n {
                Some(&sp.anchors[i + 1])
            } else if sp.closed && n > 1 {
                Some(&sp.anchors[0])
            } else {
                None
            };
            if let Some(b) = next {
                if a.has_handles() || b.has_handles() {
                    let mut seg = vec![];
                    let t = |p: [f64; 2]| apply(m, p);
                    cubic_bounds(t(a.p), t(a.h_out), t(b.h_in), t(b.p), &mut seg);
                    pts.extend(seg);
                }
            }
        }
    }
    pts
}

pub fn path_bounds(path: &PathData, m: &Affine) -> Option<Bounds> {
    Bounds::from_points(path_points(path, m))
}

/// Bounds of an item (and its descendants) in the space `parent` maps its own transform into.
pub fn item_bounds(it: &Item, parent: &Affine) -> Option<Bounds> {
    let full = mul(parent, &it.xf);
    if it.is_group() {
        return it.children().iter().filter_map(|c| item_bounds(c, &full)).reduce(Bounds::union);
    }
    path_bounds(&it.path, &full)
}

/// A transform split into the pieces Colophon can store: a box, a rotation and a flip.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    /// Centre of the item in the target space (points).
    pub center: [f64; 2],
    /// Size of the unrotated box in points, scale applied (the stroke outset is added by the caller).
    pub width: f64,
    pub height: f64,
    /// Clockwise degrees (CSS `rotate()`).
    pub rotation: f64,
    /// Mirrored along the box's own x axis (apply `scaleX(-1)` after the rotation).
    pub flipped: bool,
    /// Scale along the box's own axes.
    pub sx: f64,
    pub sy: f64,
    /// Shear that could not be expressed (ratio of shear to scale; 0 when none).
    pub shear: f64,
}

/// Splits `full` (inner space of the item to target space) for an item whose path occupies
/// `inner` in inner space.
pub fn place(full: &Affine, inner: &Bounds) -> Option<Placement> {
    if !finite(full) {
        return None;
    }
    let flipped = det(full) < 0.0;
    // Flip the first column so the remaining matrix is a rotation with positive scales.
    let (a, b) = if flipped { (-full[0], -full[1]) } else { (full[0], full[1]) };
    let (c, d) = (full[2], full[3]);
    let sx = a.hypot(b);
    if sx < 1e-9 {
        return None;
    }
    let sy = (a * d - b * c) / sx;
    if sy.abs() < 1e-9 {
        return None;
    }
    let shear = (a * c + b * d) / sx / sy.abs();
    let center = apply(full, inner.center());
    Some(Placement {
        center,
        width: inner.width() * sx,
        height: inner.height() * sy.abs(),
        rotation: normalize_degrees(b.atan2(a).to_degrees()),
        flipped,
        sx,
        sy: sy.abs(),
        shear,
    })
}

/// Maps an angle to (-180, 180] and snaps float noise to exact multiples of 90 degrees.
pub fn normalize_degrees(mut deg: f64) -> f64 {
    while deg > 180.0 {
        deg -= 360.0;
    }
    while deg <= -180.0 {
        deg += 360.0;
    }
    let snapped = (deg / 90.0).round() * 90.0;
    if (deg - snapped).abs() < 1e-6 {
        deg = snapped;
    }
    if deg == -180.0 {
        180.0
    } else if deg == 0.0 {
        0.0
    } else {
        deg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rotate(deg: f64) -> Affine {
        let r = deg.to_radians();
        [r.cos(), r.sin(), -r.sin(), r.cos(), 0.0, 0.0]
    }

    #[test]
    fn multiply_applies_the_right_hand_side_first() {
        let t = [1.0, 0.0, 0.0, 1.0, 10.0, 20.0];
        let s = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
        assert_eq!(apply(&mul(&t, &s), [1.0, 1.0]), [12.0, 22.0]);
        assert_eq!(apply(&mul(&s, &t), [1.0, 1.0]), [22.0, 42.0]);
    }

    #[test]
    fn cubic_extrema_are_exact_for_a_circle() {
        let k = 0.5522847498;
        // Quarter circle of radius 10 from (10, 0) to (0, 10).
        let mut pts = vec![];
        cubic_bounds([10.0, 0.0], [10.0, 10.0 * k], [10.0 * k, 10.0], [0.0, 10.0], &mut pts);
        let b = Bounds::from_points(pts).unwrap();
        assert!((b.x1 - 10.0).abs() < 1e-9 && (b.y1 - 10.0).abs() < 1e-9 && b.x0.abs() < 1e-9);
    }

    #[test]
    fn placement_of_a_rotated_translated_box() {
        // A 100x40 box at the origin, rotated 30 degrees about its own centre and moved.
        let centre = [50.0, 20.0];
        let rot = rotate(30.0);
        let to_origin = [1.0, 0.0, 0.0, 1.0, -centre[0], -centre[1]];
        let back = [1.0, 0.0, 0.0, 1.0, centre[0] + 200.0, centre[1] + 100.0];
        let full = mul(&back, &mul(&rot, &to_origin));
        let p = place(&full, &Bounds { x0: 0.0, y0: 0.0, x1: 100.0, y1: 40.0 }).unwrap();
        assert!((p.rotation - 30.0).abs() < 1e-9, "{p:?}");
        assert!((p.center[0] - 250.0).abs() < 1e-9 && (p.center[1] - 120.0).abs() < 1e-9);
        assert!((p.width - 100.0).abs() < 1e-9 && (p.height - 40.0).abs() < 1e-9);
        assert!(!p.flipped && p.shear.abs() < 1e-9);
    }

    #[test]
    fn a_horizontal_mirror_is_a_flip_without_rotation() {
        let full = [-1.0, 0.0, 0.0, 1.0, 830.0, 0.0];
        let p = place(&full, &Bounds { x0: 330.0, y0: 560.0, x1: 500.0, y1: 640.0 }).unwrap();
        assert!(p.flipped);
        assert_eq!(p.rotation, 0.0);
        // The box is mirrored about x = 415, so its centre moves from 415 to 415.
        assert!((p.center[0] - 415.0).abs() < 1e-9);
        assert!((p.width - 170.0).abs() < 1e-9);
    }

    #[test]
    fn scale_is_folded_into_the_box() {
        let full = [2.0, 0.0, 0.0, 3.0, 0.0, 0.0];
        let p = place(&full, &Bounds { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 }).unwrap();
        assert_eq!((p.width, p.height), (20.0, 30.0));
        assert_eq!(p.center, [10.0, 15.0]);
    }

    #[test]
    fn degenerate_transforms_are_rejected() {
        assert!(place(&[0.0; 6], &Bounds { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }).is_none());
        assert!(place(&[f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0], &Bounds { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }).is_none());
    }

    #[test]
    fn angles_are_normalised() {
        assert_eq!(normalize_degrees(270.0), -90.0);
        assert_eq!(normalize_degrees(-180.0), 180.0);
        assert_eq!(normalize_degrees(359.9999999), 0.0);
        assert_eq!(normalize_degrees(90.0000000001), 90.0);
    }
}
