//! Conservative plane fill.
//!
//! A plane polygon is not one conductor: the fill loses every area within the
//! clearance of other nets' copper, and necks narrower than the minimum fill
//! width disappear. This module computes an under-approximation of the fill
//! on a square grid, so a connection it finds is real:
//!
//! - A cell is fill only when it lies wholly inside the plane polygon and no
//!   foreign copper, grown by the board clearance, touches it. Overlap tests
//!   are the exact ones in [`crate::geometry`].
//! - Necks narrower than the minimum width are removed by keeping only cells
//!   whose center is farther than half the minimum width, plus grid margin,
//!   from every non-fill cell. Two such cells that are grid neighbours are
//!   joined by a strip of full minimum width, so the kept cells' 4-connected
//!   components are connected in the real fill.
//! - A same-net item joins a component when it overlaps the disk of the
//!   minimum width around one of the component's kept cells; that disk is
//!   inside the real fill.
//!
//! Thermal reliefs around same-net pads are not modeled. A connection the
//! grid misses is reported as unproven, never as open.

use std::collections::VecDeque;

use crate::geometry::{overlaps, Shape};
use crate::units::Point;

/// Parameters of the plane fill model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaneModel {
    /// Narrowest neck the fill keeps (nm). KiCad's default zone minimum
    /// width is 0.25 mm.
    pub min_width: u64,
}

impl Default for PlaneModel {
    fn default() -> Self {
        PlaneModel { min_width: 250_000 }
    }
}

impl PlaneModel {
    fn cell(&self) -> i64 {
        i64::try_from((self.min_width / 5).max(1_000)).unwrap_or(1_000)
    }
}

/// Grow a shape by `by` nm on every side, exactly.
pub fn grown(shape: &Shape, by: u64) -> Shape {
    match shape {
        Shape::Capsule { a, b, width } => Shape::Capsule {
            a: *a,
            b: *b,
            width: width.saturating_add(by.saturating_mul(2)),
        },
        Shape::Polygon { points, aperture } => Shape::Polygon {
            points: points.clone(),
            aperture: aperture.saturating_add(by.saturating_mul(2)),
        },
    }
}

/// Connected components of the kept fill of one plane.
pub struct PlaneFill {
    origin: Point,
    cell: i64,
    cols: usize,
    rows: usize,
    /// Component label per cell; 0 is no fill.
    labels: Vec<u32>,
    radius: u64,
    /// Number of components.
    pub components: u32,
}

