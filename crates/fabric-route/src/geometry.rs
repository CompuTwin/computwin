//! Exact copper overlap tests.
//!
//! Every copper item reduces to capsules (a segment swept by a disk: wires,
//! circular pads, oval pads) and polygons (rectangular and polygonal pads,
//! planes) with an optional aperture width. Tests run on doubled integer
//! coordinates so a width `w` is the exact doubled radius, and every product
//! fits in 128 bits because coordinates are bounded by
//! [`crate::units::MAX_COORDINATE_NM`]. Touching copper counts as overlap.

use serde::{Deserialize, Serialize};

use crate::units::Point;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    /// A segment `a`-`b` swept by a disk of diameter `width` (nm). A circle is
    /// a capsule with `a == b`.
    Capsule { a: Point, b: Point, width: u64 },
    /// A closed polygon (last point need not repeat the first), outlined by a
    /// pen of diameter `aperture` (nm, usually zero).
    Polygon { points: Vec<Point>, aperture: u64 },
}

/// Axis-aligned bounds in nm, expanded by half the width, rounded outward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

impl Bounds {
    pub fn overlaps(&self, other: &Bounds) -> bool {
        self.min.x <= other.max.x
            && other.min.x <= self.max.x
            && self.min.y <= other.max.y
            && other.min.y <= self.max.y
    }

    pub fn union(&self, other: &Bounds) -> Bounds {
        Bounds {
            min: Point::new(self.min.x.min(other.min.x), self.min.y.min(other.min.y)),
            max: Point::new(self.max.x.max(other.max.x), self.max.y.max(other.max.y)),
        }
    }
}

impl Shape {
    pub fn circle(center: Point, diameter: u64) -> Shape {
        Shape::Capsule {
            a: center,
            b: center,
            width: diameter,
        }
    }

    pub fn bounds(&self) -> Bounds {
        let (points, width): (Vec<Point>, u64) = match self {
            Shape::Capsule { a, b, width } => (vec![*a, *b], *width),
            Shape::Polygon { points, aperture } => (points.clone(), *aperture),
        };
        let half = i64::try_from(width.div_ceil(2)).unwrap_or(i64::MAX / 4);
        let min_x = points.iter().map(|p| p.x).min().unwrap_or(0);
        let min_y = points.iter().map(|p| p.y).min().unwrap_or(0);
        let max_x = points.iter().map(|p| p.x).max().unwrap_or(0);
        let max_y = points.iter().map(|p| p.y).max().unwrap_or(0);
        Bounds {
            min: Point::new(min_x - half, min_y - half),
            max: Point::new(max_x + half, max_y + half),
        }
    }
}

type P = (i128, i128);

fn dbl(p: Point) -> P {
    (i128::from(p.x) * 2, i128::from(p.y) * 2)
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn dot(a: P, b: P) -> i128 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: P, b: P) -> i128 {
    a.0 * b.1 - a.1 * b.0
}

/// Whether `p` lies within distance `r` of segment `a`-`b` (doubled units).
fn point_segment_within(p: P, a: P, b: P, r: i128, strict: bool) -> bool {
    if strict && r <= 0 {
        return false;
    }
    let ab = sub(b, a);
    let ap = sub(p, a);
    let len2 = dot(ab, ab);
    let r2 = r * r;
    if len2 == 0 {
        return if strict {
            dot(ap, ap) < r2
        } else {
            dot(ap, ap) <= r2
        };
    }
    let t = dot(ap, ab);
    if t <= 0 {
        return if strict {
            dot(ap, ap) < r2
        } else {
            dot(ap, ap) <= r2
        };
    }
    if t >= len2 {
        let bp = sub(p, b);
        return if strict {
            dot(bp, bp) < r2
        } else {
            dot(bp, bp) <= r2
        };
    }
    let c = cross(ab, ap);
    // Perpendicular distance squared is c^2 / len2.
    let c = c.unsigned_abs();
    let lhs = c * c;
    let rhs = r2.unsigned_abs() * len2.unsigned_abs();
    if strict {
        lhs < rhs
    } else {
        lhs <= rhs
    }
}

