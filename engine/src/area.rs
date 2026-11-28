//! An area to search: a polygon on the map, the grid of points to ask about, and how many that will be.
//!
//! No network here. The grid is laid in metres and turned into degrees at the area's own latitude (a degree of
//! longitude is shorter away from the equator), and its points are ordered coarse to fine: an interrupted search has
//! looked at the whole area thinly rather than at one corner thoroughly.

use serde::{Deserialize, Serialize};

const METRES_PER_DEGREE: f64 = 111_320.0;
/// The smallest and the largest area a search accepts, in square metres.
pub const MIN_AREA_M2: f64 = 50.0;
pub const MAX_AREA_M2: f64 = 1.0e13;
/// More points than this is refused: it would not finish in a lifetime.
pub const MAX_POINTS: usize = 5_000;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Point {
    pub lat: f64,
    pub lng: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AreaError {
    /// Fewer than three corners.
    TooFewCorners,
    /// A path of fewer than two points.
    TooFewPoints,
    /// A latitude outside ±90 or a longitude outside ±180 (or not a number).
    BadCoordinate,
    TooSmall,
    TooLarge,
    /// The distance between two points is not a positive number.
    BadStep,
    /// More points than `MAX_POINTS`.
    TooManyPoints,
}

/// How thick the net is. The step between two points follows from the area.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Low,
    Medium,
    High,
}

impl Density {
    /// About how many points the whole area should get.
    pub fn wanted_points(self) -> f64 {
        match self {
            Density::Low => 16.0,
            Density::Medium => 64.0,
            Density::High => 256.0,
        }
    }
}

/// An area drawn as a closed ring of corners (the first corner is not repeated at the end), or a path with a width.
#[derive(Clone, PartialEq, Debug)]
pub struct Area {
    corners: Vec<Point>,
    /// `Some(width in metres)` makes the area a PATH: `corners` is an open line and the area is the strip of that width around it.
    width: Option<f64>,
}

impl Area {
    pub fn new(corners: Vec<Point>) -> Result<Self, AreaError> {
        let mut corners = corners;
        if corners.len() > 1 && corners.first() == corners.last() {
            corners.pop();
        }
        if corners.len() < 3 {
            return Err(AreaError::TooFewCorners);
        }
        if corners.iter().any(|p| !(p.lat.is_finite() && p.lng.is_finite()) || p.lat.abs() > 90.0 || p.lng.abs() > 180.0) {
            return Err(AreaError::BadCoordinate);
        }
        let area = Self { corners, width: None };
        let m2 = area.area_m2();
        if m2 < MIN_AREA_M2 {
            return Err(AreaError::TooSmall);
        }
        if m2 > MAX_AREA_M2 {
            return Err(AreaError::TooLarge);
        }
        Ok(area)
    }

    /// A path: an open line of two or more points and the width in metres of the strip searched around it.
    pub fn path(points: Vec<Point>, width_m: f64) -> Result<Self, AreaError> {
        if points.len() < 2 {
            return Err(AreaError::TooFewPoints);
        }
        if points.iter().any(|p| !(p.lat.is_finite() && p.lng.is_finite()) || p.lat.abs() > 90.0 || p.lng.abs() > 180.0) {
            return Err(AreaError::BadCoordinate);
        }
        if !(width_m.is_finite() && width_m >= 1.0) {
            return Err(AreaError::TooSmall);
        }
        let area = Self { corners: points, width: Some(width_m) };
        let m2 = area.area_m2();
        if m2 < MIN_AREA_M2 {
            return Err(AreaError::TooSmall);
        }
        if m2 > MAX_AREA_M2 {
            return Err(AreaError::TooLarge);
        }
        Ok(area)
    }

    pub fn is_path(&self) -> bool {
        self.width.is_some()
    }

    pub fn corners(&self) -> &[Point] {
        &self.corners
    }

    /// The points in metres (x east, y north), laid flat at the area's own latitude.
    fn flat(&self) -> Vec<(f64, f64)> {
        let kx = self.metres_per_lng_degree();
        self.corners.iter().map(|p| (p.lng * kx, p.lat * METRES_PER_DEGREE)).collect()
    }

    fn path_length(&self) -> f64 {
        self.flat().windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum()
    }