impl PlaneFill {
    /// Compute the kept fill of `polygon`, avoiding `obstacles` (foreign
    /// copper on the plane's layer, already grown by the clearance).
    pub fn compute(polygon: &[Point], obstacles: &[Shape], model: &PlaneModel) -> PlaneFill {
        let cell = model.cell();
        let plane = Shape::Polygon {
            points: polygon.to_vec(),
            aperture: 0,
        };
        let b = plane.bounds();
        let cols = usize::try_from((b.max.x - b.min.x) / cell + 1).unwrap_or(0);
        let rows = usize::try_from((b.max.y - b.min.y) / cell + 1).unwrap_or(0);
        let origin = b.min;
        let square = |c: usize, r: usize| {
            let x = origin.x + cell * c as i64;
            let y = origin.y + cell * r as i64;
            Shape::Polygon {
                points: vec![
                    Point::new(x, y),
                    Point::new(x + cell, y),
                    Point::new(x + cell, y + cell),
                    Point::new(x, y + cell),
                ],
                aperture: 0,
            }
        };
        let span = |lo: i64, hi: i64, base: i64, count: usize| {
            let first = ((lo - base).div_euclid(cell) - 1).max(0);
            let last = ((hi - base).div_euclid(cell) + 1).min(count as i64 - 1);
            first..=last
        };
        let mut blocked = vec![false; cols * rows];
        let mark = |shape: &Shape, blocked: &mut Vec<bool>| {
            let sb = shape.bounds();
            for r in span(sb.min.y, sb.max.y, origin.y, rows) {
                for c in span(sb.min.x, sb.max.x, origin.x, cols) {
                    let i = r as usize * cols + c as usize;
                    if !blocked[i] && overlaps(shape, &square(c as usize, r as usize)) {
                        blocked[i] = true;
                    }
                }
            }
        };
        // Cells the polygon outline touches are not wholly inside.
        for k in 0..polygon.len() {
            let edge = Shape::Capsule {
                a: polygon[k],
                b: polygon[(k + 1) % polygon.len()],
                width: 0,
            };
            mark(&edge, &mut blocked);
        }
        for obstacle in obstacles {
            mark(obstacle, &mut blocked);
        }
        // Every cell touched by the outline is blocked. A horizontal run
        // of unblocked cells cannot cross that outline, so one exact test
        // classifies the whole run. Reuse the obstacle mask for the fill.
        let mut fill = blocked;
        for (r, row) in fill.chunks_mut(cols.max(1)).enumerate() {
            let mut inside = None;
            for (c, cell) in row.iter_mut().enumerate() {
                if *cell {
                    *cell = false;
                    inside = None;
                } else {
                    *cell = *inside.get_or_insert_with(|| overlaps(&plane, &square(c, r)));
                }
            }
        }

        // Keep cells whose nearest non-fill cell is at least ceil(r / cell) + 2
        // cells away: r for the neck, sqrt(2)/2 for the non-fill cell's extent
        // and 1/2 so the strip between neighbouring kept cells is covered.
        let radius = model.min_width / 2;
        let k = i64::try_from(radius.div_ceil(cell as u64)).unwrap_or(i64::MAX / 4) + 2;
        let d2 = squared_distance_to_empty(&fill, cols, rows);
        // Reuse the fill mask and release the distances before allocating labels.
        let mut keep = fill;
        for (cell, distance) in keep.iter_mut().zip(d2) {
            *cell = distance >= k * k;
        }

        let mut labels = vec![0u32; cols * rows];
        let mut components = 0u32;
        for start in 0..cols * rows {
            if !keep[start] || labels[start] != 0 {
                continue;
            }
            components += 1;
            labels[start] = components;
            let mut queue = VecDeque::from([start]);
            while let Some(i) = queue.pop_front() {
                let (c, r) = (i % cols, i / cols);
                let mut visit = |j: usize| {
                    if keep[j] && labels[j] == 0 {
                        labels[j] = components;
                        queue.push_back(j);
                    }
                };
                if c > 0 {
                    visit(i - 1);
                }
                if c + 1 < cols {
                    visit(i + 1);
                }
                if r > 0 {
                    visit(i - cols);
                }
                if r + 1 < rows {
                    visit(i + cols);
                }
            }
        }
        PlaneFill {
            origin,
            cell,
            cols,
            rows,
            labels,
            radius,
            components,
        }
    }

    /// Components (1-based labels) that `shape` provably joins.
    pub fn joined_by(&self, shape: &Shape) -> Vec<u32> {
        let mut out = Vec::new();
        let sb = shape.bounds();
        let reach = i64::try_from(self.radius).unwrap_or(i64::MAX / 4) + self.cell;
        let lo_c = ((sb.min.x - reach - self.origin.x).div_euclid(self.cell)).max(0);
        let hi_c =
            ((sb.max.x + reach - self.origin.x).div_euclid(self.cell)).min(self.cols as i64 - 1);
        let lo_r = ((sb.min.y - reach - self.origin.y).div_euclid(self.cell)).max(0);
        let hi_r =
            ((sb.max.y + reach - self.origin.y).div_euclid(self.cell)).min(self.rows as i64 - 1);
        for r in lo_r..=hi_r {
            for c in lo_c..=hi_c {
                let label = self.labels[r as usize * self.cols + c as usize];
                if label == 0 || out.contains(&label) {
                    continue;
                }
                let center = Point::new(
                    self.origin.x + self.cell * c + self.cell / 2,
                    self.origin.y + self.cell * r + self.cell / 2,
                );
                if overlaps(shape, &Shape::circle(center, self.radius * 2)) {
                    out.push(label);
                }
            }
        }
        out
    }
}