fn orientation(a: P, b: P, c: P) -> i32 {
    cross(sub(b, a), sub(c, a)).signum() as i32
}

fn on_segment(a: P, b: P, p: P) -> bool {
    p.0 >= a.0.min(b.0) && p.0 <= a.0.max(b.0) && p.1 >= a.1.min(b.1) && p.1 <= a.1.max(b.1)
}

fn segments_intersect(a: P, b: P, c: P, d: P) -> bool {
    let o1 = orientation(a, b, c);
    let o2 = orientation(a, b, d);
    let o3 = orientation(c, d, a);
    let o4 = orientation(c, d, b);
    if o1 != o2 && o3 != o4 {
        return true;
    }
    (o1 == 0 && on_segment(a, b, c))
        || (o2 == 0 && on_segment(a, b, d))
        || (o3 == 0 && on_segment(c, d, a))
        || (o4 == 0 && on_segment(c, d, b))
}

fn segment_segment_within(a: P, b: P, c: P, d: P, r: i128, strict: bool) -> bool {
    if strict && r <= 0 {
        return false;
    }
    segments_intersect(a, b, c, d)
        || point_segment_within(a, c, d, r, strict)
        || point_segment_within(b, c, d, r, strict)
        || point_segment_within(c, a, b, r, strict)
        || point_segment_within(d, a, b, r, strict)
}

/// Point in polygon, boundary included, by exact crossing number.
fn point_in_polygon(p: P, poly: &[P]) -> bool {
    let n = poly.len();
    if n == 0 {
        return false;
    }
    let mut inside = false;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        if point_segment_within(p, a, b, 0, false) {
            return true;
        }
        if (a.1 > p.1) != (b.1 > p.1) {
            // p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y), multiplied out.
            let lhs = (p.0 - a.0) * (b.1 - a.1);
            let rhs = (p.1 - a.1) * (b.0 - a.0);
            let crosses = if b.1 > a.1 { lhs < rhs } else { lhs > rhs };
            if crosses {
                inside = !inside;
            }
        }
    }
    inside
}

fn edges(poly: &[P]) -> impl Iterator<Item = (P, P)> + '_ {
    let n = poly.len();
    (0..n).map(move |i| (poly[i], poly[(i + 1) % n]))
}

/// Exact copper overlap of two shapes on the same layer.
pub fn overlaps(s1: &Shape, s2: &Shape) -> bool {
    overlaps_with_strictness(s1, s2, false)
}

/// Exact strict copper overlap (`dist < sum of radii`), excluding exact boundary touching.
pub fn overlaps_strict(s1: &Shape, s2: &Shape) -> bool {
    overlaps_with_strictness(s1, s2, true)
}

