//! B252 stage B (D209, D205): neighbourhood and central parks at their real
//! size, drawn from the layout the sim shares (`map::parks`): the loop walk
//! and the gates, a railing round the edge, pitches with their chalk and goals,
//! tennis courts with nets and fences, basketball hoops, a playground with
//! swings, a slide and a climbing frame, allotment beds and a shed, a paved
//! square with a statue, the pond, benches and trees.
//!
//! Heights are metres at the person's scale (`worldscale::PX_PER_M`, about
//! 10 px a metre): a goal is 2.44 m, a tennis net 0.91 m, a hoop 3.05 m, a
//! swing frame 2.4 m.
//!
//! Depth: the ground paints with the key of the lot's back tile, so everybody
//! in the park stands on it; every standing thing stamps the key of its own
//! tile and is drawn back to front, so a visitor in front of a tree is drawn
//! over it and one behind it is hidden by it (the `places` rule).

use super::CityObj;
use crate::actors::static_key;
use crate::framebuffer::Framebuffer;
use crate::palette::{self, pal, rgb, Color};
use crate::tex;
use map::parks::{self as mp, Feature, FeatureKind, ParkLayout, Rect};

type Pt = (f32, f32);

const CHALK: Color = rgb(0xec, 0xee, 0xe6);
const IRON: Color = rgb(0x2e, 0x32, 0x36);
const STEEL: Color = rgb(0x8c, 0x94, 0x9a);
const MESH: Color = rgb(0x6c, 0x74, 0x7a);
const TENNIS_IN: Color = rgb(0x3e, 0x6e, 0xa6);
const TENNIS_OUT: Color = rgb(0x4c, 0x86, 0x5c);
const ASPHALT: Color = rgb(0x5c, 0x60, 0x66);
const COURT_PAINT: Color = rgb(0xb4, 0x62, 0x3e);
const SAFETY: Color = rgb(0xb0, 0x5e, 0x4a);
const SAND: Color = rgb(0xd8, 0xc8, 0x94);

/// Metres to pixels, vertically (`worldscale::PX_PER_M`).
fn zm(metres: f32) -> i32 {
    (metres * crate::worldscale::PX_PER_M).round() as i32
}

/// Something that stands, drawn after the ground, back to front.
enum Stand {
    Tree(f32, f32, u8),
    Bench(f32, f32, bool),
    /// A fence run from a to b, `h` metres high; `mesh` for chain-link.
    Fence(Pt, Pt, f32, bool),
    /// A goal on the line at `x`, centred at `y`, mouth `w` m wide, `h` m high,
    /// the net running `dir` (+1 or -1) along x; `along_x` false swaps the axes.
    Goal { at: Pt, w: f32, h: f32, dir: f32, along_x: bool },
    /// A tennis net across a court.
    Net(Pt, Pt),
    /// A basketball hoop at a point, the board facing `dir` along the court's
    /// long axis.
    Hoop { at: Pt, dir: f32, along_x: bool },
    Swings(Pt, bool),
    Slide(Pt, bool),
    Climber(Pt),
    Shed(Pt),
    Statue(Pt),
    Pier(Pt),
}

impl Stand {
    fn depth(&self) -> f32 {
        match *self {
            Stand::Tree(x, y, _) | Stand::Bench(x, y, _) => x + y,
            Stand::Fence(a, b, _, _) | Stand::Net(a, b) => a.0.max(b.0) + a.1.max(b.1),
            Stand::Goal { at, .. } | Stand::Hoop { at, .. } => at.0 + at.1,
            Stand::Swings(p, _) | Stand::Slide(p, _) | Stand::Climber(p) | Stand::Shed(p) | Stand::Statue(p) | Stand::Pier(p) => {
                p.0 + p.1
            }
        }
    }
}

struct Pk<'a, P: Fn(f32, f32, i32) -> Pt> {
    fb: &'a mut Framebuffer,
    p: &'a P,
    ox: f32,
    oy: f32,
    snow: f32,
}

