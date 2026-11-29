//! B185: the line's centre line as a smooth curve.
//!
//! The planner lays a railway on tiles (a 4-connected list of tile centres).
//! The drawn track and the trains' path both follow the **same smooth curve**
//! through that list: the list's centre line sampled every `H` tile and
//! smoothed with a Gaussian of `SIGMA` tiles, the ends continued straight so
//! they stay on the line. A straight run stays exactly on its tile centres
//! (a straight is its own average); a bend of wide radius becomes a clean
//! curve, a tile staircase becomes a diagonal, and an old half-tile bend
//! comes out as the tightest curve the smoothing allows (`tight`).
//!
//! The curve is a pure function of the tile list, so a save holds nothing
//! extra, and the sim (planner, rebuild), the renderer (rails) and the trains
//! (`render::trains::TrackPath`) cannot disagree.

/// Sample spacing along the line, in tiles of sim distance.
pub const H: f32 = 0.125;
/// Gaussian width of the smoothing, in tiles.
pub const SIGMA: f32 = 1.0;
/// A bend whose centre line has a radius under this is "tight": a running
/// line is rebuilt wider (D172).
pub const MIN_RADIUS: f32 = 1.55;

/// The smoothed line: one point per `H` of sim distance from the first tile
/// centre, and the true distance along it.
#[derive(Clone, Debug, Default)]
pub struct Curve {
    pub pts: Vec<(f32, f32)>,
    /// True distance of each point from the first.
    pub cum: Vec<f32>,
}