/// Squared grid distance from each cell to the nearest non-fill cell, with
/// everything outside the grid counting as non-fill (Felzenszwalb and
/// Huttenlocher's separable transform, exact on integers).
fn squared_distance_to_empty(fill: &[bool], cols: usize, rows: usize) -> Vec<i64> {
    if cols == 0 || rows == 0 {
        return Vec::new();
    }
    // The input is binary. Scan contiguous rows in both directions to find
    // the nearest empty cell in each column. A zero initial distance puts
    // an empty row immediately above and below the plane.
    let mut vertical = vec![0i64; cols];
    let mut distances = Vec::with_capacity(cols * rows);
    for row in fill.chunks_exact(cols) {
        for (height, &filled) in vertical.iter_mut().zip(row) {
            *height = if filled { *height + 1 } else { 0 };
        }
        distances.extend_from_slice(&vertical);
    }
    vertical.fill(0);
    let mut line = vec![0; cols + 2];
    for row in distances.chunks_exact_mut(cols).rev() {
        for c in 0..cols {
            vertical[c] = row[c].min(vertical[c] + 1);
            // Zero end cells account for empty space to the left and right.
            line[c + 1] = vertical[c] * vertical[c];
        }
        let out = transform_1d(&line);
        row.copy_from_slice(&out[1..=cols]);
    }
    distances
}