fn overlaps_with_strictness(s1: &Shape, s2: &Shape, strict: bool) -> bool {
    if !s1.bounds().overlaps(&s2.bounds()) {
        return false;
    }
    match (s1, s2) {
        (
            Shape::Capsule { a, b, width },
            Shape::Capsule {
                a: c,
                b: d,
                width: w2,
            },
        ) => segment_segment_within(
            dbl(*a),
            dbl(*b),
            dbl(*c),
            dbl(*d),
            i128::from(*width) + i128::from(*w2),
            strict,
        ),
        (Shape::Capsule { a, b, width }, Shape::Polygon { points, aperture })
        | (Shape::Polygon { points, aperture }, Shape::Capsule { a, b, width }) => {
            let poly: Vec<P> = points.iter().copied().map(dbl).collect();
            let (a, b) = (dbl(*a), dbl(*b));
            let r = i128::from(*width) + i128::from(*aperture);
            if strict && r <= 0 {
                return false;
            }
            point_in_polygon(a, &poly)
                || point_in_polygon(b, &poly)
                || edges(&poly).any(|(c, d)| segment_segment_within(a, b, c, d, r, strict))
        }
        (
            Shape::Polygon {
                points: p1,
                aperture: a1,
            },
            Shape::Polygon {
                points: p2,
                aperture: a2,
            },
        ) => {
            let q1: Vec<P> = p1.iter().copied().map(dbl).collect();
            let q2: Vec<P> = p2.iter().copied().map(dbl).collect();
            let r = i128::from(*a1) + i128::from(*a2);
            if strict && r <= 0 {
                return false;
            }
            q1.iter().any(|p| point_in_polygon(*p, &q2))
                || q2.iter().any(|p| point_in_polygon(*p, &q1))
                || edges(&q1).any(|(a, b)| {
                    edges(&q2).any(|(c, d)| segment_segment_within(a, b, c, d, r, strict))
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i64, y: i64) -> Point {
        Point::new(x, y)
    }

    fn square(x0: i64, y0: i64, x1: i64, y1: i64) -> Shape {
        Shape::Polygon {
            points: vec![p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)],
            aperture: 0,
        }
    }

    #[test]
    fn wire_end_inside_rect_pad_connects() {
        let pad = square(-100, -100, 100, 100);
        let wire = Shape::Capsule {
            a: p(0, 0),
            b: p(1000, 0),
            width: 10,
        };
        assert!(overlaps(&pad, &wire));
        let away = Shape::Capsule {
            a: p(106, 0),
            b: p(1000, 0),
            width: 10,
        };
        // 106 - 5 = 101 > 100: just clear of the pad.
        assert!(!overlaps(&pad, &away));
        let touching = Shape::Capsule {
            a: p(105, 0),
            b: p(1000, 0),
            width: 10,
        };
        assert!(overlaps(&pad, &touching));
    }

    #[test]
    fn odd_widths_are_exact() {
        // Two parallel wires 7 nm apart (centers), widths 7 and 7: touching.
        let a = Shape::Capsule {
            a: p(0, 0),
            b: p(100, 0),
            width: 7,
        };
        let b = Shape::Capsule {
            a: p(0, 7),
            b: p(100, 7),
            width: 7,
        };
        assert!(overlaps(&a, &b));
        let c = Shape::Capsule {
            a: p(0, 8),
            b: p(100, 8),
            width: 7,
        };
        assert!(!overlaps(&a, &c));
    }

    #[test]
    fn circle_pad_containment() {
        let pad = Shape::circle(p(0, 0), 1000);
        assert!(overlaps(&pad, &Shape::circle(p(500, 0), 0)));
        assert!(!overlaps(&pad, &Shape::circle(p(501, 0), 0)));
        // Diagonal: 354^2 * 2 = 250632 > 250000; 353^2 * 2 = 249218.
        assert!(overlaps(&pad, &Shape::circle(p(353, 353), 0)));
        assert!(!overlaps(&pad, &Shape::circle(p(354, 354), 0)));
    }

    #[test]
    fn concave_polygon_containment() {
        // An L shape; (150, 150) is in the notch.
        let l = Shape::Polygon {
            points: vec![
                p(0, 0),
                p(200, 0),
                p(200, 100),
                p(100, 100),
                p(100, 200),
                p(0, 200),
            ],
            aperture: 0,
        };
        assert!(overlaps(&l, &Shape::circle(p(50, 150), 0)));
        assert!(!overlaps(&l, &Shape::circle(p(150, 150), 0)));
        assert!(overlaps(&l, &Shape::circle(p(100, 150), 0)));
    }

    #[test]
    fn crossing_wires_overlap() {
        let a = Shape::Capsule {
            a: p(-100, 0),
            b: p(100, 0),
            width: 0,
        };
        let b = Shape::Capsule {
            a: p(0, -100),
            b: p(0, 100),
            width: 0,
        };
        assert!(overlaps(&a, &b));
    }
}