impl Curve {
    /// Smooth the centre line through `route` (tile coordinates).
    pub fn new(route: &[(i32, i32)]) -> Self {
        let c: Vec<(f32, f32)> = route.iter().map(|&(x, y)| (x as f32 + 0.5, y as f32 + 0.5)).collect();
        if c.len() < 2 {
            let p = c.first().copied().unwrap_or((0.5, 0.5));
            return Self { pts: vec![p], cum: vec![0.0] };
        }
        let half = (3.0 * SIGMA / H).ceil() as usize;
        // Dense centre line, one sample per H of sim distance, with the ends
        // continued straight by `half` samples.
        let mut dense: Vec<(f32, f32)> = Vec::with_capacity(c.len() * 8 + 2 * half + 1);
        let unit = |a: (f32, f32), b: (f32, f32)| {
            let l = (b.0 - a.0).abs() + (b.1 - a.1).abs();
            if l < 1e-6 { (1.0, 0.0) } else { ((b.0 - a.0) / l, (b.1 - a.1) / l) }
        };
        let d0 = unit(c[0], c[1]);
        for k in (1..=half).rev() {
            let s = k as f32 * H;
            dense.push((c[0].0 - d0.0 * s, c[0].1 - d0.1 * s));
        }
        let mut core = 0usize;
        for w in c.windows(2) {
            let l = (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs();
            let n = (l / H).round().max(1.0) as usize;
            for k in 0..n {
                let t = k as f32 / n as f32;
                dense.push((w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
                core += 1;
            }
        }
        dense.push(*c.last().unwrap());
        core += 1;
        let d1 = unit(c[c.len() - 2], c[c.len() - 1]);
        let last = *c.last().unwrap();
        for k in 1..=half {
            let s = k as f32 * H;
            dense.push((last.0 + d1.0 * s, last.1 + d1.1 * s));
        }
        let kernel: Vec<f32> = {
            let mut k: Vec<f32> = (-(half as i32)..=half as i32)
                .map(|i| (-0.5 * (i as f32 * H / SIGMA).powi(2)).exp())
                .collect();
            let s: f32 = k.iter().sum();
            for v in &mut k {
                *v /= s;
            }
            k
        };
        let mut pts = Vec::with_capacity(core);
        for i in 0..core {
            // dense index of this core sample is i + half; the window is
            // [i, i + 2*half].
            let (mut x, mut y) = (0.0f32, 0.0f32);
            for (j, w) in kernel.iter().enumerate() {
                let p = dense[i + j];
                x += p.0 * w;
                y += p.1 * w;
            }
            pts.push((x, y));
        }
        let mut cum = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for i in 0..pts.len() {
            if i > 0 {
                acc += ((pts[i].0 - pts[i - 1].0).powi(2) + (pts[i].1 - pts[i - 1].1).powi(2)).sqrt();
            }
            cum.push(acc);
        }
        Self { pts, cum }
    }

    /// Total true length.
    pub fn len(&self) -> f32 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    pub fn is_empty(&self) -> bool {
        self.pts.len() < 2
    }

    /// Radius of the centre line at sample `i`, over a chord of `span`
    /// samples either side (a large number for a straight).
    pub fn radius_at(&self, i: usize, span: usize) -> f32 {
        if i < span || i + span >= self.pts.len() {
            return 1e6;
        }
        let (a, b, c) = (self.pts[i - span], self.pts[i], self.pts[i + span]);
        let ab = (b.0 - a.0, b.1 - a.1);
        let bc = (c.0 - b.0, c.1 - b.1);
        let ca = (a.0 - c.0, a.1 - c.1);
        let cross = (ab.0 * bc.1 - ab.1 * bc.0).abs();
        if cross < 1e-7 {
            return 1e6;
        }
        let l = (ab.0.hypot(ab.1)) * (bc.0.hypot(bc.1)) * (ca.0.hypot(ca.1));
        l / (2.0 * cross)
    }

    /// The tightest radius on the line, and the sim distance it is at. Over
    /// the whole line, or a range of sim distance.
    pub fn tightest(&self, from_m: f32, to_m: f32) -> (f32, f32) {
        let span = 4usize;
        let lo = ((from_m / H).floor().max(0.0) as usize).max(span);
        let hi = ((to_m / H).ceil() as usize).min(self.pts.len().saturating_sub(span + 1));
        let mut best = (1e6f32, 0.0f32);
        for i in lo..=hi.max(lo) {
            if i + span >= self.pts.len() {
                break;
            }
            let r = self.radius_at(i, span);
            if r < best.0 {
                best = (r, i as f32 * H);
            }
        }
        best
    }
}

/// The tiles of `route` whose centre line is tighter than `MIN_RADIUS`, as
/// index ranges (inclusive) into `route`.
pub fn tight_spans(route: &[(i32, i32)]) -> Vec<(usize, usize)> {
    let curve = Curve::new(route);
    let span = 4usize;
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut i = span;
    let mut open: Option<usize> = None;
    let n = curve.pts.len();
    while i + span < n {
        let r = curve.radius_at(i, span);
        let tile = ((i as f32 * H) + 0.5).floor() as usize;
        if r < MIN_RADIUS {
            if open.is_none() {
                open = Some(tile.min(route.len() - 1));
            }
        } else if let Some(s) = open.take() {
            out.push((s, tile.min(route.len() - 1)));
        }
        i += 1;
    }
    if let Some(s) = open {
        out.push((s, route.len() - 1));
    }
    // Merge neighbours.
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in out {
        if let Some(l) = merged.last_mut() {
            if a <= l.1 + 1 {
                l.1 = l.1.max(b);
                continue;
            }
        }
        merged.push((a, b));
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arc_route(r: i32) -> Vec<(i32, i32)> {
        // Along +x on y = 0, a quarter circle of radius r (tile centres), then
        // down +y.
        let mut t: Vec<(i32, i32)> = (-12..-r).map(|x| (x, 0)).collect();
        let (cx, cy) = (-r as f32, r as f32);
        let mut last = *t.last().unwrap_or(&(-13, 0));
        for i in 0..=400 {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_2 * i as f32 / 400.0;
            let p = ((cx + r as f32 * a.cos()).round() as i32, (cy + r as f32 * a.sin()).round() as i32);
            if p != last {
                if (p.0 - last.0).abs() + (p.1 - last.1).abs() == 2 {
                    t.push((p.0, last.1));
                }
                t.push(p);
                last = p;
            }
        }
        t.extend((r + 1..14).map(|y| (0, y)));
        t
    }

    #[test]
    fn a_straight_stays_on_its_tile_centres() {
        let route: Vec<(i32, i32)> = (0..20).map(|x| (x, 3)).collect();
        let c = Curve::new(&route);
        for (i, p) in c.pts.iter().enumerate() {
            assert!((p.1 - 3.5).abs() < 1e-4, "{i}: {p:?}");
            assert!((p.0 - (0.5 + i as f32 * H)).abs() < 1e-3, "{i}: {p:?}");
        }
        assert!((c.len() - 19.0).abs() < 1e-2);
    }

    #[test]
    fn radii_of_corners_and_arcs() {
        let mut one: Vec<(i32, i32)> = (0..12).map(|x| (x, 0)).collect();
        one.extend((1..12).map(|y| (11, y)));
        let c = Curve::new(&one);
        let (r1, _) = c.tightest(0.0, 100.0);
        let mut line = String::new();
        for rr in [2, 3] {
            let t = arc_route(rr);
            let c = Curve::new(&t);
            let (r, _) = c.tightest(0.0, 100.0);
            line.push_str(&format!(" R{rr}->{r:.2}"));
            assert!(r >= MIN_RADIUS, "an R{rr} bend smooths to {r}");
        }
        println!("tight corner {r1:.2}; {line}");
        assert!(r1 < MIN_RADIUS, "a one-tile bend smooths to {r1}");
    }

    #[test]
    fn two_45_degree_steps_are_wide() {
        for m in [3i32, 4] {
            let mut t: Vec<(i32, i32)> = (-10..=0).map(|x| (x, 0)).collect();
            let (mut x, mut y) = (0, 0);
            for _ in 0..m {
                y += 1;
                t.push((x, y));
                x += 1;
                t.push((x, y));
            }
            t.extend((y + 1..y + 12).map(|yy| (x, yy)));
            let c = Curve::new(&t);
            let (r, _) = c.tightest(0.0, 100.0);
            assert!(r >= MIN_RADIUS, "45-deg step m={m} smooths to {r}");
            assert!(tight_spans(&t).is_empty(), "m={m} still tight: {:?}", tight_spans(&t));
        }
    }
}