/// One-dimensional squared distance transform of sampled function `f`.
fn transform_1d(f: &[i64]) -> Vec<i64> {
    let n = f.len();
    let inf = i64::MAX / 4;
    let mut out = vec![inf; n];
    // Parabola vertices and boundaries, as rationals compared exactly.
    let mut v: Vec<usize> = Vec::with_capacity(n);
    let mut z: Vec<(i128, i128)> = Vec::with_capacity(n + 1);
    let intersect = |q: usize, p: usize| -> (i128, i128) {
        // ((f[q] + q^2) - (f[p] + p^2)) / (2q - 2p)
        let (q, p) = (q as i128, p as i128);
        let num = (i128::from(f[q as usize]) + q * q) - (i128::from(f[p as usize]) + p * p);
        (num, 2 * (q - p))
    };
    let less_eq = |a: (i128, i128), b: (i128, i128)| a.0 * b.1 <= b.0 * a.1; // positive denominators
    for (q, &fq) in f.iter().enumerate() {
        if fq >= inf {
            continue;
        }
        loop {
            match v.last() {
                None => {
                    v.push(q);
                    z.push((-(1i128 << 90), 1)); // left of every intersection
                    break;
                }
                Some(&p) => {
                    let s = intersect(q, p);
                    if less_eq(s, *z.last().unwrap()) {
                        v.pop();
                        z.pop();
                    } else {
                        v.push(q);
                        z.push(s);
                        break;
                    }
                }
            }
        }
    }
    if v.is_empty() {
        return out;
    }
    let mut k = 0;
    for (q, slot) in out.iter_mut().enumerate() {
        let qq = (q as i128, 1);
        while k + 1 < v.len() && less_eq(z[k + 1], qq) {
            k += 1;
        }
        let p = v[k] as i64;
        let dq = q as i64 - p;
        *slot = dq * dq + f[v[k]];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Vec<Point> {
        vec![
            Point::new(x0, y0),
            Point::new(x1, y0),
            Point::new(x1, y1),
            Point::new(x0, y1),
        ]
    }

    #[test]
    fn distance_transform_matches_brute_force() {
        let (cols, rows) = (9, 7);
        let fill: Vec<bool> = (0..cols * rows).map(|i| i % 11 != 3).collect();
        check_distances(&fill, cols, rows);
        check_distances(&[true; 9], 1, 9);
        check_distances(&[true; 9], 9, 1);
        check_distances(&[true; 63], 9, 7);
        for mask in 0..512 {
            let cells: [bool; 9] = std::array::from_fn(|i| mask & (1 << i) != 0);
            check_distances(&cells, 3, 3);
        }
    }

    fn check_distances(fill: &[bool], cols: usize, rows: usize) {
        let d = squared_distance_to_empty(fill, cols, rows);
        for r in 0..rows as i64 {
            for c in 0..cols as i64 {
                let mut best = i64::MAX;
                for rr in -1..=rows as i64 {
                    for cc in -1..=cols as i64 {
                        let inside = rr >= 0 && cc >= 0 && rr < rows as i64 && cc < cols as i64;
                        if !inside || !fill[(rr * cols as i64 + cc) as usize] {
                            best = best.min((rr - r).pow(2) + (cc - c).pow(2));
                        }
                    }
                }
                assert_eq!(
                    d[(r * cols as i64 + c) as usize],
                    best,
                    "({c}, {r}) in {fill:?}"
                );
            }
        }
    }

    #[test]
    fn a_solid_plane_is_one_component() {
        let fill = PlaneFill::compute(
            &rect(0, 0, 10_000_000, 5_000_000),
            &[],
            &PlaneModel::default(),
        );
        assert_eq!(fill.components, 1);
    }

    #[test]
    fn a_row_across_a_notch_has_copper_on_both_sides_only() {
        let outline = [
            (0, 0),
            (4, 0),
            (4, 4),
            (3, 4),
            (3, 1),
            (1, 1),
            (1, 4),
            (0, 4),
        ]
        .map(|(x, y)| Point::new(x * 1_000_000, y * 1_000_000));
        let fill = PlaneFill::compute(&outline, &[], &PlaneModel::default());
        let at = |x| fill.joined_by(&Shape::circle(Point::new(x, 3_000_000), 100_000));
        assert_eq!(at(500_000), [1]);
        assert!(at(2_000_000).is_empty());
        assert_eq!(at(3_500_000), [1]);
    }

    #[test]
    fn a_neck_cut_by_a_foreign_via_splits_the_plane() {
        // Two 5 mm squares joined by a 1.1 mm arm; a foreign 0.4 mm via with
        // 0.1 mm clearance sits in the arm and leaves two 0.25 mm slivers,
        // each narrower than the 0.25 mm minimum width plus grid margin.
        let mut outline = rect(0, 0, 5_000_000, 5_000_000);
        outline = vec![
            outline[0],
            Point::new(5_000_000, 0),
            Point::new(5_000_000, 1_950_000),
            Point::new(8_000_000, 1_950_000),
            Point::new(8_000_000, 0),
            Point::new(13_000_000, 0),
            Point::new(13_000_000, 5_000_000),
            Point::new(8_000_000, 5_000_000),
            Point::new(8_000_000, 3_050_000),
            Point::new(5_000_000, 3_050_000),
            Point::new(5_000_000, 5_000_000),
            Point::new(0, 5_000_000),
        ];
        let model = PlaneModel::default();
        let whole = PlaneFill::compute(&outline, &[], &model);
        assert_eq!(whole.components, 1);
        let via = grown(
            &Shape::circle(Point::new(6_500_000, 2_500_000), 400_000),
            100_000,
        );
        let cut = PlaneFill::compute(&outline, &[via], &model);
        assert_eq!(cut.components, 2);
        let left = cut.joined_by(&Shape::circle(Point::new(2_500_000, 2_500_000), 400_000));
        let right = cut.joined_by(&Shape::circle(Point::new(10_500_000, 2_500_000), 400_000));
        assert_eq!(left.len(), 1);
        assert_eq!(right.len(), 1);
        assert_ne!(left, right);
    }
}