    /// Distance in metres from a point to the path.
    fn distance_to_path(&self, p: Point) -> f64 {
        let kx = self.metres_per_lng_degree();
        let (px, py) = (p.lng * kx, p.lat * METRES_PER_DEGREE);
        self.flat()
            .windows(2)
            .map(|w| {
                let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 { (((px - w[0].0) * dx + (py - w[0].1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                ((px - (w[0].0 + t * dx)).powi(2) + (py - (w[0].1 + t * dy)).powi(2)).sqrt()
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// How many points a path of `step_m` gives: stations along it, times the lanes across it.
    fn path_counts(&self, step_m: f64) -> (usize, usize) {
        let half = self.width.unwrap_or(0.0) / 2.0;
        (((self.path_length() / step_m).floor() as usize) + 1, 2 * ((half / step_m).floor() as usize) + 1)
    }

    /// South-west and north-east corners of the smallest box around the area.
    pub fn bounds(&self) -> (Point, Point) {
        let mut sw = self.corners[0];
        let mut ne = self.corners[0];
        for p in &self.corners {
            sw.lat = sw.lat.min(p.lat);
            sw.lng = sw.lng.min(p.lng);
            ne.lat = ne.lat.max(p.lat);
            ne.lng = ne.lng.max(p.lng);
        }
        if let Some(w) = self.width {
            let (dlat, dlng) = (w / 2.0 / METRES_PER_DEGREE, w / 2.0 / self.metres_per_lng_degree());
            sw = Point { lat: sw.lat - dlat, lng: sw.lng - dlng };
            ne = Point { lat: ne.lat + dlat, lng: ne.lng + dlng };
        }
        (sw, ne)
    }

    /// Metres per degree of longitude at the area's middle latitude.
    fn metres_per_lng_degree(&self) -> f64 {
        let lats = self.corners.iter().map(|p| p.lat);
        let mid = (lats.clone().fold(f64::INFINITY, f64::min) + lats.fold(f64::NEG_INFINITY, f64::max)) / 2.0;
        METRES_PER_DEGREE * mid.to_radians().cos().max(0.01)
    }

    /// The area in square metres: the polygon laid flat at its own latitude (exact enough for a search; never used for a map).
    pub fn area_m2(&self) -> f64 {
        if let Some(w) = self.width {
            return self.path_length() * w + std::f64::consts::PI * (w / 2.0).powi(2);
        }
        let kx = self.metres_per_lng_degree();
        let mut sum = 0.0;
        for (i, a) in self.corners.iter().enumerate() {
            let b = self.corners[(i + 1) % self.corners.len()];
            sum += (a.lng * kx) * (b.lat * METRES_PER_DEGREE) - (b.lng * kx) * (a.lat * METRES_PER_DEGREE);
        }
        (sum / 2.0).abs()
    }

    /// Whether a point is inside (a point on the edge may go either way).
    pub fn contains(&self, p: Point) -> bool {
        if let Some(w) = self.width {
            return self.distance_to_path(p) <= w / 2.0;
        }
        let mut inside = false;
        let n = self.corners.len();
        let mut j = n - 1;
        for i in 0..n {
            let (a, b) = (self.corners[i], self.corners[j]);
            if (a.lat > p.lat) != (b.lat > p.lat) && p.lng < (b.lng - a.lng) * (p.lat - a.lat) / (b.lat - a.lat) + a.lng {
                inside = !inside;
            }
            j = i;
        }
        inside
    }

    /// The distance in metres between two points for a density: the area's side over the number of gaps that fit.
    /// Rounded down, so the grid never has fewer points than the density promises.
    pub fn step_for(&self, density: Density) -> f64 {
        if let Some(w) = self.width {
            // The step whose grid (along the path times across it) comes to about the wanted points: found by halving.
            let (len, wanted) = (self.path_length(), density.wanted_points());
            let (mut lo, mut hi) = (1.0_f64, (len + w).max(2.0));
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                let (a, c) = self.path_counts(mid);
                if (a * c) as f64 > wanted {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return hi.floor().max(1.0);
        }
        let side = self.area_m2().sqrt();
        (side / (density.wanted_points().sqrt() - 1.0)).floor().max(1.0)
    }

    /// How many points a step gives: the grid's cells over the box, a close estimate used only to warn before a search.
    pub fn estimated_points(&self, step_m: f64) -> usize {
        if !(step_m > 0.0) {
            return 0;
        }
        if self.width.is_some() {
            let (a, c) = self.path_counts(step_m);
            return a * c;
        }
        let (sw, ne) = self.bounds();
        let w = (ne.lng - sw.lng) * self.metres_per_lng_degree();
        let h = (ne.lat - sw.lat) * METRES_PER_DEGREE;
        let box_cells = ((w / step_m).floor() + 1.0) * ((h / step_m).floor() + 1.0);
        let share = (self.area_m2() / (w * h).max(1.0)).min(1.0);
        ((box_cells * share).round() as usize).max(1)
    }

    /// Every grid point inside the area, coarse to fine. `step_m` is the distance between neighbours.
    pub fn grid(&self, step_m: f64) -> Result<Vec<Point>, AreaError> {
        if !(step_m.is_finite() && step_m > 0.0) {
            return Err(AreaError::BadStep);
        }
        if self.estimated_points(step_m) > MAX_POINTS * 2 {
            return Err(AreaError::TooManyPoints);
        }
        if let Some(w) = self.width {
            return self.path_grid(step_m, w / 2.0);
        }
        let (sw, ne) = self.bounds();
        let dlat = step_m / METRES_PER_DEGREE;
        let dlng = step_m / self.metres_per_lng_degree();
        let rows = ((ne.lat - sw.lat) / dlat).floor() as i64;
        let cols = ((ne.lng - sw.lng) / dlng).floor() as i64;
        // The finest grid is indexed (row, col). A coarser level keeps the indices divisible by 2^k and skips what a
        // coarser one already took, so every point appears once and the first ones are spread over the whole box.
        let top = (rows.max(cols).max(1) as f64).log2().ceil() as u32;
        let mut out = Vec::new();
        for k in (0..=top).rev() {
            let stride = 1i64 << k;
            let coarser = stride * 2;
            let mut r = 0;
            while r <= rows {
                let mut c = 0;
                while c <= cols {
                    let seen_before = k < top && r % coarser == 0 && c % coarser == 0;
                    if !seen_before {
                        let p = Point { lat: sw.lat + r as f64 * dlat, lng: sw.lng + c as f64 * dlng };
                        if self.contains(p) {
                            out.push(p);
                        }
                    }
                    c += stride;
                }
                r += stride;
            }
        }
        if out.len() > MAX_POINTS {
            return Err(AreaError::TooManyPoints);
        }
        Ok(out)
    }

    /// The points of a path: every `step_m` along it, and the lanes across it that fit in half the width on each side.
    /// Ordered coarse to fine along the path, like the polygon's grid.
    fn path_grid(&self, step_m: f64, half: f64) -> Result<Vec<Point>, AreaError> {
        let (along, lanes) = self.path_counts(step_m);
        let m = (lanes / 2) as i64;
        let kx = self.metres_per_lng_degree();
        let flat = self.flat();
        // The distance along the path where each leg starts.
        let mut starts = vec![0.0];
        for w in flat.windows(2) {
            starts.push(starts.last().unwrap() + ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt());
        }
        let last = along as i64 - 1;
        let top = (last.max(1) as f64).log2().ceil() as u32;
        let mut out = Vec::new();
        let mut taken = std::collections::HashSet::new();
        for k in (0..=top).rev() {
            let stride = 1i64 << k;
            let mut i = 0;
            while i <= last {
                if taken.insert(i) {
                    let d = i as f64 * step_m;
                    let leg = (0..flat.len() - 1).rev().find(|&l| starts[l] <= d).unwrap_or(0);
                    let (a, b) = (flat[leg], flat[leg + 1]);
                    let len = (starts[leg + 1] - starts[leg]).max(1e-9);
                    let t = ((d - starts[leg]) / len).clamp(0.0, 1.0);
                    let (x, y) = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                    let (nx, ny) = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
                    for j in -m..=m {
                        let off = (j as f64 * step_m).clamp(-half, half);
                        out.push(Point { lat: (y + ny * off) / METRES_PER_DEGREE, lng: (x + nx * off) / kx });
                    }
                }
                i += stride;
            }
        }
        if out.len() > MAX_POINTS {
            return Err(AreaError::TooManyPoints);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(lat: f64, lng: f64, side_m: f64) -> Area {
        let dlat = side_m / METRES_PER_DEGREE;
        let dlng = side_m / (METRES_PER_DEGREE * lat.to_radians().cos());
        Area::new(vec![
            Point { lat, lng },
            Point { lat, lng: lng + dlng },
            Point { lat: lat + dlat, lng: lng + dlng },
            Point { lat: lat + dlat, lng },
        ])
        .unwrap()
    }

    #[test]
    fn a_path_is_a_strip_around_a_line() {
        let p = |lat, lng| Point { lat, lng };
        assert_eq!(Area::path(vec![p(48.0, 2.0)], 40.0), Err(AreaError::TooFewPoints));
        // About 1.1 km due north, 60 m wide.
        let a = Area::path(vec![p(48.0, 2.0), p(48.01, 2.0)], 60.0).unwrap();
        assert!(a.is_path());
        assert!((a.area_m2() - (1113.2 * 60.0 + 2827.0)).abs() < 50.0, "{}", a.area_m2());
        assert!(a.contains(p(48.005, 2.0)) && !a.contains(p(48.005, 2.001)));
        let grid = a.grid(30.0).unwrap();
        assert_eq!(grid.len(), a.estimated_points(30.0));
        // Three lanes (-30, 0, +30 m) every 30 m along 1113 m: 38 stations.
        assert_eq!(grid.len(), 38 * 3);
        // Coarse to fine: the far part is reached among the first stations.
        assert!(grid.iter().take(6).any(|g| g.lat > 48.008));
        let step = a.step_for(Density::Medium);
        assert!(a.grid(step).unwrap().len() >= 64);
    }

    #[test]
    fn a_square_of_a_kilometre_is_a_square_kilometre_at_any_latitude() {
        for lat in [0.0, 48.0, 65.0] {
            let m2 = square(lat, 2.0, 1000.0).area_m2();
            assert!((m2 - 1.0e6).abs() < 1.0e4, "lat {lat}: {m2}");
        }
    }

    #[test]
    fn what_is_not_an_area_is_refused() {
        let p = |lat, lng| Point { lat, lng };
        assert_eq!(Area::new(vec![p(0.0, 0.0), p(1.0, 1.0)]), Err(AreaError::TooFewCorners));
        assert_eq!(Area::new(vec![p(0.0, 0.0), p(95.0, 1.0), p(1.0, 0.0)]), Err(AreaError::BadCoordinate));
        assert_eq!(Area::new(vec![p(0.0, 0.0), p(f64::NAN, 1.0), p(1.0, 0.0)]), Err(AreaError::BadCoordinate));
        assert_eq!(Area::new(vec![p(0.0, 0.0), p(0.00001, 0.00001), p(0.0, 0.00001)]), Err(AreaError::TooSmall));
        assert_eq!(Area::new(vec![p(-80.0, -170.0), p(80.0, -170.0), p(80.0, 170.0), p(-80.0, 170.0)]), Err(AreaError::TooLarge));
    }

    #[test]
    fn a_ring_closed_by_repeating_its_first_corner_is_the_same_area() {
        let a = square(48.0, 2.0, 500.0);
        let mut ring = a.corners().to_vec();
        ring.push(ring[0]);
        assert_eq!(Area::new(ring).unwrap(), a);
    }

    #[test]
    fn contains_tells_inside_from_outside_in_a_concave_area() {
        let p = |lat, lng| Point { lat, lng };
        // An L shape.
        let l = Area::new(vec![p(0.0, 0.0), p(0.0, 0.002), p(0.001, 0.002), p(0.001, 0.001), p(0.002, 0.001), p(0.002, 0.0)]).unwrap();
        assert!(l.contains(p(0.0005, 0.0015)));
        assert!(l.contains(p(0.0015, 0.0005)));
        assert!(!l.contains(p(0.0015, 0.0015)));
        assert!(!l.contains(p(0.003, 0.0005)));
    }

    #[test]
    fn the_density_step_gives_about_the_wanted_number_of_points() {
        let a = square(48.0, 2.0, 2000.0);
        for (d, want) in [(Density::Low, 16.0), (Density::Medium, 64.0), (Density::High, 256.0)] {
            let n = a.grid(a.step_for(d)).unwrap().len() as f64;
            assert!(n >= want * 0.8 && n <= want * 1.6, "{d:?}: {n} for {want}");
        }
    }

    #[test]
    fn the_grid_has_no_point_twice_and_stays_inside() {
        let a = square(48.0, 2.0, 1000.0);
        let g = a.grid(50.0).unwrap();
        assert!(g.iter().all(|p| a.contains(*p)));
        let mut keys: Vec<(i64, i64)> = g.iter().map(|p| ((p.lat * 1e9) as i64, (p.lng * 1e9) as i64)).collect();
        let before = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), before);
        // 21 x 21 points on a kilometre at 50 m, give or take the edge.
        assert!((380..=460).contains(&before), "{before}");
    }

    #[test]
    fn the_first_points_are_spread_over_the_whole_area_not_one_corner() {
        let a = square(48.0, 2.0, 1000.0);
        let g = a.grid(20.0).unwrap();
        let (sw, ne) = a.bounds();
        let first: Vec<&Point> = g.iter().take(9).collect();
        let south = first.iter().filter(|p| p.lat < (sw.lat + ne.lat) / 2.0).count();
        let west = first.iter().filter(|p| p.lng < (sw.lng + ne.lng) / 2.0).count();
        assert!(south >= 2 && south <= 7 && west >= 2 && west <= 7, "south {south}, west {west}");
    }

    #[test]
    fn a_step_that_would_never_finish_is_refused() {
        let a = square(48.0, 2.0, 100_000.0);
        assert_eq!(a.grid(10.0), Err(AreaError::TooManyPoints));
        assert_eq!(a.grid(0.0), Err(AreaError::BadStep));
        assert_eq!(a.grid(f64::NAN), Err(AreaError::BadStep));
    }

    #[test]
    fn the_estimate_is_close_to_what_the_grid_gives() {
        let a = square(48.0, 2.0, 1500.0);
        let est = a.estimated_points(75.0) as f64;
        let real = a.grid(75.0).unwrap().len() as f64;
        assert!((est - real).abs() / real < 0.1, "{est} vs {real}");
    }
}