impl<P: Fn(f32, f32, i32) -> Pt> Pk<'_, P> {
    fn pt(&self, x: f32, y: f32, z: i32) -> Pt {
        (self.p)(self.ox + x, self.oy + y, z)
    }
    fn whiten(&self, c: Color, k: f32) -> Color {
        if self.snow > 0.02 {
            palette::mix(c, rgb(0xec, 0xf3, 0xfa), (k * self.snow).clamp(0.0, 0.94))
        } else {
            c
        }
    }
    fn quad(&mut self, r: Rect, c: Color) {
        let pts = [self.pt(r.x0, r.y0, 0), self.pt(r.x1, r.y0, 0), self.pt(r.x1, r.y1, 0), self.pt(r.x0, r.y1, 0)];
        self.fb.fill_poly(&pts, c);
    }
    /// A band of `w` tiles along a segment, on the ground.
    fn band(&mut self, a: Pt, b: Pt, w: f32, c: Color) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (nx, ny) = (-dy / l * w * 0.5, dx / l * w * 0.5);
        // Square ends that overlap the next piece a little, so a loop's corners close.
        let (ex, ey) = (dx / l * w * 0.5, dy / l * w * 0.5);
        let pts = [
            self.pt(a.0 + nx - ex, a.1 + ny - ey, 0),
            self.pt(b.0 + nx + ex, b.1 + ny + ey, 0),
            self.pt(b.0 - nx + ex, b.1 - ny + ey, 0),
            self.pt(a.0 - nx - ex, a.1 - ny - ey, 0),
        ];
        self.fb.fill_poly(&pts, c);
    }
    fn chalk(&mut self, a: Pt, b: Pt) {
        let c = self.whiten(CHALK, 0.2);
        let (pa, pb) = (self.pt(a.0, a.1, 0), self.pt(b.0, b.1, 0));
        self.fb.line(pa, pb, c);
    }
    fn chalk_rect(&mut self, r: Rect) {
        self.chalk((r.x0, r.y0), (r.x1, r.y0));
        self.chalk((r.x1, r.y0), (r.x1, r.y1));
        self.chalk((r.x1, r.y1), (r.x0, r.y1));
        self.chalk((r.x0, r.y1), (r.x0, r.y0));
    }
    fn chalk_ring(&mut self, c: Pt, r: f32, from: f32, to: f32) {
        let n = ((r * 24.0) as i32).clamp(10, 48);
        let mut last = None;
        for k in 0..=n {
            let a = from + (to - from) * k as f32 / n as f32;
            let q = (c.0 + a.cos() * r, c.1 + a.sin() * r);
            if let Some(l) = last {
                self.chalk(l, q);
            }
            last = Some(q);
        }
    }
    /// The painter key of a thing standing on the tile under (x, y), lot-local.
    fn key_at(&mut self, x: f32, y: f32) {
        let d = (self.ox + x - 1e-3).floor() as i32 + (self.oy + y - 1e-3).floor() as i32;
        self.fb.set_depth_key(static_key(d, true));
    }
    fn post(&mut self, x: f32, y: f32, h: f32, c: Color) {
        let a = self.pt(x, y, 0);
        let b = self.pt(x, y, zm(h));
        self.fb.line(a, b, c);
    }
    fn rail(&mut self, a: Pt, b: Pt, h: f32, c: Color) {
        let z = zm(h);
        let (pa, pb) = (self.pt(a.0, a.1, z), self.pt(b.0, b.1, z));
        self.fb.line(pa, pb, c);
    }
}

/// Swap a point's axes when the feature runs along y.
fn ax(along_x: bool, a: f32, b: f32) -> Pt {
    if along_x {
        (a, b)
    } else {
        (b, a)
    }
}

impl CityObj {
    /// Draw a neighbourhood or central park (see the module note).
    pub(super) fn draw_big_park(
        &self,
        fb: &mut Framebuffer,
        p: &impl Fn(f32, f32, i32) -> Pt,
        snow: f32,
        season: &crate::terrain::SeasonLook,
        look: &'static crate::biome::Ground,
    ) {
        let kind = map::ParkKind::of_style(self.style);
        let lay = mp::park_layout(self.w, self.h, kind);
        let mut k = Pk { fb, p, ox: self.x as f32, oy: self.y as f32, snow };
        // ---- the ground: one key for all of it, the lot's back tile.
        k.fb.set_depth_key(static_key(self.x + self.y - 1, true));
        let mut lawn = palette::mix(look.grass[3], look.grass[5], 0.15);
        if season.grass_dry > 0.02 {
            lawn = palette::mix(lawn, rgb(0x9c, 0x8c, 0x58), (0.85 * season.grass_dry).min(0.9));
        }
        let lawn = k.whiten(lawn, 0.90);
        let (w, h) = (lay.w, lay.h);
        let pad = [k.pt(0.0, 0.0, 0), k.pt(w, 0.0, 0), k.pt(w, h, 0), k.pt(0.0, h, 0)];
        tex::fill_poly_px(k.fb, &pad, |px, py, _u, _v| {
            let n = tex::hash2(px / 3, py / 3, 0x6D);
            let m = tex::hash2(px / 17, py / 9, 0x6E);
            let c = if m > 0.7 { palette::shade(lawn, 1.03) } else if m < 0.25 { palette::shade(lawn, 0.97) } else { lawn };
            if n > 0.84 {
                palette::shade(c, 1.05)
            } else if n < 0.14 {
                palette::shade(c, 0.95)
            } else {
                c
            }
        });
        // The paths: a gravel band with a darker edge.
        let path_c = k.whiten(palette::mix(look.wall_stone[1], look.dirt[5], 0.45), 0.6);
        for &(a, b) in &lay.paths {
            k.band(a, b, mp::PATH_W + 0.08, palette::shade(path_c, 0.86));
        }
        for &(a, b) in &lay.paths {
            k.band(a, b, mp::PATH_W - 0.06, path_c);
        }
        // The features' ground.
        for f in &lay.features {
            self.feature_ground(&mut k, f, lawn, look);
        }
        // The pond.
        if let Some((cx, cy, r)) = lay.pond {
            let water = if look.tex == crate::biome::GroundTex::Snow || snow > 0.5 {
                palette::mix(look.sand[4], look.water[1], 0.30)
            } else {
                palette::shade(look.water[1], 0.82)
            };
            let bank = k.whiten(palette::mix(look.wall_stone[1], look.dirt[4], 0.45), 0.5);
            let n = 40;
            let mut bp = Vec::with_capacity(n);
            let mut wp = Vec::with_capacity(n);
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                let wob = 1.0 + (a * 3.0 + self.seed as f32 * 0.01).sin() * 0.08 + (a * 5.0).sin() * 0.05;
                bp.push(k.pt(cx + a.cos() * (r + mp::POND_BANK) * wob, cy + a.sin() * (r + mp::POND_BANK) * wob, 0));
                wp.push(k.pt(cx + a.cos() * r * wob, cy + a.sin() * r * wob, 0));
            }
            k.fb.fill_poly(&bp, bank);
            k.fb.fill_poly(&wp, water);
            // A glint and a few reeds at the back.
            for i in 0..5 {
                let a = std::f32::consts::PI * (1.1 + 0.18 * i as f32);
                let q = k.pt(cx + a.cos() * r * 0.97, cy + a.sin() * r * 0.97, 0);
                k.fb.line((q.0, q.1), (q.0 + (i % 2) as f32, q.1 - 6.0), palette::shade(look.leaf[1], 0.9));
            }
            let g = k.pt(cx - r * 0.3, cy - r * 0.2, 0);
            k.fb.fill_rect(g.0 as i32 - 2, g.1 as i32, 5, 1, palette::shade(look.water[0], 1.25));
        }
        if let Some((cx, cy, r)) = lay.fountain {
            let stone = k.whiten(palette::shade(look.wall_stone[1], 1.05), 0.4);
            let n = 24;
            let rim: Vec<Pt> = (0..n).map(|i| { let a = i as f32 / n as f32 * std::f32::consts::TAU; k.pt(cx + a.cos() * r, cy + a.sin() * r, 0) }).collect();
            let pool: Vec<Pt> = (0..n).map(|i| { let a = i as f32 / n as f32 * std::f32::consts::TAU; k.pt(cx + a.cos() * r * 0.8, cy + a.sin() * r * 0.8, zm(0.4)) }).collect();
            k.fb.fill_poly(&rim, stone);
            k.fb.fill_poly(&pool, look.water[1]);
            let c = k.pt(cx, cy, zm(0.4));
            k.fb.line(c, (c.0, c.1 - zm(1.4) as f32), palette::shade(look.water[0], 1.35));
        }
        // ---- what stands, back to front.
        let mut st: Vec<Stand> = Vec::new();
        // The railing round the edge, with a gap and two piers at each gate.
        let gap = 0.55;
        let e = 0.06;
        let corners = [(e, e), (w - e, e), (w - e, h - e), (e, h - e)];
        for s in 0..4 {
            let (a, b) = (corners[s], corners[(s + 1) % 4]);
            let horiz = (a.1 - b.1).abs() < 1e-3;
            let mut cuts: Vec<f32> = lay
                .gates
                .iter()
                .filter(|g| if horiz { (g.1 - a.1).abs() < 0.2 } else { (g.0 - a.0).abs() < 0.2 })
                .map(|g| if horiz { g.0 } else { g.1 })
                .collect();
            cuts.sort_by(|x, y| x.partial_cmp(y).unwrap());
            let (lo, hi) = if horiz { (a.0.min(b.0), a.0.max(b.0)) } else { (a.1.min(b.1), a.1.max(b.1)) };
            let mut t = lo;
            let mut runs: Vec<(f32, f32)> = Vec::new();
            for c in cuts {
                runs.push((t, c - gap));
                st.push(Stand::Pier(if horiz { (c - gap, a.1) } else { (a.0, c - gap) }));
                st.push(Stand::Pier(if horiz { (c + gap, a.1) } else { (a.0, c + gap) }));
                t = c + gap;
            }
            runs.push((t, hi));
            for (r0, r1) in runs {
                // In pieces of about a tile, each keyed to its own tile.
                let n = ((r1 - r0) / 1.0).ceil().max(1.0) as i32;
                for i in 0..n {
                    let (s0, s1) = (r0 + (r1 - r0) * i as f32 / n as f32, r0 + (r1 - r0) * (i + 1) as f32 / n as f32);
                    let (pa, pb) = if horiz { ((s0, a.1), (s1, a.1)) } else { ((a.0, s0), (a.0, s1)) };
                    st.push(Stand::Fence(pa, pb, 1.0, false));
                }
            }
        }
        for f in &lay.features {
            feature_stands(f, &mut st);
        }
        for &(x, y, v) in &lay.trees {
            st.push(Stand::Tree(x, y, v));
        }
        for &(x, y, along) in &lay.benches {
            st.push(Stand::Bench(x, y, along));
        }
        st.sort_by(|a, b| a.depth().partial_cmp(&b.depth()).unwrap_or(std::cmp::Ordering::Equal));
        let bench_c = palette::shade(look.trunk, 0.85);
        for s in &st {
            match *s {
                Stand::Tree(x, y, v) => {
                    k.key_at(x, y);
                    // A park's trees are full-grown (12-20 m), the land's own
                    // species, as the street and the wood draw them: the
                    // pocket-park sapling was person height at this scale.
                    let q = k.pt(x, y, 0);
                    let species = park_species(look.biome, v);
                    let jit = (v as f32 * 0.37).fract();
                    crate::terrain::draw_tree_sprite_in(k.fb, q.0 as i32, q.1 as i32, species, 1, v, jit, season, look);
                }
                Stand::Bench(x, y, along) => {
                    k.key_at(x, y);
                    let (dx, dy) = if along { (0.26, 0.0) } else { (0.0, 0.26) };
                    let seat = zm(0.45);
                    let (a, b) = (k.pt(x - dx, y - dy, seat), k.pt(x + dx, y + dy, seat));
                    k.fb.line(a, b, bench_c);
                    k.fb.line((a.0, a.1 + 1.0), (b.0, b.1 + 1.0), palette::shade(bench_c, 0.8));
                    let (c, d) = (k.pt(x - dx, y - dy, zm(0.85)), k.pt(x + dx, y + dy, zm(0.85)));
                    k.fb.line(c, d, palette::shade(bench_c, 1.1));
                    k.post(x - dx, y - dy, 0.85, IRON);
                    k.post(x + dx, y + dy, 0.85, IRON);
                }
                Stand::Fence(a, b, hm, mesh) => {
                    k.key_at(a.0.max(b.0), a.1.max(b.1));
                    let c = if mesh { MESH } else { IRON };
                    k.rail(a, b, hm, c);
                    k.rail(a, b, hm * 0.12, c);
                    if mesh {
                        // Chain-link: faint verticals every half metre.
                        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                        let n = (len * mp::TILE_M * 2.0) as i32;
                        for i in 0..=n {
                            let t = i as f32 / n.max(1) as f32;
                            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                            let (q0, q1) = (k.pt(x, y, 0), k.pt(x, y, zm(hm)));
                            if i % 6 == 0 {
                                k.fb.line(q0, q1, STEEL);
                            } else {
                                for yy in (q1.1 as i32)..(q0.1 as i32) {
                                    if (yy + i) % 2 == 0 {
                                        k.fb.put_blended(q0.0 as i32, yy, MESH, 0.35);
                                    }
                                }
                            }
                        }
                    } else {
                        // Railings: an upright every 0.4 m.
                        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                        let n = (len * mp::TILE_M / 0.4) as i32;
                        for i in 0..=n {
                            let t = i as f32 / n.max(1) as f32;
                            k.post(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, hm, c);
                        }
                    }
                }
                Stand::Pier(q) => {
                    k.key_at(q.0, q.1);
                    let stone = k.whiten(palette::shade(look.wall_stone[1], 1.08), 0.3);
                    let b = k.pt(q.0, q.1, 0);
                    let hh = zm(1.5);
                    k.fb.fill_rect(b.0 as i32 - 2, b.1 as i32 - hh, 4, hh, stone);
                    k.fb.fill_rect(b.0 as i32 - 3, b.1 as i32 - hh - 2, 6, 2, palette::shade(stone, 1.1));
                    k.fb.fill_rect(b.0 as i32 + 1, b.1 as i32 - hh, 1, hh, palette::shade(stone, 0.8));
                }
                Stand::Goal { at, w: gw, h: gh, dir, along_x } => {
                    k.key_at(at.0 + 0.3, at.1 + 0.3);
                    let half = mp::m(gw) * 0.5;
                    let depth = mp::m(1.4) * dir;
                    let (a, b) = (ax(along_x, at.0, at.1 - half), ax(along_x, at.0, at.1 + half));
                    let (a, b) = if along_x { (a, b) } else { ((at.0 - half, at.1), (at.0 + half, at.1)) };
                    let back = |q: Pt| if along_x { (q.0 + depth, q.1) } else { (q.0, q.1 + depth) };
                    let white = rgb(0xf4, 0xf4, 0xf0);
                    // The net: back posts, a roof line and a faint mesh.
                    for q in [a, b] {
                        let (g0, g1) = (k.pt(q.0, q.1, zm(gh)), k.pt(back(q).0, back(q).1, 0));
                        k.fb.line(g0, g1, palette::shade(white, 0.75));
                    }
                    let (n0, n1) = (k.pt(back(a).0, back(a).1, 0), k.pt(back(b).0, back(b).1, 0));
                    k.fb.line(n0, n1, palette::shade(white, 0.7));
                    k.post(a.0, a.1, gh, white);
                    k.post(b.0, b.1, gh, white);
                    k.rail(a, b, gh, white);
                }
                Stand::Net(a, b) => {
                    k.key_at(a.0.max(b.0), a.1.max(b.1));
                    k.post(a.0, a.1, 1.07, IRON);
                    k.post(b.0, b.1, 1.07, IRON);
                    k.rail(a, b, 1.0, rgb(0xf0, 0xf0, 0xea));
                    let n = ((((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()) * mp::TILE_M * 3.0) as i32;
                    for i in 0..n {
                        let t = i as f32 / n as f32;
                        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                        let (q0, q1) = (k.pt(x, y, zm(0.1)), k.pt(x, y, zm(0.95)));
                        for yy in (q1.1 as i32)..(q0.1 as i32) {
                            k.fb.put_blended(q0.0 as i32, yy, rgb(0x20, 0x22, 0x24), 0.45);
                        }
                    }
                }
                Stand::Hoop { at, dir, along_x } => {
                    k.key_at(at.0, at.1);
                    k.post(at.0, at.1, 3.6, STEEL);
                    let board = ax(along_x, at.0 + dir * mp::m(1.2), at.1);
                    let board = if along_x { board } else { (at.0, at.1 + dir * mp::m(1.2)) };
                    k.rail(at, board, 3.5, STEEL);
                    let c = k.pt(board.0, board.1, zm(3.05));
                    k.fb.fill_rect(c.0 as i32 - 4, c.1 as i32 - zm(1.05), 9, zm(1.05), rgb(0xf2, 0xf2, 0xee));
                    k.fb.fill_rect(c.0 as i32 - 2, c.1 as i32 - zm(0.6), 5, 1, rgb(0xd0, 0x3a, 0x2a));
                    k.fb.fill_rect(c.0 as i32 - 2, c.1 as i32 + 1, 5, 1, rgb(0xe0, 0x6a, 0x2a));
                }
                Stand::Swings(q, along) => {
                    k.key_at(q.0 + 0.5, q.1 + 0.5);
                    let half = mp::m(1.8);
                    let (a, b) = if along { ((q.0 - half, q.1), (q.0 + half, q.1)) } else { ((q.0, q.1 - half), (q.0, q.1 + half)) };
                    let leg = mp::m(0.8);
                    for e in [a, b] {
                        let (f0, f1) = if along { ((e.0, e.1 - leg), (e.0, e.1 + leg)) } else { ((e.0 - leg, e.1), (e.0 + leg, e.1)) };
                        let top = k.pt(e.0, e.1, zm(2.4));
                        let (g0, g1) = (k.pt(f0.0, f0.1, 0), k.pt(f1.0, f1.1, 0));
                        k.fb.line(g0, top, STEEL);
                        k.fb.line(g1, top, STEEL);
                    }
                    k.rail(a, b, 2.4, palette::shade(STEEL, 0.85));
                    for (t, c) in [(0.3f32, rgb(0xc8, 0x4a, 0x42)), (0.7, rgb(0x3e, 0x6c, 0xc0))] {
                        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                        let (top, seat) = (k.pt(x, y, zm(2.4)), k.pt(x, y, zm(0.45)));
                        k.fb.line(top, seat, palette::shade(STEEL, 0.7));
                        k.fb.fill_rect(seat.0 as i32 - 2, seat.1 as i32, 5, 2, c);
                    }
                }
                Stand::Slide(q, along) => {
                    k.key_at(q.0 + 0.5, q.1 + 0.5);
                    let run = mp::m(3.2);
                    let foot = if along { (q.0 + run, q.1) } else { (q.0, q.1 + run) };
                    let deck = k.pt(q.0, q.1, zm(1.5));
                    let base = k.pt(q.0, q.1, 0);
                    k.fb.line(base, deck, STEEL);
                    k.fb.fill_rect(deck.0 as i32 - 3, deck.1 as i32 - 1, 7, 2, rgb(0xd8, 0xa8, 0x3a));
                    let low = k.pt(foot.0, foot.1, zm(0.3));
                    let yellow = rgb(0xe8, 0xc0, 0x3c);
                    k.fb.line(deck, low, yellow);
                    k.fb.line((deck.0, deck.1 + 1.0), (low.0, low.1 + 1.0), palette::shade(yellow, 0.8));
                    k.fb.line((deck.0, deck.1 + 2.0), (low.0, low.1 + 2.0), palette::shade(yellow, 0.7));
                    // The ladder up the back.
                    let lb = if along { (q.0 - mp::m(1.2), q.1) } else { (q.0, q.1 - mp::m(1.2)) };
                    let lg = k.pt(lb.0, lb.1, 0);
                    k.fb.line(lg, deck, palette::shade(STEEL, 0.8));
                }
                Stand::Climber(q) => {
                    k.key_at(q.0 + 0.4, q.1 + 0.4);
                    let s = mp::m(1.0);
                    let red = rgb(0xc0, 0x46, 0x3a);
                    for (dx, dy) in [(-s, -s), (s, -s), (s, s), (-s, s)] {
                        k.post(q.0 + dx, q.1 + dy, 2.0, red);
                    }
                    for hm in [0.7f32, 1.35, 2.0] {
                        let ring = [(-s, -s), (s, -s), (s, s), (-s, s)];
                        for i in 0..4 {
                            let (a, b) = (ring[i], ring[(i + 1) % 4]);
                            k.rail((q.0 + a.0, q.1 + a.1), (q.0 + b.0, q.1 + b.1), hm, palette::shade(red, 0.9));
                        }
                    }
                }
                Stand::Shed(q) => {
                    k.key_at(q.0 + 0.4, q.1 + 0.4);
                    let b = k.pt(q.0, q.1, 0);
                    let (sx, sy) = (b.0 as i32, b.1 as i32);
                    let hh = zm(2.0);
                    k.fb.fill_rect(sx - 9, sy - hh, 18, hh, palette::shade(pal::TIMBER, 0.92));
                    k.fb.fill_rect(sx + 3, sy - hh, 6, hh, palette::shade(pal::TIMBER, 0.78));
                    let roof = k.whiten(palette::shade(pal::ROOFS[2], 1.05), 0.9);
                    k.fb.fill_poly(&[(sx as f32 - 11.0, (sy - hh) as f32), (sx as f32 + 11.0, (sy - hh) as f32), (sx as f32 + 2.0, (sy - hh - 8) as f32), (sx as f32 - 2.0, (sy - hh - 8) as f32)], roof);
                    k.fb.fill_rect(sx - 3, sy - zm(1.9), 5, zm(1.9), palette::shade(pal::DOOR, 0.85));
                }
                Stand::Statue(q) => {
                    k.key_at(q.0 + 0.3, q.1 + 0.3);
                    let b = k.pt(q.0, q.1, 0);
                    let (sx, sy) = (b.0 as i32, b.1 as i32);
                    let stone = k.whiten(palette::shade(look.wall_stone[1], 1.05), 0.3);
                    k.fb.fill_rect(sx - 5, sy - zm(1.5), 10, zm(1.5), stone);
                    k.fb.fill_rect(sx + 2, sy - zm(1.5), 3, zm(1.5), palette::shade(stone, 0.82));
                    let bronze = rgb(0x5a, 0x6a, 0x5c);
                    k.fb.fill_rect(sx - 2, sy - zm(1.5) - zm(2.2), 4, zm(2.2), bronze);
                    k.fb.fill_rect(sx - 1, sy - zm(1.5) - zm(2.2) - 4, 3, 4, palette::shade(bronze, 1.15));
                }
            }
        }
    }

    /// The flat part of a feature: its surface and its lines.
    fn feature_ground<P: Fn(f32, f32, i32) -> Pt>(&self, k: &mut Pk<'_, P>, f: &Feature, lawn: Color, look: &'static crate::biome::Ground) {
        let r = f.rect;
        let i = f.inner;
        let along_x = i.w() >= i.h();
        match f.kind {
            FeatureKind::Pitch { players } => {
                // Mown stripes across the pitch, then the chalk.
                let n = ((if along_x { r.w() } else { r.h() }) * mp::TILE_M / 5.0).round().max(4.0) as i32;
                for s in 0..n {
                    if s % 2 == 0 {
                        continue;
                    }
                    let (t0, t1) = (s as f32 / n as f32, (s + 1) as f32 / n as f32);
                    let band = if along_x {
                        Rect { x0: r.x0 + r.w() * t0, y0: r.y0, x1: r.x0 + r.w() * t1, y1: r.y1 }
                    } else {
                        Rect { x0: r.x0, y0: r.y0 + r.h() * t0, x1: r.x1, y1: r.y0 + r.h() * t1 }
                    };
                    k.quad(band, palette::shade(lawn, 1.06));
                }
                k.chalk_rect(i);
                let c = i.centre();
                let (l0, l1) = if along_x { ((c.0, i.y0), (c.0, i.y1)) } else { ((i.x0, c.1), (i.x1, c.1)) };
                k.chalk(l0, l1);
                // Centre circle and the boxes, at the side's real sizes.
                let (circle, box_d, box_w) = match players {
                    11 => (9.15, 16.5, 40.3),
                    9 => (7.0, 13.0, 32.0),
                    7 => (6.0, 10.0, 18.0),
                    _ => (3.0, 6.0, 10.0),
                };
                k.chalk_ring(c, mp::m(circle), 0.0, std::f32::consts::TAU);
                let (bd, bw) = (mp::m(box_d), mp::m(box_w) * 0.5);
                for end in [0, 1] {
                    let b = if along_x {
                        let x = if end == 0 { i.x0 } else { i.x1 - bd };
                        Rect { x0: x, y0: c.1 - bw, x1: x + bd, y1: c.1 + bw }
                    } else {
                        let y = if end == 0 { i.y0 } else { i.y1 - bd };
                        Rect { x0: c.0 - bw, y0: y, x1: c.0 + bw, y1: y + bd }
                    };
                    k.chalk_rect(b);
                }
                if players == 5 {
                    // A cage: an artificial pitch, darker and even.
                    let _ = look;
                }
            }
            FeatureKind::Tennis => {
                k.quad(r, k.whiten(TENNIS_OUT, 0.9));
                k.quad(i, k.whiten(TENNIS_IN, 0.9));
                k.chalk_rect(i);
                // Singles lines, the service boxes.
                let c = i.centre();
                let sw = mp::m(8.23) * 0.5;
                let sv = mp::m(6.40);
                if along_x {
                    k.chalk((i.x0, c.1 - sw), (i.x1, c.1 - sw));
                    k.chalk((i.x0, c.1 + sw), (i.x1, c.1 + sw));
                    k.chalk((c.0 - sv, c.1 - sw), (c.0 - sv, c.1 + sw));
                    k.chalk((c.0 + sv, c.1 - sw), (c.0 + sv, c.1 + sw));
                    k.chalk((c.0 - sv, c.1), (c.0 + sv, c.1));
                } else {
                    k.chalk((c.0 - sw, i.y0), (c.0 - sw, i.y1));
                    k.chalk((c.0 + sw, i.y0), (c.0 + sw, i.y1));
                    k.chalk((c.0 - sw, c.1 - sv), (c.0 + sw, c.1 - sv));
                    k.chalk((c.0 - sw, c.1 + sv), (c.0 + sw, c.1 + sv));
                    k.chalk((c.0, c.1 - sv), (c.0, c.1 + sv));
                }
            }
            FeatureKind::Basketball | FeatureKind::HalfCourt => {
                k.quad(r, k.whiten(ASPHALT, 0.9));
                k.quad(i, k.whiten(COURT_PAINT, 0.9));
                k.chalk_rect(i);
                let c = i.centre();
                let full = f.kind == FeatureKind::Basketball;
                // The keys and the three-point arcs at each basket end.
                let ends: Vec<f32> = if full { vec![-1.0, 1.0] } else { vec![-1.0] };
                let (lk, wk) = (mp::m(5.8), mp::m(4.9) * 0.5);
                for e in ends {
                    if along_x {
                        let x = if e < 0.0 { i.x0 } else { i.x1 };
                        let kx = x - e * lk;
                        k.chalk_rect(Rect { x0: x.min(kx), y0: c.1 - wk, x1: x.max(kx), y1: c.1 + wk });
                        let (a0, a1) = if e < 0.0 { (-1.35f32, 1.35f32) } else { (std::f32::consts::PI - 1.35, std::f32::consts::PI + 1.35) };
                        k.chalk_ring((x - e * mp::m(1.6), c.1), mp::m(6.75), a0, a1);
                    } else {
                        let y = if e < 0.0 { i.y0 } else { i.y1 };
                        let ky = y - e * lk;
                        k.chalk_rect(Rect { x0: c.0 - wk, y0: y.min(ky), x1: c.0 + wk, y1: y.max(ky) });
                        let base = std::f32::consts::FRAC_PI_2;
                        let (a0, a1) = if e < 0.0 { (base - 1.35, base + 1.35) } else { (-base - 1.35, -base + 1.35) };
                        k.chalk_ring((c.0, y - e * mp::m(1.6)), mp::m(6.75), a0, a1);
                    }
                }
                if full {
                    let (l0, l1) = if along_x { ((c.0, i.y0), (c.0, i.y1)) } else { ((i.x0, c.1), (i.x1, c.1)) };
                    k.chalk(l0, l1);
                    k.chalk_ring(c, mp::m(1.8), 0.0, std::f32::consts::TAU);
                }
            }
            FeatureKind::Playground => {
                k.quad(r, k.whiten(SAFETY, 0.85));
                // A sand pit in one corner.
                let sp = Rect::new(r.x1 - r.w() * 0.32, r.y1 - r.h() * 0.38, r.w() * 0.26, r.h() * 0.30);
                k.quad(sp, k.whiten(SAND, 0.8));
            }
            FeatureKind::Allotments => {
                let soil = k.whiten(palette::shade(look.dirt[4], 0.96), 0.9);
                let crop = look.leaf[1];
                let rows = ((r.h() * mp::TILE_M) / 3.0).floor().max(2.0) as i32;
                for j in 0..rows {
                    let y0 = r.y0 + r.h() * j as f32 / rows as f32 + 0.05;
                    let y1 = r.y0 + r.h() * (j + 1) as f32 / rows as f32 - 0.08;
                    for half in [0.0f32, 0.5] {
                        let bed = Rect { x0: r.x0 + r.w() * half + 0.05, y0, x1: r.x0 + r.w() * (half + 0.5) - 0.12, y1 };
                        k.quad(bed, soil);
                        for q in 0..3 {
                            let yy = bed.y0 + bed.h() * (q as f32 + 0.5) / 3.0;
                            let (a, b) = (k.pt(bed.x0 + 0.05, yy, 0), k.pt(bed.x1 - 0.05, yy, 0));
                            k.fb.line(a, b, palette::mix(soil, crop, 0.6));
                        }
                    }
                }
            }
            FeatureKind::Square => {
                let paving = k.whiten(palette::mix(pal::SIDEWALK[0], look.wall_stone[1], 0.25), 0.9);
                k.quad(r, paving);
                // Slab joints every 1.75 m.
                let n = (r.w() * 2.0) as i32;
                for s in 1..n {
                    let x = r.x0 + r.w() * s as f32 / n as f32;
                    let (a, b) = (k.pt(x, r.y0, 0), k.pt(x, r.y1, 0));
                    k.fb.line(a, b, palette::shade(paving, 0.9));
                    let y = r.y0 + r.h() * s as f32 / n as f32;
                    let (a, b) = (k.pt(r.x0, y, 0), k.pt(r.x1, y, 0));
                    k.fb.line(a, b, palette::shade(paving, 0.9));
                }
            }
        }
    }
}

/// The standing parts of a feature.
fn feature_stands(f: &Feature, st: &mut Vec<Stand>) {
    let r = f.rect;
    let i = f.inner;
    let along_x = i.w() >= i.h();
    let c = i.centre();
    let fence = |st: &mut Vec<Stand>, rr: Rect, hm: f32| {
        let pts = [(rr.x0, rr.y0), (rr.x1, rr.y0), (rr.x1, rr.y1), (rr.x0, rr.y1)];
        for s in 0..4 {
            let (a, b) = (pts[s], pts[(s + 1) % 4]);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            let n = len.ceil().max(1.0) as i32;
            for k in 0..n {
                let (t0, t1) = (k as f32 / n as f32, (k + 1) as f32 / n as f32);
                st.push(Stand::Fence(
                    (a.0 + (b.0 - a.0) * t0, a.1 + (b.1 - a.1) * t0),
                    (a.0 + (b.0 - a.0) * t1, a.1 + (b.1 - a.1) * t1),
                    hm,
                    true,
                ));
            }
        }
    };
    match f.kind {
        FeatureKind::Pitch { players } => {
            let (gw, gh) = match players {
                11 => (7.32, 2.44),
                9 => (6.4, 2.13),
                7 => (4.88, 1.83),
                _ => (3.0, 1.2),
            };
            if along_x {
                st.push(Stand::Goal { at: (i.x0, c.1), w: gw, h: gh, dir: -1.0, along_x: true });
                st.push(Stand::Goal { at: (i.x1, c.1), w: gw, h: gh, dir: 1.0, along_x: true });
            } else {
                st.push(Stand::Goal { at: (c.0, i.y0), w: gw, h: gh, dir: -1.0, along_x: false });
                st.push(Stand::Goal { at: (c.0, i.y1), w: gw, h: gh, dir: 1.0, along_x: false });
            }
            if players == 5 {
                fence(st, r, 3.0);
            }
        }
        FeatureKind::Tennis => {
            fence(st, r, 3.0);
            let half = mp::m(12.8) * 0.5;
            if along_x {
                st.push(Stand::Net((c.0, c.1 - half), (c.0, c.1 + half)));
            } else {
                st.push(Stand::Net((c.0 - half, c.1), (c.0 + half, c.1)));
            }
        }
        FeatureKind::Basketball | FeatureKind::HalfCourt => {
            let ends: Vec<f32> = if f.kind == FeatureKind::Basketball { vec![-1.0, 1.0] } else { vec![-1.0] };
            for e in ends {
                let at = if along_x {
                    (if e < 0.0 { i.x0 - mp::m(0.6) } else { i.x1 + mp::m(0.6) }, c.1)
                } else {
                    (c.0, if e < 0.0 { i.y0 - mp::m(0.6) } else { i.y1 + mp::m(0.6) })
                };
                st.push(Stand::Hoop { at, dir: -e, along_x });
            }
        }
        FeatureKind::Playground => {
            fence(st, r, 1.0);
            // B252 stage C: the same places the sim puts the children.
            let kit = mp::play_kit(&r);
            st.push(Stand::Swings(kit.swing_frame, kit.swing_along_x));
            st.push(Stand::Slide(kit.slide_deck, kit.slide_along_x));
            st.push(Stand::Climber(kit.climber));
        }
        FeatureKind::Allotments => {
            st.push(Stand::Shed((r.x1 - 0.5, r.y0 + 0.5)));
        }
        FeatureKind::Square => {
            st.push(Stand::Statue(c));
        }
    }
}

/// B252 stage B: what a big park is planted with (D66: the land's own trees;
/// D64: a few park accents among the broadleaves).
fn park_species(biome: map::Biome, v: u8) -> map::TreeSpecies {
    use map::TreeSpecies as T;
    let pick = |list: &[T]| list[v as usize % list.len()];
    match biome {
        map::Biome::Desert => pick(&[T::FanPalm, T::Palm, T::Olive]),
        map::Biome::Tundra | map::Biome::Alpine => pick(&[T::Spruce, T::Fir, T::Birch]),
        map::Biome::Tropical => pick(&[T::Palm, T::FanPalm, T::Flamboyant]),
        _ => pick(&[T::Oak, T::Beech, T::Maple, T::Elm, T::Oak, T::Beech, T::Cherry, T::Willow, T::Cedar]),
    }
}
