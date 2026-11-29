//! B223 (D185) stage 1: the recipe generator. A world with a rolled
//! [`WorldRecipe`] is shaped here instead of by the legacy pipeline:
//!
//! 1. a soft base field (relief) with the city's ground kept flat in the
//!    middle 60 % of the frame (T92);
//! 2. the primary landform shapes the vertex grid (mountains, canyon, coast,
//!    delta, plain), hard edges (canyon walls, sea cliffs, buttes) after the
//!    soft smoothing so they stay cliffs;
//! 3. one drainage model: a priority flood from each river's outlet over the
//!    final heights gives every tile a downhill route; rivers follow it,
//!    tributaries join the main river, widths come from flow accumulation,
//!    water surfaces never rise downstream, lakes sit at their spill level;
//! 4. the shared finishing passes (water shaping, materials, planting,
//!    massifs).
//!
//! Scale (product view, H109): a tile is ~7 m across, a level ~2.3 m. A map at
//! 7040x1440 is 169 tiles a side (~1.2 km), so real landforms are compressed in
//! plan and their relief exaggerated about x2-3 (D183 "slightly boosted for
//! readability"); see `notes/B223.md` for the numbers and sources.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::*;
use crate::recipe::{DeltaKind, Feature, Landform, Relief, RiverStyle, WorldRecipe};

/// The visible frame in tile space, for the product's 1440-row screens with a
/// 30 % sky band (D43, D61): `p = x - y` across, `q = x + y` down the screen.
///
/// Round 2: measured against the renderer's camera (`worlds-sheet` probe,
/// product view, 64 px tile): a tile row of `q` is 16 px, a level 12 px, the
/// horizon at `q = W/64` and the bottom 63 rows below it. Stage 1 assumed a
/// 24 px level, so it put the horizon 6.5 rows too far back and allowed the
/// land half the height the screen gives it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub w: i32,
    pub h: i32,
    /// Half the visible width in `p`.
    pub ph: f32,
    /// `q` at the horizon line and at the bottom of the screen (ground level).
    pub q0: f32,
    pub q1: f32,
    /// Levels the land line rises per row of `q` (a level is 12 px, a row 16).
    pub lpq: f32,
}

impl Frame {
    pub fn of(w: i32, h: i32) -> Frame {
        let n = w.min(h) as f32;
        // world_for_viewport(W, 1440): n = W/64 + (1440 + 18*12)/32 with the
        // horizon at q = W/64 and the screen's bottom 63 rows of q below it.
        let ph = (n - 51.75).max(0.32 * n);
        let q0 = ph.min(0.9 * n);
        let q1 = (q0 + 63.0).min((w + h) as f32 - 6.0).max(q0 + 8.0);
        Frame { w, h, ph, q0, q1, lpq: 16.0 / 12.0 }
    }

    /// The highest level the land may stand at screen depth `q` and still be
    /// drawn (B42b masks bare ground above the horizon line), at least 3.
    #[inline]
    pub fn cap(&self, q: f32) -> f32 {
        if q < self.q0 { 3.0 } else { ((q - self.q0) * self.lpq).floor().max(3.0) }
    }

    /// The frame `v` below which water or ground at `level` is behind the horizon.
    #[inline]
    pub fn v_hidden(&self, level: f32) -> f32 {
        level / self.lpq / (self.q1 - self.q0)
    }

    /// Frame coordinates of a tile/vertex: `u` -1 (left edge) .. 1 (right),
    /// `v` 0 (horizon) .. 1 (bottom of the screen).
    #[inline]
    pub fn uv(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - y) / self.ph, ((x + y) - self.q0) / (self.q1 - self.q0))
    }

    #[inline]
    pub fn xy(&self, u: f32, v: f32) -> (f32, f32) {
        let p = u * self.ph;
        let q = self.q0 + v * (self.q1 - self.q0);
        ((q + p) * 0.5, (q - p) * 0.5)
    }

    pub fn tile(&self, u: f32, v: f32) -> (i32, i32) {
        let (x, y) = self.xy(u, v);
        (x.round().clamp(1.0, (self.w - 2) as f32) as i32, y.round().clamp(1.0, (self.h - 2) as f32) as i32)
    }

    /// 1 on the city's ground (the middle 60 % of the width, T92, from just
    /// below the horizon down), 0 in the countryside and the back.
    #[inline]
    pub fn city(&self, u: f32, v: f32) -> f32 {
        let a = 1.0 - ss(0.52, 0.66, u.abs());
        let b = ss(0.02, 0.18, v);
        a * b
    }

    /// Is the tile on screen (ground level)?
    pub fn visible(&self, x: i32, y: i32) -> bool {
        let (u, v) = self.uv(x as f32, y as f32);
        u.abs() <= 1.0 && (-0.05..=1.0).contains(&v)
    }
}

#[inline]
fn ss(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The working state of one generation.
struct Gen<'a> {
    fr: Frame,
    w: i32,
    h: i32,
    vw: i32,
    vh: i32,
    seed: u64,
    rng: Rng,
    r: &'a WorldRecipe,
    verts: Vec<f32>,
    /// Vertices a hard landform has set (canyon walls, cliffs): the soft
    /// smoothing leaves them alone.
    hard: Vec<bool>,
    surface_of: Vec<u8>,
    class_of: Vec<u8>,
    beach_of: Vec<bool>,
    sea_level: u8,
    ocean: Option<Ocean>,
    lake: Option<Lake>,
    ponds: Vec<Lake>,
    features: Vec<(Feature, i32, i32)>,
    /// Canyon worlds: the canyon's axis, walls and side gorges.
    canyon: Option<CanyonPlan>,
    /// Tiles a terraced landform sets flat at a level (0 = none): canyon steps,
    /// so each step is a cliff face with strata, not a slope (Round 2).
    terr: Vec<u8>,
    /// Where the main river starts and which tiles it may leave by.
    main_src: Option<(i32, i32)>,
    main_out: Vec<bool>,
    /// Tributary sources (they flow to the main river).
    trib_src: Vec<(i32, i32)>,
    /// Delta: the mouths' targets in the still water.
    delta_targets: Vec<(i32, i32)>,
}

#[derive(Clone)]
struct CanyonPlan {
    /// The floor's centre line in tile space, every half tile, from the river's
    /// source end (the -`s` side of the screen) to its exit end.
    pts: Vec<(f32, f32)>,
    /// +1 when the axis runs left to right across the screen.
    s: f32,
    /// The city on the floor (true) or on the near rim.
    on_floor: bool,
    /// Floor half-width (tiles, across the axis) and its level.
    floor: f32,
    floor_level: f32,
    /// The wall steps on the city's side and the far side: (distance past the
    /// floor's edge where the step stands, the level on top of it).
    near: Vec<(f32, f32)>,
    far: Vec<(f32, f32)>,
    /// Side canyons: the line, and whether a tributary runs in it.
    gorges: Vec<(Vec<(f32, f32)>, bool)>,
}

impl CanyonPlan {
    /// Distance to the axis, the nearest axis index, and whether the point is
    /// on the far side (away from the city).
    fn locate(&self, x: f32, y: f32) -> (f32, usize, bool) {
        let n = self.pts.len();
        let d2 = |k: usize| {
            let (ax, ay) = self.pts[k];
            (x - ax) * (x - ax) + (y - ay) * (y - ay)
        };
        // Coarse every 4 tiles, then refine round the best.
        let mut best = (f32::MAX, 0usize);
        let mut k = 0;
        while k < n {
            let d = d2(k);
            if d < best.0 {
                best = (d, k);
            }
            k += 8;
        }
        let lo = best.1.saturating_sub(12);
        let hi = (best.1 + 12).min(n - 1);
        for k in lo..=hi {
            let d = d2(k);
            if d < best.0 {
                best = (d, k);
            }
        }
        let k = best.1;
        let a = self.pts[k.saturating_sub(2)];
        let b = self.pts[(k + 2).min(n - 1)];
        let (tx, ty) = (b.0 - a.0, b.1 - a.1);
        let (ox, oy) = (x - self.pts[k].0, y - self.pts[k].1);
        let cross = tx * oy - ty * ox;
        (best.0.sqrt(), k, cross * self.s < 0.0)
    }

    /// The unit normal at axis index `k` pointing to the far side.
    fn far_normal(&self, k: usize) -> (f32, f32) {
        let n = self.pts.len();
        let a = self.pts[k.saturating_sub(2)];
        let b = self.pts[(k + 2).min(n - 1)];
        let (tx, ty) = (b.0 - a.0, b.1 - a.1);
        let l = tx.hypot(ty).max(1e-3);
        // cross(t, o) * s < 0 on the far side: o = (ty, -tx) * s gives cross = -s * |t|^2.
        (ty / l * self.s, -tx / l * self.s)
    }

    /// The level at distance `d` from the axis: the floor, then the steps.
    /// Each step's edge wanders on its own (spurs and bays), so the benches
    /// change width along the wall.
    fn wall(&self, d: f32, far: bool, x: f32, y: f32, seed: u64) -> f32 {
        let e = d - self.floor + (fbm(x / 6.0, y / 6.0, seed ^ 0xCA_4E_03, 2) - 0.5) * 2.2;
        if e <= 0.0 {
            // On the floor arrangement the river's flat runs along the foot of
            // the far wall, a level under the city's floor.
            if self.on_floor && far && e > -1.8 {
                return self.floor_level - 1.0;
            }
            return self.floor_level;
        }
        let steps = if far { &self.far } else { &self.near };
        let mut lvl = self.floor_level;
        for (k, &(at, l)) in steps.iter().enumerate() {
            let j = (fbm(x / 9.0, y / 9.0, seed ^ (0xCA_4E_10 + k as u64), 2) - 0.5) * 1.8;
            if e >= at + j.max(-at) {
                lvl = l;
            }
        }
        lvl
    }
}

/// One river after routing, before carving.
struct Course {
    line: Vec<(f32, f32)>,
    halfw: Vec<f32>,
    surface: Vec<u8>,
    class: WaterKind,
}

pub(super) fn generate(seed: u64, w: i32, h: i32, recipe: &WorldRecipe, mark_landforms: bool) -> TileMap {
    let biome = recipe.land;
    let neighbour = biome.neighbour(seed);
    let blend_edge = Biome::blend_edge(seed);
    let vw = w + 1;
    let vh = h + 1;
    let mut g = Gen {
        fr: Frame::of(w, h),
        w,
        h,
        vw,
        vh,
        seed,
        rng: Rng::new(seed ^ 0x4232_3233_4C46_0001),
        r: recipe,
        verts: vec![0.0; (vw * vh) as usize],
        hard: vec![false; (vw * vh) as usize],
        surface_of: vec![0; (w * h) as usize],
        class_of: vec![0; (w * h) as usize],
        beach_of: vec![false; (w * h) as usize],
        sea_level: 1,
        ocean: None,
        lake: None,
        ponds: Vec::new(),
        features: Vec::new(),
        canyon: None,
        terr: vec![0; (w * h) as usize],
        main_src: None,
        main_out: vec![false; (w * h) as usize],
        trib_src: Vec::new(),
        delta_targets: Vec::new(),
    };

    // --- 1-2. the land ------------------------------------------------------
    g.base_field();
    match recipe.landform {
        Landform::Mountains => g.mountains(),
        Landform::Canyon => g.canyon_land(),
        Landform::Coast => g.coast(),
        Landform::Delta => g.delta_land(),
        _ => g.plain(),
    }
    g.soft_settle();
    if recipe.landform == Landform::Canyon {
        g.cut_canyon();
    }
    if recipe.landform == Landform::Coast {
        g.coast_cliffs();
    }
    g.place_dry_features();
    g.land_line_cap();

    // --- 3. the drainage ------------------------------------------------------
    let (main, tribs, distributaries) = g.hydrology();
    let mut rivers: Vec<Course> = Vec::new();
    rivers.extend(distributaries);
    rivers.extend(tribs);
    let main_i = rivers.len();
    rivers.push(main);
    // Carve: tributaries and distributaries first, the main river last so its
    // own (lower) levels win where they meet.
    for c in &rivers {
        g.carve(c);
    }
    g.water_features(&rivers[main_i]);
    // Pull every vertex under water down to its surface.
    for y in 0..h {
        for x in 0..w {
            let lvl = g.surface_of[(y * w + x) as usize];
            if lvl == 0 {
                continue;
            }
            for (vx, vy) in [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)] {
                let j = idx(vw, vx, vy);
                if g.verts[j] > lvl as f32 {
                    g.verts[j] = lvl as f32;
                }
            }
        }
    }

    // River records (tile paths with per-tile surfaces).
    // Only the main river carries a current grid (w*h*12 bytes): nothing draws
    // a tributary's current yet, and the map should not grow for it.
    let mut records: Vec<River> = rivers.iter().enumerate().map(|(i, c)| g.record(c, i == main_i)).collect();
    enforce_downhill(&mut records, &mut g.surface_of, &g.class_of, w, h);
    let main_rec = records.remove(main_i);

    // --- 4. tiles and the shared finishing passes ---------------------------
    let mut tiles: Vec<Tile> = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            tiles.push(Tile {
                corner: [
                    g.verts[idx(vw, x, y)].round().clamp(0.0, MAX_LEVEL as f32) as u8,
                    g.verts[idx(vw, x + 1, y)].round().clamp(0.0, MAX_LEVEL as f32) as u8,
                    g.verts[idx(vw, x + 1, y + 1)].round().clamp(0.0, MAX_LEVEL as f32) as u8,
                    g.verts[idx(vw, x, y + 1)].round().clamp(0.0, MAX_LEVEL as f32) as u8,
                ],
                kind: Kind::Grass,
                prop: Prop::None,
                aux: 0,
            });
        }
    }
    // Terraced landforms (canyon steps): flat tiles at their step, so each step
    // is a cliff face. Water keeps the surface the carving gave it.
    for i in 0..tiles.len() {
        let l = g.terr[i];
        if l > 0 && g.surface_of[i] == 0 {
            tiles[i].corner = [l; 4];
        }
    }
    let layout = match (recipe.landform, g.ocean.is_some()) {
        (Landform::Delta, true) => WaterLayout::Delta,
        (_, true) => WaterLayout::Coast,
        _ if g.lake.is_some() => WaterLayout::RiverLake,
        _ => WaterLayout::RiverOnly,
    };
    let mut map = TileMap {
        w,
        h,
        tiles,
        seed,
        river: Some(main_rec),
        lake: g.lake.clone(),
        ponds: std::mem::take(&mut g.ponds),
        ocean: g.ocean.clone(),
        layout,
        water_class: g.class_of.clone(),
        wear: vec![0; (w * h) as usize],
        biome,
        neighbour,
        blend_edge,
        morph: Vec::new(),
        landforms: Vec::new(),
        hills: Vec::new(),
        soft: Default::default(),
        recipe: recipe.clone(),
        tributaries: records,
        features: std::mem::take(&mut g.features),
    };
    shape_water(&mut map, &g.surface_of);
    level_back_edge(&mut map);
    let dry_seed = g.rng.next_u64();
    assign_materials(&mut map, dry_seed, &g.beach_of);
    rock_the_steps(&mut map, &g.terr);
    let mut prng = Rng::new(seed ^ 0x4232_3233_504C_4E54);
    plant(&mut prng, &mut map, seed);
    thin_cover(&mut map, &g.hard, recipe);
    // B46d's massif sprites stand in for big hills; a mountain range or a
    // canyon is the landform itself, drawn as terrain.
    if mark_landforms && !matches!(recipe.landform, Landform::Mountains | Landform::Canyon) {
        crate::massif::plan(&mut map);
    }
    map
}

impl Gen<'_> {
    #[inline]
    fn vi(&self, x: i32, y: i32) -> usize {
        idx(self.vw, x.clamp(0, self.vw - 1), y.clamp(0, self.vh - 1))
    }

    #[inline]
    fn ti(&self, x: i32, y: i32) -> usize {
        (y.clamp(0, self.h - 1) * self.w + x.clamp(0, self.w - 1)) as usize
    }

    fn in_map(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h
    }

    /// The soft base: relief-scaled rolling ground, the city's ground flat.
    fn base_field(&mut self) {
        let amp = match self.r.relief {
            Relief::Flat => 0.9,
            Relief::Rolling => 2.0,
            Relief::Hilly => 3.2,
            Relief::Mountainous => 3.6,
        };
        let s1 = self.seed ^ 0x4232_3233_4241_5345;
        let s2 = self.seed ^ 0x4232_3233_4241_5346;
        for y in 0..self.vh {
            for x in 0..self.vw {
                let (u, v) = self.fr.uv(x as f32, y as f32);
                let n = fbm(x as f32 / 15.0, y as f32 / 15.0, s1, 3);
                let fine = fbm(x as f32 / 6.0, y as f32 / 6.0, s2, 2);
                // The countryside rises a little toward the screen's sides.
                let side = ss(0.55, 1.1, u.abs());
                let mut e = 2.6 + amp * (n - 0.35) + amp * 0.9 * side + 0.5 * (fine - 0.5);
                let c = self.fr.city(u, v);
                let flat = 3.0 + 0.9 * (n - 0.5);
                e = e + (flat - e) * c;
                let i = self.vi(x, y);
                self.verts[i] = e.max(1.6);
            }
        }
    }

    /// Quantise and settle the soft ground (hard vertices are left alone).
    fn soft_settle(&mut self) {
        let keep: Vec<(usize, f32)> = self
            .hard
            .iter()
            .enumerate()
            .filter(|(_, h)| **h)
            .map(|(i, _)| (i, self.verts[i]))
            .collect();
        clamp_vertices(&mut self.verts, self.vw, self.vh, 2);
        despeckle(&mut self.verts, self.vw, self.vh, 2);
        clamp_low_ground(&mut self.verts, self.vw, self.vh, 4);
        for (i, v) in keep {
            self.verts[i] = v.round();
        }
    }

    // ---------------------------------------------------------------------
    // Landforms
    // ---------------------------------------------------------------------

    /// Ridge lines with peaks and passes down one or both sides of the frame,
    /// a low ridge along the back. Only ground below the land line is drawn
    /// (B42b), so the ranges climb from the back toward the front of the
    /// screen; the river comes down from a pass in a side range.
    fn mountains(&mut self) {
        let fr = self.fr;
        let seed = self.seed;
        let both = self.rng.chance(0.55);
        let s0: f32 = if self.rng.chance(0.5) { -1.0 } else { 1.0 };
        let sides: Vec<f32> = if both { vec![s0, -s0] } else { vec![s0] };
        let mtn = self.r.relief == Relief::Mountainous;
        let crest_hi = if mtn { 19.0 } else { 15.0 };
        let v_pass = self.rng.range_f32(0.32, 0.55);
        let sw = 0.24 * fr.ph; // half-width of a side range across, in p
        let s_ridge = seed ^ 0x4D54_4E52;
        for y in 0..self.vh {
            for x in 0..self.vw {
                let (fx, fy) = (x as f32, y as f32);
                let (u, v) = fr.uv(fx, fy);
                let p = fx - fy;
                let q = fx + fy;
                let i = self.vi(x, y);
                let mut e = self.verts[i];
                let rn = fbm(fx / 8.0, fy / 8.0, s_ridge, 3);
                let ridged = 1.0 - (2.0 * rn - 1.0).abs();
                // The back: a low ridge line with spurs, just in front of the horizon.
                let wob = (fbm(p / 23.0, 1.5, seed ^ 0x4D54_0001, 2) - 0.5) * 0.08;
                let db = (v - (0.10 + wob)).abs() / 0.10;
                if db < 1.0 {
                    let t = 1.0 - db;
                    e = e.max(2.0 + 6.0 * t.powf(1.2) * (0.7 + 0.5 * ridged));
                }
                // Side ranges: a soft foothill skirt along each side...
                for &s in sides.iter() {
                    let swob = (fbm(q / 21.0, 7.5 + s, seed ^ 0x4D54_0003, 2) - 0.5) * 0.10 * fr.ph;
                    let spine = s * (0.86 * fr.ph) + swob;
                    let d = (p - spine).abs() / sw;
                    if d < 1.0 {
                        let t = 1.0 - d;
                        e = e.max(2.5 + 6.0 * t.powf(1.1) * (0.7 + 0.4 * ridged));
                    }
                }
                // The city's ground stays low.
                let c = fr.city(u, v);
                if c > 0.0 {
                    e = e + (e.min(3.6) - e) * c;
                }
                self.verts[i] = e.min(MAX_LEVEL as f32);
            }
        }
        // ...and a chain of separate peaks on it, rising toward the front of the
        // screen (the land line allows ~1.3 levels per row of q, B42b). The
        // summits above level 9 are hard, so they stand as rock crags instead
        // of being smoothed into domes; a gap in the first chain is the pass.
        for (k, &s) in sides.iter().enumerate() {
            let mut v = self.rng.range_f32(0.18, 0.26);
            while v < 1.15 {
                let gap = k == 0 && (v - v_pass).abs() < 0.09;
                if !gap {
                    let u = s * self.rng.range_f32(0.76, 0.95);
                    let (cx, cy) = fr.xy(u, v);
                    let room = v * (fr.q1 - fr.q0) * fr.lpq;
                    let ht = (crest_hi * self.rng.range_f32(0.75, 1.0)).min(room + 1.0).min(MAX_LEVEL as f32);
                    let r = self.rng.range_f32(9.0, 12.5);
                    self.peak(cx, cy, r, ht, s_ridge);
                }
                v += self.rng.range_f32(0.16, 0.24);
            }
        }
        // The river: from the pass in the first range, across the frame and out
        // through the bottom of the screen.
        // Inside the pass (the gap in the chain of peaks at u ~0.76-0.95): from
        // the frame's edge it drained outward and ran down off screen (Round 2).
        self.main_src = Some(fr.tile(s0 * 0.80, v_pass));
        self.mark_bottom_outlet();
        // Tributaries: down the other range, or off the back ridge.
        for k in 1..self.r.water.rivers {
            let src = if both && k == 1 {
                fr.tile(-s0 * 0.86, self.rng.range_f32(0.35, 0.6))
            } else {
                fr.tile(self.rng.range_f32(-0.4, 0.4), 0.10)
            };
            self.trib_src.push(src);
        }
    }

    /// One mountain: a ridged cone, steep and hard above level 9.
    fn peak(&mut self, cx: f32, cy: f32, r: f32, ht: f32, rs: u64) {
        let ri = r.ceil() as i32 + 1;
        let (x0, y0) = (cx.round() as i32, cy.round() as i32);
        for y in (y0 - ri).max(0)..=(y0 + ri).min(self.vh - 1) {
            for x in (x0 - ri).max(0)..=(x0 + ri).min(self.vw - 1) {
                let (fx, fy) = (x as f32, y as f32);
                let d = (fx - cx).hypot(fy - cy) / r;
                if d >= 1.0 {
                    continue;
                }
                let rn = fbm(fx / 4.5, fy / 4.5, rs ^ 0x9EA4, 3);
                let ridged = 1.0 - (2.0 * rn - 1.0).abs();
                let t = 1.0 - d;
                let e = 2.5 + (ht - 2.5) * t.powf(0.85) * (0.78 + 0.30 * ridged);
                let i = self.vi(x, y);
                if e > self.verts[i] {
                    self.verts[i] = e.min(MAX_LEVEL as f32);
                    if e >= 9.0 {
                        self.hard[i] = true;
                    }
                }
            }
        }
    }

    /// Only ground below the land line is drawn (B42b): a vertex at level `L`
    /// shows when `L <= (q - q0) * lpq`. Cap the land to it so nothing is cut
    /// flat by the mask (the back is the far plain's job).
    fn land_line_cap(&mut self) {
        for y in 0..self.vh {
            for x in 0..self.vw {
                let cap = self.fr.cap((x + y) as f32);
                let i = self.vi(x, y);
                if self.verts[i] > cap {
                    self.verts[i] = cap.floor().max(3.0);
                }
            }
        }
    }

    /// Outlets along the map's front edges, below the screen.
    fn mark_bottom_outlet(&mut self) {
        let (w, h) = (self.w, self.h);
        for y in 0..h {
            for x in 0..w {
                if x == w - 1 || y == h - 1 {
                    let (u, v) = self.fr.uv(x as f32, y as f32);
                    if v > 1.0 && u.abs() < 0.8 {
                        let i = self.ti(x, y);
                        self.main_out[i] = true;
                    }
                }
            }
        }
    }

    /// Outlets on the map edge at one side of the screen (`s` -1 left, +1 right)
    /// in a band of `v`.
    fn mark_side_outlet(&mut self, s: f32, v_lo: f32, v_hi: f32) {
        let (w, h) = (self.w, self.h);
        for y in 0..h {
            for x in 0..w {
                if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    let (u, v) = self.fr.uv(x as f32, y as f32);
                    if u * s > 0.6 && (v_lo..=v_hi).contains(&v) {
                        let i = self.ti(x, y);
                        self.main_out[i] = true;
                    }
                }
            }
        }
    }

    /// The canyon (Round 2: deep, not a stripe). Two arrangements, from the
    /// recipe's `form`:
    ///
    /// - **floor**: the city on a broad canyon floor; behind it the far wall
    ///   climbs in banded steps to the skyline, and on one side the wall swings
    ///   forward to the bottom of the screen; the river hugs the foot of the wall.
    /// - **rim**: the city on the near rim; a narrow gorge runs across behind
    ///   it and bends forward down one side, its far wall stepping up to a high
    ///   tableland.
    ///
    /// Only ground below the land line is drawn (B42b): a wall at screen depth
    /// `v` can stand ~`42 v` levels tall, so the canyon sits well forward of
    /// the horizon (the stage-1 one sat at `v` ~0.23 and could only be ~4
    /// levels deep). The walls are flat terraces a level apart per tile
    /// (`terr`), so each step draws as a strata face (`draw_face`, B46c) instead
    /// of a red slope.
    fn canyon_land(&mut self) {
        let fr = self.fr;
        let on_floor = self.r.canyon_floor();
        let s: f32 = if self.r.form & 2 == 0 { 1.0 } else { -1.0 };
        let rng = &mut self.rng;
        let to_v = std::f32::consts::SQRT_2 / (fr.q1 - fr.q0); // tiles across -> v
        // Positions in frame `v`: far enough forward that the land line leaves
        // the far wall ~15 levels of room (the cap falls ~1.3 levels a tile
        // toward the horizon), near enough the back that the city keeps its
        // ground (55 % of the middle buildable, T92).
        let (floor, floor_level, v_axis, v_side, v_other, u0) = if on_floor {
            let hw = rng.range_f32(14.0, 17.0);
            let v_foot = rng.range_f32(0.30, 0.37);
            let va = v_foot + hw * to_v;
            (hw, 2.0, va, va + rng.range_f32(0.40, 0.65), va - rng.range_f32(0.0, 0.08), rng.range_f32(0.46, 0.62))
        } else {
            // On the rim the gorge comes from the back and runs toward the
            // viewer down one side (u_back -> u_front, reused as v_axis/v_side),
            // where the land line leaves its walls the full height of the map.
            let hw = rng.range_f32(1.8, 2.8);
            let u_back = rng.range_f32(0.30, 0.62);
            let u_front = rng.range_f32(0.60, 0.80);
            (hw, 1.0, u_back, u_front, 0.0, 0.0)
        };
        // Bays and spurs along the wall (a straight wall draws its river as a
        // ruler line across the screen).
        let amp = rng.range_f32(0.05, 0.08);
        let lam = rng.range_f32(22.0, 40.0);
        let ph0 = rng.range_f32(0.0, TAU);
        let bend_w = rng.range_f32(0.40, 0.60);
        // The far wall: mostly face. A first cliff of 4-6 levels, then steps
        // of 3-5 over ledges 0.4-1.0 tiles deep (a ledge a tile deep takes as
        // much screen height as two levels of face), up to a tableland at the
        // top level the map has; the land line cuts it at the skyline.
        let mut far = Vec::new();
        let mut lvl = floor_level + rng.range_f32(4.0, 6.0).round();
        let mut at = 0.0f32;
        far.push((at, lvl));
        while lvl < MAX_LEVEL as f32 {
            at += rng.range_f32(0.4, 1.0);
            lvl = (lvl + rng.range_f32(3.0, 5.0).round()).min(MAX_LEVEL as f32);
            far.push((at, lvl));
        }
        // The city's side: on the rim arrangement one cliff up to the rim at 4-5
        // (the founding spot is at 5 or less, D35); on the floor arrangement a
        // near wall off the bottom of the screen.
        let near: Vec<(f32, f32)> = if on_floor {
            vec![(0.0, 5.0), (rng.range_f32(1.0, 2.0), 7.0), (rng.range_f32(2.5, 3.5), 9.0)]
        } else {
            vec![(0.0, 4.0 + rng.chance(0.5) as u8 as f32)]
        };
        let seed = self.seed;
        let pts: Vec<(f32, f32)> = {
            let mut v = Vec::new();
            // `t` runs from the -s side of the screen (the source) to the +s
            // side (the exit); the bend is on the +s side.
            let mut t = -1.7f32;
            while t <= 1.7 {
                if !on_floor {
                    // The rim's gorge: `t` runs from behind the horizon to below
                    // the screen; `u` eases from the back to the front position.
                    // On to v ~2.6: the map's front edges are far below the
                    // screen (v ~2 at the sides), and the river leaves by them.
                    let vv = (t + 1.7) / 3.4 * 2.9 - 0.25;
                    let k = ss(-0.1, 0.9, vv);
                    let uu = v_axis + (v_side - v_axis) * k
                        + amp * 2.0 * (vv * (fr.q1 - fr.q0) / lam * 3.0 + ph0).sin()
                        + (fbm(vv * 4.0, 5.1, seed ^ 0xCA_4E_01, 2) - 0.5) * 0.05;
                    let (x, y) = fr.xy(s * uu, vv);
                    if x > -24.0 && y > -24.0 && x < (self.w + 24) as f32 && y < (self.h + 24) as f32 {
                        v.push((x, y));
                    }
                    t += 0.002;
                    continue;
                }
                let side = ss(u0, u0 + bend_w, t);
                let other = ss(u0, u0 + bend_w, -t);
                let vv = v_axis + (v_side - v_axis) * side + (v_other - v_axis) * other
                    + amp * (t * fr.ph / lam + ph0).sin()
                    + (fbm(t * fr.ph / 14.0, 3.3, seed ^ 0xCA_4E_01, 2) - 0.5) * 0.16;
                let (x, y) = fr.xy(s * t, vv);
                if x > -24.0 && y > -24.0 && x < (self.w + 24) as f32 && y < (self.h + 24) as f32 {
                    v.push((x, y));
                }
                t += 0.002;
            }
            resample(&v, 0.5)
        };
        // `locate` takes the city's side as the one where cross(tangent, offset)
        // has the sign of `s`: toward the middle for the rim's gorge (running
        // down the screen on the +s side) as for the floor's axis.
        let s_side = s;
        let cp = CanyonPlan { pts, s: s_side, on_floor, floor, floor_level, near, far, gorges: Vec::new() };
        // The soft ground the canyon is cut into: the city's side at the rim (or
        // the floor), the far side a tableland.
        for y in 0..self.vh {
            for x in 0..self.vw {
                let (fx, fy) = (x as f32, y as f32);
                let (u, v) = fr.uv(fx, fy);
                let nz = fbm(fx / 13.0, fy / 13.0, seed ^ 0xCA_4E_02, 3);
                let (_, _, far_side) = cp.locate(fx, fy);
                let side = ss(0.62, 1.1, u.abs());
                let top = if far_side { cp.far.last().unwrap().1 } else { cp.near.last().unwrap().1 };
                let mut e = top + 0.9 * (nz - 0.5) + side * 1.5 * nz;
                if !far_side && !on_floor {
                    let c = fr.city(u, v);
                    e += (top + 0.3 * (nz - 0.5) - e) * c;
                }
                let i = self.vi(x, y);
                self.verts[i] = e;
            }
        }
        // The river runs the floor from the -s end out through the +s end; on
        // the floor arrangement it keeps to the foot of the far wall.
        let inside = |p: &(f32, f32), w: i32, h: i32| p.0 >= 1.0 && p.1 >= 1.0 && p.0 <= (w - 2) as f32 && p.1 <= (h - 2) as f32;
        let first = cp.pts.iter().position(|p| inside(p, self.w, self.h)).unwrap_or(0);
        let last = cp.pts.iter().rposition(|p| inside(p, self.w, self.h)).unwrap_or(cp.pts.len() - 1);
        let src = if on_floor {
            // The first point of the river's flat (along the foot of the far
            // wall) that is on the map, so the river keeps to the wall from the
            // start instead of crossing the city's floor.
            let mut p = cp.pts[first];
            for k in first..=last {
                let (nx, ny) = cp.far_normal(k);
                let (ax, ay) = cp.pts[k];
                let c = (ax + nx * (floor - 2.0), ay + ny * (floor - 2.0));
                if inside(&c, self.w, self.h) && self.fr.visible(c.0 as i32, c.1 as i32) {
                    p = c;
                    break;
                }
            }
            p
        } else {
            cp.pts[first]
        };
        self.main_src = Some((src.0.round().clamp(1.0, (self.w - 2) as f32) as i32, src.1.round().clamp(1.0, (self.h - 2) as f32) as i32));
        // Outlets: the map edge across the floor at the exit end.
        let tail = last.saturating_sub(cp.pts.len() / 6);
        for y in 0..self.h {
            for x in 0..self.w {
                if !(x == 0 || y == 0 || x == self.w - 1 || y == self.h - 1) {
                    continue;
                }
                let (d, k, _) = cp.locate(x as f32 + 0.5, y as f32 + 0.5);
                if d <= floor + 0.5 && k >= tail {
                    let i = self.ti(x, y);
                    self.main_out[i] = true;
                }
            }
        }
        // Side canyons: tributaries off the far tableland (and, on the rim,
        // one may come in from the countryside on the open side).
        for k in 1..self.r.water.rivers {
            let src = if on_floor {
                fr.tile(self.rng.range_f32(-0.45, 0.45), (v_axis - floor * to_v - self.rng.range_f32(0.06, 0.10)).max(0.10))
            } else {
                // Off the far tableland, beyond the gorge.
                fr.tile(s * self.rng.range_f32(0.92, 1.05), self.rng.range_f32(0.35, 0.85))
            };
            self.trib_src.push(src);
        }
        // Dry side gorges (alcoves) into the far wall: 0-2, so two canyons of
        // one land do not share a skyline.
        let dry = self.rng.usize(3);
        let mut gorges: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
        for &ts in &self.trib_src.clone() {
            gorges.push((self.gorge_line(&cp, ts), true));
        }
        for _ in 0..dry {
            let u = self.rng.range_f32(-0.9, 0.9);
            let k = cp
                .pts
                .iter()
                .enumerate()
                .min_by(|a, b| {
                    let da = (fr.uv(a.1 .0, a.1 .1).0 - u).abs();
                    let db = (fr.uv(b.1 .0, b.1 .1).0 - u).abs();
                    da.partial_cmp(&db).unwrap()
                })
                .map(|(k, _)| k)
                .unwrap_or(0);
            let (nx, ny) = cp.far_normal(k);
            let (ax, ay) = cp.pts[k];
            let reach = floor + cp.far.last().unwrap().0 + self.rng.range_f32(3.0, 7.0);
            let end = (ax + nx * reach, ay + ny * reach);
            let start = (ax + nx * (floor - 0.5), ay + ny * (floor - 0.5));
            let n = (reach * 2.0) as usize;
            let wob = self.rng.range_f32(-1.5, 1.5);
            let line: Vec<(f32, f32)> = (0..=n)
                .map(|j| {
                    let t = j as f32 / n as f32;
                    let side = (t * std::f32::consts::PI).sin() * wob;
                    (start.0 + (end.0 - start.0) * t - ny * side, start.1 + (end.1 - start.1) * t + nx * side)
                })
                .collect();
            gorges.push((line, false));
        }
        let mut cp = cp;
        cp.gorges = gorges;
        self.canyon = Some(cp);
    }

    /// A side canyon's line from a tributary source to the canyon floor.
    fn gorge_line(&self, cp: &CanyonPlan, src: (i32, i32)) -> Vec<(f32, f32)> {
        let (sx, sy) = (src.0 as f32, src.1 as f32);
        let (_, k, _) = cp.locate(sx, sy);
        let (ex, ey) = cp.pts[k];
        let n = 48;
        let ph = (self.seed % 97) as f32;
        (0..=n)
            .map(|j| {
                let t = j as f32 / n as f32;
                let wob = (t * 9.0 + ph).sin() * 2.5 * (1.0 - t) * t * 4.0;
                (sx + (ex - sx) * t + wob, sy + (ey - sy) * t - wob)
            })
            .collect()
    }

    /// Cut the canyon into the ground: every vertex and tile in the canyon takes
    /// its level from the wall profile (floor, steps, benches, side gorges),
    /// capped by the land line. Vertices are hard (the soft smoothing leaves
    /// them); tiles go flat at their step (`terr`) so every step is a cliff.
    fn cut_canyon(&mut self) {
        let Some(cp) = self.canyon.clone() else { return };
        let seed = self.seed;
        let fr = self.fr;
        let cap = |q: f32| fr.cap(q);
        let reach = cp.floor + cp.far.last().unwrap().0.max(cp.near.last().unwrap().0) + 2.5;
        let hanging = self.r.has(Feature::Waterfall) && cp.gorges.iter().any(|g| g.1);
        let level_at = |fx: f32, fy: f32| -> Option<f32> {
            let (d, _, far) = cp.locate(fx, fy);
            let mut lvl = if d <= reach { Some(cp.wall(d, far, fx, fy, seed)) } else { None };
            for (gi, (line, wet)) in cp.gorges.iter().enumerate() {
                let mut best = f32::MAX;
                for &(lx, ly) in line.iter().step_by(2) {
                    best = best.min((fx - lx).hypot(fy - ly));
                }
                if best > 7.0 {
                    continue;
                }
                let fl = if hanging && *wet && gi == 0 { cp.floor_level + 2.0 } else { cp.floor_level };
                let g = if best <= 1.4 { fl } else { fl + 2.0 * ((best - 1.4) / 1.2).ceil() };
                lvl = Some(lvl.map_or(g, |l: f32| l.min(g)));
            }
            lvl
        };
        for y in 0..self.vh {
            for x in 0..self.vw {
                if let Some(e) = level_at(x as f32, y as f32) {
                    let i = self.vi(x, y);
                    self.verts[i] = e.min(cap((x + y) as f32));
                    self.hard[i] = true;
                }
            }
        }
        for y in 0..self.h {
            for x in 0..self.w {
                if let Some(e) = level_at(x as f32 + 0.5, y as f32 + 0.5) {
                    let e = e.min(cap((x + y) as f32));
                    let i = self.ti(x, y);
                    self.terr[i] = e.clamp(1.0, MAX_LEVEL as f32) as u8;
                }
            }
        }
        // The floor arrangement's river starts on its flat (the strip a level
        // under the city's floor along the far wall's foot): the on-screen tile
        // of it nearest the source end that the flat joins to the exit (a scrap
        // of flat cut off by the map's edge would send the river across the
        // city's floor to find it).
        if cp.on_floor {
            let lo = cp.floor_level as u8 - 1;
            let (w, h) = (self.w, self.h);
            let n = cp.pts.len();
            let mut seen = vec![false; (w * h) as usize];
            let mut queue = std::collections::VecDeque::new();
            for y in 0..h {
                for x in 0..w {
                    let i = self.ti(x, y);
                    if self.terr[i] == lo && (x == 0 || y == 0 || x == w - 1 || y == h - 1) {
                        let (_, k, _) = cp.locate(x as f32 + 0.5, y as f32 + 0.5);
                        if k >= n * 3 / 5 {
                            seen[i] = true;
                            queue.push_back((x, y));
                        }
                    }
                }
            }
            let mut best: Option<(usize, (i32, i32))> = None;
            while let Some((x, y)) = queue.pop_front() {
                if self.fr.visible(x, y) {
                    let (_, k, _) = cp.locate(x as f32 + 0.5, y as f32 + 0.5);
                    if best.is_none_or(|b| k < b.0) {
                        best = Some((k, (x, y)));
                    }
                }
                // Four ways, as the routing walks (a diagonal pinch is a wall).
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (nx, ny) = (x + dx, y + dy);
                    if self.in_map(nx, ny) {
                        let j = self.ti(nx, ny);
                        if !seen[j] && self.terr[j] == lo {
                            seen[j] = true;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }
            if let Some((_, p)) = best {
                self.main_src = Some(p);
            }
        }
        if hanging {
            if let Some((line, _)) = cp.gorges.iter().find(|g| g.1) {
                let (lx, ly) = *line.last().unwrap();
                self.features.push((Feature::Waterfall, lx.round() as i32, ly.round() as i32));
            }
        }
    }

    /// The sea along one side; the land behind it rolls up to hills on the far
    /// side. Bays and headlands along the shore.
    fn coast(&mut self) {
        let s = self.r.water.coast.signum() as f32;
        let s = if s == 0.0 { 1.0 } else { s };
        self.sea_level = 1;
        let shore = self.shoreline(s, 0.70, 0.11);
        self.lay_sea(s, &shore);
        // Hills inland on the far side.
        let fr = self.fr;
        for y in 0..self.vh {
            for x in 0..self.vw {
                let (u, v) = fr.uv(x as f32, y as f32);
                let i = self.vi(x, y);
                let inland = ss(0.55, 1.15, -u * s);
                if inland > 0.0 {
                    let n = fbm(x as f32 / 11.0, y as f32 / 11.0, self.seed ^ 0xC0_A5_01, 3);
                    let lift = inland * (3.0 + 7.0 * n) * if self.r.relief >= Relief::Hilly { 1.0 } else { 0.6 };
                    let c = fr.city(u, v);
                    self.verts[i] += lift * (1.0 - c);
                }
            }
        }
        // The river: from the inland hills to the sea, in view. A source on the
        // horizon itself would run along it (Round 2), one behind it would
        // reach the sea out of sight.
        let src = fr.tile(-s * 0.88, self.rng.range_f32(0.30, 0.50));
        self.main_src = Some(src);
        self.mark_sea_outlet();
        for _ in 1..self.r.water.rivers {
            let v = self.rng.range_f32(0.6, 1.0);
            self.trib_src.push(fr.tile(-s * 0.9, v));
        }
    }

    /// The shore's `p` along the screen (sampled per `q`), with bays and
    /// headlands: `base` of the half-width, wobble amplitude `amp` of it.
    fn shoreline(&mut self, s: f32, base: f32, amp: f32) -> Vec<f32> {
        let lam = self.rng.range_f32(22.0, 34.0);
        let ph0 = self.rng.range_f32(0.0, TAU);
        let n = (self.w + self.h) as usize + 2;
        let ws = self.seed ^ 0x5E_A5_01;
        (0..n)
            .map(|q| {
                let qf = q as f32;
                let bay = (qf / lam + ph0).sin() * 0.75 + (fbm(qf / 13.0, 0.5, ws, 2) - 0.5) * 1.2;
                s * self.fr.ph * (base + amp * bay)
            })
            .collect()
    }

    /// Lay the sea beyond the shoreline: water, a beach shelf, the land
    /// climbing away from it.
    fn lay_sea(&mut self, s: f32, shore: &[f32]) {
        let level = self.sea_level;
        let mut tiles = 0usize;
        for y in 0..self.h {
            for x in 0..self.w {
                let q = (x + y) as usize;
                let p = (x - y) as f32;
                let d = s * (p - shore[q.min(shore.len() - 1)]);
                let i = self.ti(x, y);
                if d > 0.0 {
                    self.surface_of[i] = level;
                    self.class_of[i] = WaterKind::Sea.code();
                    tiles += 1;
                } else if d > -3.5 {
                    self.beach_of[i] = true;
                }
            }
        }
        for y in 0..self.vh {
            for x in 0..self.vw {
                let q = ((x + y) as usize).min(shore.len() - 1);
                let p = (x - y) as f32;
                let d = s * (p - shore[q]);
                let i = self.vi(x, y);
                if d > 0.0 {
                    self.verts[i] = self.verts[i].min(level as f32);
                } else {
                    let cap = level as f32 + 1.0 + (-d - 3.0).max(0.0) * 0.6;
                    self.verts[i] = self.verts[i].min(cap);
                }
            }
        }
        let mean = shore.iter().skip(self.fr.q0 as usize).take(60).sum::<f32>() / 60.0;
        self.ocean = Some(Ocean { side: s as i8, shore_p: mean, level, tiles, reef: 0.0 });
    }

    fn mark_sea_outlet(&mut self) {
        // Only water in view: the sea runs on behind the horizon, and a river
        // routed to that part of it would run out of sight its whole way.
        for i in 0..self.main_out.len() {
            if self.class_of[i] == WaterKind::Sea.code() || self.class_of[i] == WaterKind::Lake.code() {
                let (x, y) = ((i as i32) % self.w, (i as i32) / self.w);
                let (_, v) = self.fr.uv(x as f32, y as f32);
                if v > 0.2 {
                    self.main_out[i] = true;
                }
            }
        }
    }

    /// Cliffs on the headlands (hilly coasts): the land stands at 5-6 right to
    /// a wave-cut platform at the sea's edge; sea stacks stand off them.
    fn coast_cliffs(&mut self) {
        if self.r.relief < Relief::Hilly {
            return;
        }
        let Some(o) = self.ocean.clone() else { return };
        let s = o.side as f32;
        let level = o.level as f32;
        let cliff_top = 5.0 + if self.r.land == Biome::Tundra { 1.0 } else { 0.0 };
        // Headlands: where the shore stands seaward of its mean.
        let mut stacks: Vec<(i32, i32)> = Vec::new();
        for y in 0..self.vh {
            for x in 0..self.vw {
                let (fx, fy) = (x as f32, y as f32);
                let (u, v) = self.fr.uv(fx, fy);
                let tx = x.min(self.w - 1);
                let ty = y.min(self.h - 1);
                let i = self.ti(tx, ty);
                if self.class_of[i] == WaterKind::Sea.code() {
                    continue;
                }
                // Distance inland to the nearest sea tile along p (cheap scan).
                let mut dist = 99;
                for k in 1..8 {
                    let (nx, ny) = (tx + (s as i32) * k, ty);
                    let (mx, my) = (tx, ty - (s as i32) * k);
                    let sea = |gx: i32, gy: i32| {
                        gx >= 0 && gy >= 0 && gx < self.w && gy < self.h
                            && self.class_of[self.ti(gx, gy)] == WaterKind::Sea.code()
                    };
                    if sea(nx, ny) || sea(mx, my) {
                        dist = k;
                        break;
                    }
                }
                if dist > 6 {
                    continue;
                }
                let head = (fx - fy) * s - o.shore_p * s;
                if head < 1.5 || self.fr.city(u, v) > 0.6 {
                    continue;
                }
                let vi = self.vi(x, y);
                let e = if dist <= 1 { level + 1.0 } else { cliff_top + (dist as f32 - 2.0) * 0.3 };
                self.verts[vi] = self.verts[vi].max(e);
                self.hard[vi] = true;
                if dist <= 1 {
                    self.beach_of[i] = false;
                }
                if dist == 1 && head > 4.0 && hash2(tx, ty, self.seed ^ 0x57AC) > 0.93 {
                    stacks.push((tx + (s as i32) * 3, ty - (s as i32)));
                }
            }
        }
        if self.r.has(Feature::SeaStack) {
            if stacks.is_empty() {
                // No headland: stacks off the middle of the shore.
                let (x, y) = self.fr.tile(s * 0.84, 0.35);
                stacks.push((x, y));
            }
            stacks.truncate(4);
            for (k, &(cx, cy)) in stacks.iter().enumerate() {
                let r = if k % 2 == 0 { 1 } else { 0 };
                let top = cliff_top + 1.0 - (k as f32 * 0.5);
                for dy in 0..=r {
                    for dx in 0..=r {
                        let (x, y) = (cx + dx, cy + dy);
                        if !self.in_map(x, y) {
                            continue;
                        }
                        let i = self.ti(x, y);
                        self.surface_of[i] = 0;
                        self.class_of[i] = 0;
                        for (vx, vy) in [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)] {
                            let j = self.vi(vx, vy);
                            self.verts[j] = top;
                            self.hard[j] = true;
                        }
                    }
                }
                if k == 0 {
                    self.features.push((Feature::SeaStack, cx, cy));
                }
            }
        }
    }

    /// A delta: a flat land where the river reaches still water (the sea on one
    /// side, or a great lake at the back corner) and splits into distributaries
    /// across a lobe it has built out into the water.
    fn delta_land(&mut self) {
        let fr = self.fr;
        let into_sea = self.r.water.coast != 0;
        let s = if self.r.water.coast != 0 { self.r.water.coast.signum() as f32 } else if self.rng.chance(0.5) { -1.0 } else { 1.0 };
        self.sea_level = 1;
        // Flatten everything: a delta is a level or two over the water.
        for i in 0..self.verts.len() {
            self.verts[i] = 2.0 + (self.verts[i] - 2.6).clamp(-0.4, 0.8) * 0.6;
        }
        // The still water.
        let mouth_v = self.rng.range_f32(0.30, 0.55);
        let (mouth, lobe_dir): ((f32, f32), (f32, f32));
        if into_sea {
            let shore = self.shoreline(s, 0.74, 0.04);
            self.lay_sea(s, &shore);
            let (mx, my) = fr.xy(s * 0.74, mouth_v);
            mouth = (mx, my);
            // Seaward in tile space: +p is (+x, -y).
            lobe_dir = (s * 0.7071, -s * 0.7071);
        } else {
            // A great lake at one side of the frame, in front of the horizon.
            let (cx, cy) = fr.xy(s * 0.88, 0.50);
            let (rx, ry) = (fr.ph * 0.24, (fr.q1 - fr.q0) * 0.42);
            let level = 1u8;
            let mut tiles = 0;
            for y in 0..self.h {
                for x in 0..self.w {
                    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                    // Ellipse in screen space: p across, q down.
                    let (dp, dq) = (dx - dy, dx + dy);
                    let wob = 1.0 + 0.12 * (fbm(x as f32 / 7.0, y as f32 / 7.0, self.seed ^ 0xDE_17_01, 2) - 0.5);
                    if (dp / rx).powi(2) + (dq / ry).powi(2) < wob * wob {
                        let i = self.ti(x, y);
                        self.surface_of[i] = level;
                        self.class_of[i] = WaterKind::Lake.code();
                        tiles += 1;
                    }
                }
            }
            self.lake = Some(Lake { centre: (cx as i32, cy as i32), level, tiles });
            for y in 0..self.h {
                for x in 0..self.w {
                    if self.surface_of[self.ti(x, y)] > 0 {
                        for (vx, vy) in [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)] {
                            let j = self.vi(vx, vy);
                            self.verts[j] = self.verts[j].min(level as f32);
                        }
                    }
                }
            }
            // The mouth: where a line from the lake's centre toward the middle of
            // the frame leaves the water.
            let (tx, ty) = fr.xy(0.0, 0.6);
            let (mut mx, mut my) = (cx, cy);
            for k in 0..400 {
                let t = k as f32 / 400.0;
                let (px, py) = (cx + (tx - cx) * t, cy + (ty - cy) * t);
                let (ix, iy) = (px.round() as i32, py.round() as i32);
                if !self.in_map(ix, iy) || self.surface_of[self.ti(ix, iy)] == 0 {
                    break;
                }
                mx = px;
                my = py;
            }
            mouth = (mx, my);
            let to = (cx - mx, cy - my);
            let l = to.0.hypot(to.1).max(1e-3);
            lobe_dir = (to.0 / l, to.1 / l);
        }
        // Build the lobe out into the water and pick the distributaries' mouths.
        let kind = self.r.water.delta;
        let reach = match kind {
            DeltaKind::Arcuate => 13.0,
            DeltaKind::BirdsFoot => 18.0,
            DeltaKind::Cuspate => 10.0,
        };
        let (dxu, dyu) = lobe_dir;
        let (nxu, nyu) = (-dyu, dxu);
        let lobe_ok = |gx: f32, gy: f32| -> bool {
            let (rx, ry) = (gx - mouth.0, gy - mouth.1);
            let a = rx * dxu + ry * dyu; // along (seaward)
            let b = rx * nxu + ry * nyu; // across
            if a < -2.0 {
                return false;
            }
            match kind {
                DeltaKind::Arcuate => a * a + (b * 0.75).powi(2) < reach * reach,
                DeltaKind::Cuspate => a < reach - b.abs() * 0.9,
                DeltaKind::BirdsFoot => {
                    // Three fingers fanning at -35, 0, +35 degrees.
                    [-0.61f32, 0.0, 0.61].iter().any(|&ang| {
                        let (ca, sa) = (ang.cos(), ang.sin());
                        let fa = a * ca + b * sa;
                        let fb = -a * sa + b * ca;
                        fa > -1.0 && fa < reach && fb.abs() < 2.3 - fa * 0.06
                    }) || a * a + b * b < 16.0
                }
            }
        };
        for y in 0..self.h {
            for x in 0..self.w {
                if !lobe_ok(x as f32, y as f32) {
                    continue;
                }
                let i = self.ti(x, y);
                if self.surface_of[i] > 0 {
                    self.surface_of[i] = 0;
                    self.class_of[i] = 0;
                    self.beach_of[i] = true;
                    for (vx, vy) in [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)] {
                        let j = self.vi(vx, vy);
                        self.verts[j] = self.verts[j].max(2.0).min(2.0);
                        self.hard[j] = true;
                    }
                }
            }
        }
        // The mouths, out at the lobe's edge.
        let n_mouths = match kind {
            DeltaKind::Arcuate => 5,
            DeltaKind::BirdsFoot => 3,
            DeltaKind::Cuspate => 2,
        };
        for k in 0..n_mouths {
            let t = if n_mouths == 1 { 0.0 } else { k as f32 / (n_mouths - 1) as f32 * 2.0 - 1.0 };
            let ang: f32 = match kind {
                DeltaKind::Arcuate => t * 0.95,
                DeltaKind::BirdsFoot => t * 0.61,
                DeltaKind::Cuspate => t * 0.35,
            };
            let (ca, sa) = (ang.cos(), ang.sin());
            let dir = (dxu * ca + nxu * sa, dyu * ca + nyu * sa);
            let r = match kind {
                DeltaKind::Arcuate => reach / (ca * ca + (sa * 0.75).powi(2)).sqrt().max(0.75),
                _ => reach,
            } + 1.5;
            let tx = (mouth.0 + dir.0 * r).round() as i32;
            let ty = (mouth.1 + dir.1 * r).round() as i32;
            // A mouth is only a mouth in still water: the nearest sea or lake
            // tile to where the branch aims.
            let mut best = (tx.clamp(1, self.w - 2), ty.clamp(1, self.h - 2));
            let mut bd = i32::MAX;
            for yy in (ty - 25).max(0)..=(ty + 25).min(self.h - 1) {
                for xx in (tx - 25).max(0)..=(tx + 25).min(self.w - 1) {
                    let c = WaterKind::from_code(self.class_of[self.ti(xx, yy)]);
                    if matches!(c, WaterKind::Sea | WaterKind::Lake) {
                        let d = (xx - tx).abs() + (yy - ty).abs();
                        if d < bd {
                            bd = d;
                            best = (xx, yy);
                        }
                    }
                }
            }
            if !self.delta_targets.contains(&best) {
                self.delta_targets.push(best);
            }
        }
        // The river: from out of sight beyond the far inland corner to the mouth.
        let src = fr.tile(-s * 0.9, -0.35);
        self.main_src = Some(src);
        let (mx, my) = (mouth.0.round() as i32, mouth.1.round() as i32);
        for dy in -1..=1 {
            for dx in -1..=1 {
                if self.in_map(mx + dx, my + dy) {
                    let i = self.ti(mx + dx, my + dy);
                    self.main_out[i] = true;
                }
            }
        }
        // Wetland: pools in the low ground on the lobe and beside the river.
        for y in 0..self.h {
            for x in 0..self.w {
                let i = self.ti(x, y);
                if self.surface_of[i] > 0 {
                    continue;
                }
                let (u, v) = fr.uv(x as f32, y as f32);
                let near_lobe = ((x as f32 - mouth.0).hypot(y as f32 - mouth.1)) < reach * 1.6;
                if !near_lobe || fr.city(u, v) > 0.3 {
                    continue;
                }
                let pool = fbm(x as f32 / 4.0, y as f32 / 4.0, self.seed ^ 0xDE_17_02, 2);
                if pool > 0.70 {
                    self.surface_of[i] = 2;
                    self.class_of[i] = WaterKind::Pond.code();
                }
            }
        }
        for _ in 1..self.r.water.rivers {
            let v = self.rng.range_f32(0.7, 1.0);
            self.trib_src.push(fr.tile(-s * 0.85, v));
        }
    }

    /// A rolling plain: the old look, low hills at the sides, a winding river
    /// across the whole width.
    fn plain(&mut self) {
        let fr = self.fr;
        let s: f32 = if self.rng.chance(0.5) { -1.0 } else { 1.0 };
        // A couple of low hills in the countryside.
        for k in 0..2 {
            let side = if k == 0 { s } else { -s };
            let (cx, cy) = fr.xy(side * self.rng.range_f32(0.75, 0.95), self.rng.range_f32(0.1, 0.8));
            let r = self.rng.range_f32(9.0, 14.0);
            let ht = self.rng.range_f32(3.0, 5.5);
            for y in 0..self.vh {
                for x in 0..self.vw {
                    let d = (x as f32 - cx).hypot(y as f32 - cy) / r;
                    if d < 1.0 {
                        let i = self.vi(x, y);
                        self.verts[i] += ht * (1.0 - d * d);
                    }
                }
            }
        }
        // From out of sight behind the horizon, or from the countryside well in
        // front of it (never on the line itself, which it would follow).
        let v_src = if self.rng.chance(0.5) { self.rng.range_f32(-0.40, -0.25) } else { self.rng.range_f32(0.32, 0.45) };
        let src = fr.tile(-s * 0.95, v_src);
        self.main_src = Some(src);
        self.mark_side_outlet(s, 0.3, 1.6);
        for _ in 1..self.r.water.rivers {
            self.trib_src.push(fr.tile(s * 0.4, -0.35));
        }
    }

    /// Features standing on dry land: a lone butte, a crater lake's cone, a
    /// hot spring.
    fn place_dry_features(&mut self) {
        let side: f32 = if hash2(1, 2, self.seed ^ 0xFEA7) > 0.5 { 1.0 } else { -1.0 };
        if self.r.has(Feature::LoneButte) {
            // On the countryside side, on dry land.
            let (cx, cy) = self.dry_spot(side * 0.80, 0.55);
            let base = self.verts[self.vi(cx, cy)].max(2.0);
            let top = base + 7.0;
            for y in (cy - 7).max(0)..=(cy + 7).min(self.vh - 1) {
                for x in (cx - 7).max(0)..=(cx + 7).min(self.vw - 1) {
                    let d = ((x - cx) as f32).hypot((y - cy) as f32);
                    let wob = (hash2(x, y, self.seed ^ 0xB077) - 0.5) * 0.5;
                    let e = if d <= 2.3 + wob {
                        top
                    } else if d <= 4.6 + wob {
                        // The talus skirt under the caprock.
                        base + 2.0 + (4.6 - d) * 0.8
                    } else {
                        continue;
                    };
                    let i = self.vi(x, y);
                    if e > self.verts[i] {
                        self.verts[i] = e.round();
                        self.hard[i] = true;
                    }
                }
            }
            self.features.push((Feature::LoneButte, cx, cy));
        }
        if self.r.has(Feature::CraterLake) {
            let (cx, cy) = self.dry_spot(-side * 0.82, 0.50);
            let base = self.verts[self.vi(cx, cy)].max(2.0);
            // A cinder cone: slopes ~30-35 deg (about two levels a tile at this
            // scale), a crater 2.5 tiles across holding a lake.
            let top = (base + 8.0).min(MAX_LEVEL as f32 - 1.0);
            let lake_lvl = (top - 2.0) as u8;
            for y in (cy - 8).max(0)..=(cy + 8).min(self.vh - 1) {
                for x in (cx - 8).max(0)..=(cx + 8).min(self.vw - 1) {
                    let d = ((x - cx) as f32).hypot((y - cy) as f32);
                    let e = if d < 2.0 { lake_lvl as f32 } else if d < 3.0 { top } else { top - (d - 3.0) * 1.6 };
                    let i = self.vi(x, y);
                    if d < 2.0 || e > self.verts[i] {
                        self.verts[i] = e.round();
                        self.hard[i] = true;
                    }
                }
            }
            for y in cy - 2..cy + 2 {
                for x in cx - 2..cx + 2 {
                    let d = ((x as f32 + 0.5 - cx as f32)).hypot(y as f32 + 0.5 - cy as f32);
                    if d < 1.7 && self.in_map(x, y) {
                        let i = self.ti(x, y);
                        self.surface_of[i] = lake_lvl;
                        self.class_of[i] = WaterKind::Lake.code();
                    }
                }
            }
            self.ponds.push(Lake { centre: (cx, cy), level: lake_lvl, tiles: 9 });
            self.features.push((Feature::CraterLake, cx, cy));
        }
        if self.r.has(Feature::HotSpring) {
            let (cx, cy) = self.dry_spot(side * 0.7, 0.7);
            let lvl = self.verts[self.vi(cx, cy)].round().max(1.0) as u8;
            for (x, y) in [(cx, cy), (cx + 1, cy), (cx, cy + 1)] {
                if self.in_map(x, y) {
                    let i = self.ti(x, y);
                    self.surface_of[i] = lvl;
                    self.class_of[i] = WaterKind::Pond.code();
                    for (vx, vy) in [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)] {
                        let j = self.vi(vx, vy);
                        self.verts[j] = lvl as f32;
                        self.hard[j] = true;
                    }
                }
            }
            self.ponds.push(Lake { centre: (cx, cy), level: lvl, tiles: 3 });
            self.features.push((Feature::HotSpring, cx, cy));
        }
    }

    /// A dry tile near frame point `(u, v)`, off the city's ground, not in water.
    fn dry_spot(&self, u: f32, v: f32) -> (i32, i32) {
        let (x0, y0) = self.fr.tile(u, v);
        for r in 0i32..20 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let (x, y) = (x0 + dx, y0 + dy);
                    if x < 9 || y < 9 || x >= self.w - 9 || y >= self.h - 9 {
                        continue;
                    }
                    let mut wet = false;
                    for yy in y - 5..=y + 5 {
                        for xx in x - 5..=x + 5 {
                            if self.surface_of[self.ti(xx, yy)] > 0 {
                                wet = true;
                            }
                        }
                    }
                    let (uu, vv) = self.fr.uv(x as f32, y as f32);
                    if !wet && self.fr.city(uu, vv) < 0.2 {
                        return (x, y);
                    }
                }
            }
        }
        (x0, y0)
    }

    // ---------------------------------------------------------------------
    // Hydrology
    // ---------------------------------------------------------------------

    /// Tile heights for routing: the mean of the corners, plus a little noise
    /// so flat ground does not route in ruler-straight lines.
    fn tile_heights(&self) -> Vec<f32> {
        let mut th = vec![0.0f32; (self.w * self.h) as usize];
        for y in 0..self.h {
            for x in 0..self.w {
                let m = (self.verts[self.vi(x, y)]
                    + self.verts[self.vi(x + 1, y)]
                    + self.verts[self.vi(x + 1, y + 1)]
                    + self.verts[self.vi(x, y + 1)])
                    * 0.25;
                // A terraced tile is flat at its own level: its corners are
                // shared with the wall above it, and their mean would make a
                // one-tile ledge by a cliff look half way up it.
                let t = self.terr[self.ti(x, y)];
                let m = if t > 0 { t as f32 } else { m };
                // Fine noise plus a broad swell, so flat ground does not route
                // in rows and diagonals (Round 2: ruler-line rivers).
                let n = fbm(x as f32 / 5.0, y as f32 / 5.0, self.seed ^ 0x4859_4452, 2)
                    + 1.4 * fbm(x as f32 / 17.0, y as f32 / 17.0, self.seed ^ 0x4859_4453, 2);
                // Keep rivers off the strip either side of the horizon (it is
                // half masked, B42b): a river that runs along it shows as blue
                // dashes wherever it wanders in front of the land line (Round 2,
                // desert 012). The band costs most right on the line and nothing
                // well behind it, so a river either runs clearly in front of the
                // horizon or out of sight behind it, and crosses the line once.
                let (u, v) = self.fr.uv(x as f32, y as f32);
                // The land line also makes the back low (everything there is
                // capped to level 3), so water drains toward it: the band has to
                // outweigh that pull (8 levels), or a river leaving a pass runs
                // back to the strip and along it.
                let band = ss(-0.34, -0.10, v) * (1.0 - ss(0.12, 0.30, v)) * (1.0 - ss(1.05, 1.25, u.abs()));
                let back = if self.r.landform == Landform::Canyon { 0.0 } else { 8.0 * band };
                // And off the sides of the screen: a river leaving a pass at the
                // frame's edge ran down outside it and was never seen (Round 2).
                let off_side = 8.0 * ss(1.0, 1.12, u.abs()) * ss(-0.1, 0.1, v) * (1.0 - ss(1.2, 1.5, v));
                let back = back + off_side;
                // A canyon floor: the river keeps to its flat by the far wall and
                // leaves the city's floor to the city.
                let floor = match &self.canyon {
                    Some(cp) if cp.on_floor && self.terr[self.ti(x, y)] == cp.floor_level as u8 => 2.5,
                    _ => 0.0,
                };
                th[self.ti(x, y)] = m + 0.45 * n + back + floor;
            }
        }
        th
    }

    /// Route every river, decide widths from flow accumulation and water
    /// levels that never rise downstream.
    fn hydrology(&mut self) -> (Course, Vec<Course>, Vec<Course>) {
        let (w, h) = (self.w, self.h);
        let th = self.tile_heights();
        // Never route a river through the sea's middle or a crater lake.
        let mut start = vec![f32::INFINITY; (w * h) as usize];
        let mut any = false;
        for i in 0..start.len() {
            if self.main_out[i] {
                start[i] = th[i].min(self.surface_of[i].max(1) as f32);
                any = true;
            }
        }
        if !any {
            // Fallback: the front edges.
            self.mark_bottom_outlet();
            for i in 0..start.len() {
                if self.main_out[i] {
                    start[i] = th[i];
                }
            }
        }
        let blocked: Vec<bool> = (0..start.len())
            .map(|i| self.surface_of[i] > 0 && !self.main_out[i] && self.class_of[i] != WaterKind::River.code())
            .collect();
        let fl = flood(&th, w, h, &start, &blocked);
        let src = self.main_src.unwrap_or_else(|| self.fr.tile(0.0, 0.0));
        let src = nearest_routed(&fl, src, w, h);
        let mut path = follow(&fl, src, w);
        // The canyon floor's river has a known course: along the foot of the
        // far wall and down the bend's wall to the exit. Routed, it can cross
        // the floor in a straight row and column where the flood treats ground
        // as one level (desert 003), so it is laid along the wall instead.
        if let Some(cp) = self.canyon.clone().filter(|c| c.on_floor) {
            let mut laid: Vec<(i32, i32)> = Vec::new();
            for k in 0..cp.pts.len() {
                let (nx, ny) = cp.far_normal(k);
                let (ax, ay) = cp.pts[k];
                let off = cp.floor - 0.9;
                let t = ((ax + nx * off).round() as i32, (ay + ny * off).round() as i32);
                if !self.in_map(t.0, t.1) {
                    continue;
                }
                match laid.last().copied() {
                    Some(prev) if prev == t => {}
                    Some(prev) => {
                        for step in walk_to(prev, t, w, h).into_iter().skip(1) {
                            laid.push(step);
                        }
                    }
                    None => laid.push(t),
                }
            }
            laid.dedup();
            if laid.len() > 20 {
                path = laid;
            }
        }
        self.trim_behind_horizon(&mut path);
        // Waterfall (not in canyons, which hang a side canyon instead): a hard
        // ledge across the valley upstream of a point outside the city.
        if self.r.has(Feature::Waterfall) && self.r.landform != Landform::Canyon {
            self.ledge(&path);
        }
        // Flow accumulation on the routed tree: every tile drains one unit.
        let acc = accumulate(&fl, w, h);
        let acc_max = path.iter().map(|&(x, y)| acc[self.ti(x, y)]).fold(1.0f32, f32::max);

        // Tributaries: each routed to the main river's tiles.
        let mut tribs: Vec<Course> = Vec::new();
        let mut joins: Vec<usize> = Vec::new();
        for &ts in &self.trib_src.clone() {
            let mut st = vec![f32::INFINITY; (w * h) as usize];
            // Bias the join downstream: later main tiles start a hair lower.
            for (k, &(x, y)) in path.iter().enumerate() {
                st[self.ti(x, y)] = th[self.ti(x, y)].min(20.0) - k as f32 * 1e-3;
            }
            let tfl = flood(&th, w, h, &st, &blocked);
            let ts = nearest_routed(&tfl, ts, w, h);
            let mut tp = follow(&tfl, ts, w);
            self.trim_behind_horizon(&mut tp);
            if tp.len() < 6 {
                continue;
            }
            let join = *tp.last().unwrap();
            let jk = path.iter().position(|&p| p == join).unwrap_or(path.len() / 2);
            joins.push(jk);
            let tacc = accumulate(&tfl, w, h);
            let tmax = tp.iter().map(|&(x, y)| tacc[self.ti(x, y)]).fold(1.0f32, f32::max);
            // A meandering land meanders its tributaries too, more gently.
            let line = self.shape_line(&tp, 0.6, self.r.water.style == RiverStyle::Meandering && self.r.landform != Landform::Canyon);
            // Levels never rise downstream; where it meets the main river the
            // downhill pass after carving settles the two to one level.
            tribs.push(self.course(line, &tacc, tmax, 0.62, WaterKind::River));
        }

        // The main river's line, its lake, its widths and levels.
        let meander = self.r.water.style == RiverStyle::Meandering && self.r.landform != Landform::Canyon;
        let mut line = self.shape_line(&path, 1.2, meander);
        // Widen below each join.
        let mut main = self.course_with_joins(&mut line, &acc, acc_max, &path, &joins);
        if self.r.water.lake && self.lake.is_none() {
            self.river_lake(&mut main);
        }
        // The meanders moved the main channel off the tiles the tributaries
        // were routed to: carry each one on to the nearest point of the final
        // line, so none ends short of the river it feeds.
        for t in tribs.iter_mut() {
            let end = *t.line.last().unwrap();
            let (k, _) = main
                .line
                .iter()
                .enumerate()
                .map(|(k, p)| (k, (p.0 - end.0).hypot(p.1 - end.1)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                .unwrap();
            let to = main.line[k];
            let d = (to.0 - end.0).hypot(to.1 - end.1);
            let steps = d.ceil() as usize;
            let s_end = *t.surface.last().unwrap();
            let hw = *t.halfw.last().unwrap();
            for j in 1..=steps {
                let f = j as f32 / steps as f32;
                t.line.push((end.0 + (to.0 - end.0) * f, end.1 + (to.1 - end.1) * f));
                t.surface.push(s_end.min(main.surface[k]).max(1));
                t.halfw.push(hw);
            }
        }
        // Delta distributaries from the apex to each mouth.
        let mut dist: Vec<Course> = Vec::new();
        if self.r.landform == Landform::Delta && !self.delta_targets.is_empty() {
            let n = main.line.len();
            let apex_k = n.saturating_sub(18).max(n * 2 / 3).min(n - 1);
            let apex = main.line[apex_k];
            let apex_lvl = main.surface[apex_k];
            let apex_hw = main.halfw[apex_k];
            for &tg in &self.delta_targets.clone() {
                let a = (apex.0.round() as i32, apex.1.round() as i32);
                path = walk_to(a, tg, w, h);
                if path.len() < 3 {
                    continue;
                }
                // Distributaries wander a little too (both ends stay put).
                let bl = self.shape_line(&path, 0.45, true);
                let nb = bl.len().max(2);
                let surface: Vec<u8> = (0..nb)
                    .map(|k| {
                        let t = k as f32 / (nb - 1) as f32;
                        if t < 0.5 { apex_lvl } else { apex_lvl.min(self.sea_level).max(1) }
                    })
                    .collect();
                let halfw: Vec<f32> = (0..nb).map(|k| (apex_hw * 0.62 - k as f32 * 0.01).max(0.65)).collect();
                dist.push(Course { line: bl, halfw, surface, class: WaterKind::River });
            }
            // The river ends at the apex: below it the distributaries carry the
            // water (the old channel to the mouth would end on the new lobe).
            if !dist.is_empty() {
                main.line.truncate(apex_k + 1);
                main.halfw.truncate(apex_k + 1);
                main.surface.truncate(apex_k + 1);
                // A tributary that joined below the apex now ends on the new
                // lobe: carry it on to the nearest water that is left.
                for t in tribs.iter_mut() {
                    let end = *t.line.last().unwrap();
                    let targets = main.line.iter().chain(dist.iter().flat_map(|d| d.line.iter()));
                    let (to, d) = targets
                        .map(|p| (*p, (p.0 - end.0).hypot(p.1 - end.1)))
                        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                        .unwrap();
                    if d > 1.0 {
                        let steps = d.ceil() as usize;
                        let s_end = *t.surface.last().unwrap();
                        let hw = *t.halfw.last().unwrap();
                        for j in 1..=steps {
                            let f = j as f32 / steps as f32;
                            t.line.push((end.0 + (to.0 - end.0) * f, end.1 + (to.1 - end.1) * f));
                            t.surface.push(s_end.min(apex_lvl).max(1));
                            t.halfw.push(hw);
                        }
                    }
                }
            }
            // Sandbars just beyond the mouths.
            for &(tx, ty) in &self.delta_targets.clone() {
                let o = self.ocean.clone();
                let dir = o.map(|o| o.side as i32).unwrap_or(1);
                let (bx, by) = (tx + 2 * dir, ty - 2 * dir);
                for (x, y) in [(bx, by), (bx + 1, by)] {
                    if self.in_map(x, y) && self.surface_of[self.ti(x, y)] > 0 {
                        let i = self.ti(x, y);
                        self.surface_of[i] = 0;
                        self.class_of[i] = 0;
                        self.beach_of[i] = true;
                        for (vx, vy) in [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)] {
                            let j = self.vi(vx, vy);
                            self.verts[j] = (self.sea_level + 1) as f32;
                        }
                    }
                }
            }
        }
        (main, tribs, dist)
    }

    /// Round 2 (desert 012): a river that dips behind the horizon and comes
    /// back draws as blue dashes along the back (only the bits in front of the
    /// land line show, B42b). Where a routed path does that, the river starts
    /// where it last comes into view: it rises out of sight, in the distance.
    fn trim_behind_horizon(&self, path: &mut Vec<(i32, i32)>) {
        let fr = self.fr;
        let state: Vec<u8> = path
            .iter()
            .map(|&(x, y)| {
                let (u, v) = fr.uv(x as f32 + 0.5, y as f32 + 0.5);
                let v_vis = fr.v_hidden(self.ground_level(x, y) as f32);
                if u.abs() > 1.0 || v > 1.0 {
                    1
                } else if v < v_vis {
                    2
                } else {
                    0
                }
            })
            .collect();
        let mut cut = None;
        let mut seen_visible = false;
        let mut k = 0;
        while k < state.len() {
            if state[k] == 2 {
                let a = k;
                while k < state.len() && state[k] == 2 {
                    k += 1;
                }
                // A gap behind the horizon with the river on screen both sides,
                // or a short visible stub before it.
                if k < state.len() && state[k] == 0 && (seen_visible || a == 0) && k - a > 2 {
                    cut = Some(k);
                }
                continue;
            }
            if state[k] == 0 {
                seen_visible = true;
            }
            k += 1;
        }
        if let Some(c) = cut {
            let c = c.saturating_sub(1);
            if path.len() - c >= 10 {
                path.drain(..c);
            }
        }
    }

    /// The ground level (lowest corner) under tile `(x, y)`.
    fn ground_level(&self, x: i32, y: i32) -> u8 {
        let c = [
            self.verts[self.vi(x, y)],
            self.verts[self.vi(x + 1, y)],
            self.verts[self.vi(x + 1, y + 1)],
            self.verts[self.vi(x, y + 1)],
        ];
        c.iter().cloned().fold(f32::MAX, f32::min).round().clamp(1.0, MAX_LEVEL as f32) as u8
    }

    /// A routed tile path as a smooth centre line; meanders laid along it
    /// (wavelength ~11x the channel width, Leopold & Wolman).
    fn shape_line(&self, path: &[(i32, i32)], halfw: f32, meander: bool) -> Vec<(f32, f32)> {
        let sm = smooth_path(path);
        let line = resample(&sm, 1.0);
        if !meander || line.len() < 30 {
            return line;
        }
        let lam = 11.0 * 2.0 * halfw * 1.4;
        let amp = 0.22 * lam;
        let ph0 = hash2(path.len() as i32, 7, self.seed ^ 0x4D45_414E) * TAU;
        let n = line.len();
        let mut out = Vec::with_capacity(n);
        for k in 0..n {
            let a = line[k.saturating_sub(2)];
            let b = line[(k + 2).min(n - 1)];
            let (tx, ty) = (b.0 - a.0, b.1 - a.1);
            let l = tx.hypot(ty).max(1e-3);
            let (nx, ny) = (-ty / l, tx / l);
            let taper = ss(0.0, 10.0, k as f32) * ss(0.0, 10.0, (n - 1 - k) as f32);
            // Keep the loops off the city's middle so the town keeps its ground.
            let (u, v) = self.fr.uv(line[k].0, line[k].1);
            // ...and straight where it crosses the horizon, so it crosses once.
            let calm = (1.0 - 0.6 * self.fr.city(u, v)) * ss(0.03, 0.16, v.abs());
            let off = amp * (k as f32 * TAU / lam + ph0).sin() * taper * calm;
            out.push((line[k].0 + nx * off, line[k].1 + ny * off));
        }
        resample(&out, 1.0)
    }

    /// Widths from flow accumulation, levels from the ground (never rising).
    fn course(&self, line: Vec<(f32, f32)>, acc: &[f32], acc_max: f32, base: f32, class: WaterKind) -> Course {
        let n = line.len();
        let mut halfw = Vec::with_capacity(n);
        let mut surface = Vec::with_capacity(n);
        let mut cur = u8::MAX;
        let braided = self.r.water.style == RiverStyle::Braided;
        for k in 0..n {
            let (x, y) = (line[k].0.round() as i32, line[k].1.round() as i32);
            let (x, y) = (x.clamp(0, self.w - 1), y.clamp(0, self.h - 1));
            let a = (acc[self.ti(x, y)] / acc_max).clamp(0.0, 1.0);
            let mut hw = base * (0.75 + 0.75 * a.sqrt());
            if braided {
                hw *= 2.1;
            }
            halfw.push(hw);
            let g = self.ground_level(x, y);
            cur = cur.min(g).max(1);
            surface.push(cur);
        }
        // Accumulation along a resampled line can dip where it cuts a corner:
        // a river never narrows downstream.
        for k in 1..n {
            if halfw[k] < halfw[k - 1] {
                halfw[k] = halfw[k - 1];
            }
        }
        Course { line, halfw, surface, class }
    }

    fn course_with_joins(
        &self,
        line: &mut Vec<(f32, f32)>,
        acc: &[f32],
        acc_max: f32,
        path: &[(i32, i32)],
        joins: &[usize],
    ) -> Course {
        let base = match self.r.landform {
            Landform::Canyon => 1.15,
            Landform::Delta => 1.6,
            _ => 1.25,
        };
        let mut c = self.course(std::mem::take(line), acc, acc_max, base, WaterKind::River);
        // Each join widens the river below it (the line's index nearest the
        // join tile).
        for &jk in joins {
            let jt = path[jk.min(path.len() - 1)];
            let (mut best, mut bk) = (f32::MAX, 0usize);
            for (k, p) in c.line.iter().enumerate() {
                let d = (p.0 - jt.0 as f32).hypot(p.1 - jt.1 as f32);
                if d < best {
                    best = d;
                    bk = k;
                }
            }
            for k in bk..c.halfw.len() {
                c.halfw[k] += 0.3;
            }
        }
        c
    }

    /// A lake on the main river's course, outside the city, filled to its
    /// spill level (the level the river leaves it at).
    fn river_lake(&mut self, c: &mut Course) {
        let n = c.line.len();
        if n < 20 {
            return;
        }
        let mut pick = None;
        for k in (n / 4..n * 3 / 4).step_by(2) {
            let (u, v) = self.fr.uv(c.line[k].0, c.line[k].1);
            if self.fr.city(u, v) < 0.3 && self.fr.visible(c.line[k].0 as i32, c.line[k].1 as i32) {
                pick = Some(k);
                break;
            }
        }
        // Round 2 (desert 012: "near a lake" and no lake): a river that keeps
        // to the city's ground through its middle still gets its lake, at the
        // point in view that is least the city's.
        if pick.is_none() {
            pick = (6..n.saturating_sub(6))
                .step_by(2)
                .filter(|&k| self.fr.visible(c.line[k].0 as i32, c.line[k].1 as i32))
                .map(|k| {
                    let (u, v) = self.fr.uv(c.line[k].0, c.line[k].1);
                    (k, self.fr.city(u, v))
                })
                .filter(|&(_, cv)| cv < 0.9)
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                .map(|(k, _)| k);
        }
        let k = match pick {
            Some(k) => k,
            None => return,
        };
        let (cx, cy) = c.line[k];
        let r = 5.0 + 3.0 * hash2(cx as i32, cy as i32, self.seed ^ 0x1A4E);
        // Spill level: the river's level where it leaves the basin.
        let inside: Vec<usize> = (0..n).filter(|&j| (c.line[j].0 - cx).hypot(c.line[j].1 - cy) <= r).collect();
        let Some(&last) = inside.last() else { return };
        let level = c.surface[last];
        for &j in &inside {
            c.surface[j] = level;
        }
        // Anything upstream that ended below (a dip) comes up to the lake? No:
        // levels upstream are already >= the lake's by construction.
        let mut tiles = 0usize;
        let ri = r.ceil() as i32 + 1;
        for y in (cy as i32 - ri).max(0)..=(cy as i32 + ri).min(self.h - 1) {
            for x in (cx as i32 - ri).max(0)..=(cx as i32 + ri).min(self.w - 1) {
                let d = (x as f32 - cx).hypot(y as f32 - cy);
                let wob = 1.0 + 0.3 * (hash2(x, y, self.seed ^ 0x1A4F) - 0.5);
                if d > r * wob {
                    continue;
                }
                let i = self.ti(x, y);
                if self.surface_of[i] > 0 || self.ground_level(x, y) > level + 2 {
                    continue;
                }
                self.surface_of[i] = level;
                self.class_of[i] = WaterKind::Lake.code();
                tiles += 1;
            }
        }
        if tiles > 0 {
            self.lake = Some(Lake { centre: (cx as i32, cy as i32), level, tiles });
        }
    }

    /// The waterfall's ledge: a band of harder rock across the valley upstream
    /// of a point outside the city, two levels up.
    fn ledge(&mut self, path: &[(i32, i32)]) {
        let n = path.len();
        if n < 16 {
            return;
        }
        let mut k = None;
        for j in (n / 5..n * 3 / 4).rev() {
            let (x, y) = path[j];
            let (u, v) = self.fr.uv(x as f32, y as f32);
            if self.fr.city(u, v) < 0.15 && self.fr.visible(x, y) {
                k = Some(j);
                break;
            }
        }
        let Some(k) = k else { return };
        let (fx, fy) = path[k];
        let (ax, ay) = path[k.saturating_sub(3)];
        let (tx, ty) = ((fx - ax) as f32, (fy - ay) as f32);
        let l = tx.hypot(ty).max(1e-3);
        let (tx, ty) = (tx / l, ty / l);
        let base = self.ground_level(fx, fy) as f32;
        for y in (fy - 10).max(0)..=(fy + 10).min(self.vh - 1) {
            for x in (fx - 10).max(0)..=(fx + 10).min(self.vw - 1) {
                let (dx, dy) = ((x - fx) as f32, (y - fy) as f32);
                let along = dx * tx + dy * ty;
                let r = dx.hypot(dy);
                if along < 0.0 && r < 9.0 {
                    let i = self.vi(x, y);
                    let e = (self.verts[i] + 2.0).min(base.max(self.verts[i]) + 3.0);
                    self.verts[i] = self.verts[i].max(e.round());
                    self.hard[i] = true;
                }
            }
        }
        self.features.push((Feature::Waterfall, fx, fy));
    }

    /// Mark a course's water tiles (each tile takes the level of the nearest
    /// line point that covers it).
    fn carve(&mut self, c: &Course) {
        let (w, h) = (self.w, self.h);
        let mut best = vec![f32::MAX; (w * h) as usize];
        let mut lvl = vec![0u8; (w * h) as usize];
        for (k, &(px, py)) in c.line.iter().enumerate() {
            let r = c.halfw[k];
            let ri = r.ceil() as i32 + 1;
            for y in (py.round() as i32 - ri).max(0)..=(py.round() as i32 + ri).min(h - 1) {
                for x in (px.round() as i32 - ri).max(0)..=(px.round() as i32 + ri).min(w - 1) {
                    let d = (x as f32 - px).hypot(y as f32 - py);
                    let i = (y * w + x) as usize;
                    if d <= r && d < best[i] {
                        best[i] = d;
                        lvl[i] = c.surface[k];
                    }
                }
            }
        }
        let braided = self.r.water.style == RiverStyle::Braided;
        for i in 0..best.len() {
            if best[i] == f32::MAX {
                continue;
            }
            let cls = WaterKind::from_code(self.class_of[i]);
            if matches!(cls, WaterKind::Sea | WaterKind::Lake) {
                continue;
            }
            // Braided: gravel bars flush with the water between the threads.
            if braided {
                let (x, y) = ((i as i32) % w, (i as i32) / w);
                let n = fbm(x as f32 / 2.6, y as f32 / 2.6, self.seed ^ 0xB4A1, 2);
                if best[i] > 0.9 && n > 0.60 {
                    continue;
                }
            }
            self.surface_of[i] = lvl[i];
            self.class_of[i] = c.class.code();
        }
    }

    /// Features in or by the water: a river island, an oxbow lake.
    fn water_features(&mut self, main: &Course) {
        let n = main.line.len();
        if n < 20 {
            return;
        }
        if self.r.has(Feature::RiverIsland) {
            // The widest stretch past the middle: an island 2-3 tiles long
            // with water all round.
            let mut bk = n / 2;
            for k in n / 2..n.saturating_sub(6) {
                if main.halfw[k] > main.halfw[bk] {
                    bk = k;
                }
            }
            let (px, py) = main.line[bk];
            let (a, b) = (main.line[bk.saturating_sub(2)], main.line[(bk + 2).min(n - 1)]);
            let (tx, ty) = (b.0 - a.0, b.1 - a.1);
            let l = tx.hypot(ty).max(1e-3);
            let mut placed = false;
            for s in [-1.0f32, 0.0, 1.0] {
                let (cx, cy) = (px + tx / l * s, py + ty / l * s);
                let (x, y) = (cx.round() as i32, cy.round() as i32);
                if !self.in_map(x - 1, y - 1) || !self.in_map(x + 1, y + 1) {
                    continue;
                }
                let ring = (-1..=1).all(|dy| (-1..=1).all(|dx| self.class_of[self.ti(x + dx, y + dy)] == WaterKind::River.code()));
                if ring {
                    let i = self.ti(x, y);
                    self.surface_of[i] = 0;
                    self.class_of[i] = 0;
                    self.beach_of[i] = true;
                    placed = true;
                }
            }
            if !placed {
                // Too narrow: widen the stretch round the island.
                let (x, y) = (px.round() as i32, py.round() as i32);
                let lv = main.surface[bk];
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        if self.in_map(x + dx, y + dy) {
                            let i = self.ti(x + dx, y + dy);
                            if self.class_of[i] == 0 || self.class_of[i] == WaterKind::River.code() {
                                self.surface_of[i] = lv;
                                self.class_of[i] = WaterKind::River.code();
                            }
                        }
                    }
                }
                let i = self.ti(x, y);
                self.surface_of[i] = 0;
                self.class_of[i] = 0;
                self.beach_of[i] = true;
            }
            self.features.push((Feature::RiverIsland, px.round() as i32, py.round() as i32));
        }
        if self.r.has(Feature::Oxbow) {
            // A cut-off loop beside the river: a crescent of still water at the
            // river's level, off the city's ground.
            for k in (n / 5..n * 4 / 5).step_by(3) {
                let (px, py) = main.line[k];
                let (u, v) = self.fr.uv(px, py);
                if self.fr.city(u, v) > 0.25 || !self.fr.visible(px as i32, py as i32) {
                    continue;
                }
                let (a, b) = (main.line[k.saturating_sub(3)], main.line[(k + 3).min(n - 1)]);
                let (tx, ty) = (b.0 - a.0, b.1 - a.1);
                let l = tx.hypot(ty).max(1e-3);
                let (nx, ny) = (-ty / l, tx / l);
                let side = if hash2(k as i32, 3, self.seed) > 0.5 { 1.0 } else { -1.0 };
                let off = main.halfw[k] + 6.0;
                let (cx, cy) = (px + nx * off * side, py + ny * off * side);
                let lv = main.surface[k].max(1);
                let mut tiles = 0;
                let mut cells = Vec::new();
                for a in 0..24 {
                    let ang = (a as f32 / 24.0) * std::f32::consts::PI * 1.25 - 0.6;
                    let (ca, sa) = (ang.cos(), ang.sin());
                    // The arc opens toward the river.
                    let dirx = -nx * side * ca + tx / l * sa;
                    let diry = -ny * side * ca + ty / l * sa;
                    let (x, y) = ((cx + dirx * 3.8).round() as i32, (cy + diry * 3.8).round() as i32);
                    if self.in_map(x, y) && !cells.contains(&(x, y)) {
                        cells.push((x, y));
                    }
                }
                if cells.iter().any(|&(x, y)| self.surface_of[self.ti(x, y)] > 0) {
                    continue;
                }
                for &(x, y) in &cells {
                    let i = self.ti(x, y);
                    self.surface_of[i] = lv.min(self.ground_level(x, y));
                    self.class_of[i] = WaterKind::Pond.code();
                    tiles += 1;
                }
                self.ponds.push(Lake { centre: (cx as i32, cy as i32), level: lv, tiles });
                self.features.push((Feature::Oxbow, cx.round() as i32, cy.round() as i32));
                break;
            }
        }
        if self.r.has(Feature::Gorge) {
            // A stretch of the main river cut a couple of levels into the
            // ground with rock walls, where the land stands high.
            let mut kbest = None;
            let mut hbest = 0u8;
            for k in (4..n.saturating_sub(4)).step_by(2) {
                let (x, y) = (main.line[k].0.round() as i32, main.line[k].1.round() as i32);
                let (u, v) = self.fr.uv(x as f32, y as f32);
                if self.fr.city(u, v) > 0.2 {
                    continue;
                }
                let g = self.ground_level(x.clamp(0, self.w - 1), y.clamp(0, self.h - 1));
                let hb = g.saturating_sub(main.surface[k]);
                if hb > hbest {
                    hbest = hb;
                    kbest = Some(k);
                }
            }
            if let Some(k0) = kbest {
                for k in k0.saturating_sub(8)..(k0 + 8).min(n) {
                    let (px, py) = main.line[k];
                    let lv = main.surface[k] as f32;
                    for y in (py as i32 - 3).max(0)..=(py as i32 + 3).min(self.vh - 1) {
                        for x in (px as i32 - 3).max(0)..=(px as i32 + 3).min(self.vw - 1) {
                            let d = (x as f32 - px).hypot(y as f32 - py);
                            let j = self.vi(x, y);
                            if d < 2.6 {
                                self.verts[j] = self.verts[j].min(lv + 1.0);
                            } else if d < 3.6 {
                                self.verts[j] = self.verts[j].max(lv + 4.0);
                            }
                        }
                    }
                }
                let (x, y) = main.line[k0];
                self.features.push((Feature::Gorge, x.round() as i32, y.round() as i32));
            }
        }
    }

    /// The river's record for the sim and the renderer: the tile path (4-way
    /// connected) with a level per tile, the current, the entry and exit.
    fn record(&self, c: &Course, with_flow: bool) -> River {
        let (w, h) = (self.w, self.h);
        let mut path: Vec<(i32, i32)> = Vec::new();
        let mut surface: Vec<u8> = Vec::new();
        let push = |path: &mut Vec<(i32, i32)>, surface: &mut Vec<u8>, t: (i32, i32), s: u8| {
            if path.last() == Some(&t) {
                return;
            }
            if let Some(&(lx, ly)) = path.last() {
                if (t.0 - lx).abs() + (t.1 - ly).abs() > 1 {
                    let mid = (t.0, ly);
                    path.push(mid);
                    surface.push(s);
                }
            }
            path.push(t);
            surface.push(s);
        };
        let n = c.line.len();
        for k in 0..n {
            let a = c.line[k];
            let b = c.line[(k + 1).min(n - 1)];
            let s = c.surface[k].min(c.surface[(k + 1).min(n - 1)]);
            for j in 0..4 {
                let t = j as f32 / 4.0;
                let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                let tile = (x.round().clamp(0.0, (w - 1) as f32) as i32, y.round().clamp(0.0, (h - 1) as f32) as i32);
                push(&mut path, &mut surface, tile, s);
            }
        }
        if path.is_empty() {
            path.push((w / 2, h / 2));
            surface.push(1);
        }
        let edge_of = |(x, y): (i32, i32)| -> Edge {
            let d = [(x, Edge::Left), (w - 1 - x, Edge::Right), (y, Edge::Top), (h - 1 - y, Edge::Bottom)];
            d.iter().min_by_key(|e| e.0).unwrap().1
        };
        let line_f: Vec<(f32, f32)> = c.line.clone();
        let flow = if with_flow { river_flow_grid(w, h, &line_f, &line_f, &c.halfw) } else { Vec::new() };
        River {
            flow,
            entry: path[0],
            exit: *path.last().unwrap(),
            entry_edge: edge_of(path[0]),
            exit_edge: edge_of(*path.last().unwrap()),
            width: c.halfw.first().copied().unwrap_or(1.0) * 2.0,
            path,
            surface,
        }
    }
}

/// Terraced ground (canyon steps): the top of every step that drops two or
/// more levels is bare rock, so its face draws in the land's cliff rock with
/// strata (`draw_face`), and the ground at the foot of a tall wall is talus.
fn rock_the_steps(map: &mut TileMap, terr: &[u8]) {
    let (w, h) = (map.w, map.h);
    let mut set: Vec<(i32, i32, Kind)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if terr[(y * w + x) as usize] == 0 {
                continue;
            }
            let t = map.at(x, y);
            if t.is_water() {
                continue;
            }
            let me = t.max_level() as i32;
            let mut drop = 0;
            let mut under = 0;
            for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                if !map.in_bounds(x + dx, y + dy) {
                    continue;
                }
                let n = map.at(x + dx, y + dy).max_level() as i32;
                drop = drop.max(me - n);
                under = under.max(n - me);
            }
            // A ledge between two faces is rock too, so a wall reads as one
            // banded mass and not as alternating sand and rock stripes.
            if drop >= 2 || (drop >= 1 && under >= 1) || (under >= 2 && me > 2 && drop >= 0 && under < 4 && me < 17) {
                set.push((x, y, Kind::Rock));
            } else if under >= 4 {
                set.push((x, y, Kind::Scree));
            }
        }
    }
    for (x, y, k) in set {
        map.with_tile_mut(x, y, |t| {
            t.kind = k;
            t.prop = Prop::None;
        });
    }
}

/// The landform's own tree cover over the land's (stage 1: enough to let the
/// ground read; the look stage tunes it per the art bible). A canyon is a dry
/// tableland with bare walls, a delta open wetland, a plain open fields, a
/// mountain thins to bare rock above the foothills.
fn thin_cover(map: &mut TileMap, hard: &[bool], r: &WorldRecipe) {
    let vw = map.w + 1;
    for y in 0..map.h {
        for x in 0..map.w {
            let t = map.at(x, y);
            if !matches!(t.prop, Prop::Tree { .. }) {
                continue;
            }
            let on_hard = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)].iter().any(|&(vx, vy)| hard[idx(vw, vx, vy)]);
            let hi = t.max_level();
            let keep = match r.landform {
                Landform::Canyon => {
                    if on_hard { 0.0 } else { 0.40 }
                }
                Landform::Delta => 0.45,
                Landform::Plain => 0.55,
                Landform::Coast => {
                    if on_hard { 0.2 } else { 0.8 }
                }
                Landform::Mountains => {
                    if hi >= 10 {
                        0.0
                    } else if hi >= 7 {
                        0.25
                    } else {
                        0.85
                    }
                }
                _ => 1.0,
            };
            if keep < 1.0 && hash2(x, y, map.seed ^ 0x7417_C0FE) >= keep {
                map.with_tile_mut(x, y, |t| t.prop = Prop::None);
            }
        }
    }
}

/// Make every river's water run downhill tile by tile: walk each path and lower
/// any river tile that stands above the running minimum (a tile another river
/// set higher where they meet). Lakes and the sea are flat and stay as they are.
/// Repeats until nothing changes (levels only fall, so it ends).
fn enforce_downhill(rivers: &mut [River], surface_of: &mut [u8], class_of: &[u8], w: i32, _h: i32) {
    for _ in 0..8 {
        let mut changed = false;
        for r in rivers.iter_mut() {
            let mut run = u8::MAX;
            for (k, &(x, y)) in r.path.iter().enumerate() {
                let i = (y * w + x) as usize;
                let lvl = surface_of[i];
                if lvl == 0 {
                    // A dry tile on the line (an island, a bar): keep the record's level.
                    run = run.min(r.surface[k]);
                    r.surface[k] = run;
                    continue;
                }
                let cls = WaterKind::from_code(class_of[i]);
                if lvl > run && cls == WaterKind::River {
                    surface_of[i] = run;
                    changed = true;
                }
                run = run.min(surface_of[i]);
                r.surface[k] = run;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Priority flood (Barnes, Lehman & Mulla 2014): from the outlet tiles (finite
/// `start`), each tile's receiver is the neighbour it drains to, along a route
/// whose filled height never rises toward the outlet.
pub(crate) struct Flood {
    pub receiver: Vec<i32>,
    #[allow(dead_code)]
    pub filled: Vec<f32>,
    pub order: Vec<u32>,
}

fn flood(th: &[f32], w: i32, h: i32, start: &[f32], blocked: &[bool]) -> Flood {
    let n = (w * h) as usize;
    let mut receiver = vec![-2i32; n];
    let mut filled = vec![f32::INFINITY; n];
    let mut order = Vec::with_capacity(n);
    let mut heap: BinaryHeap<Reverse<(u32, u32, u32)>> = BinaryHeap::new();
    let key = |f: f32| -> u32 { (f.max(0.0) * 4096.0) as u32 };
    let mut seq = 0u32;
    for i in 0..n {
        if start[i].is_finite() {
            filled[i] = start[i];
            receiver[i] = -1;
            heap.push(Reverse((key(start[i]), seq, i as u32)));
            seq += 1;
        }
    }
    while let Some(Reverse((_, _, c))) = heap.pop() {
        let c = c as usize;
        order.push(c as u32);
        let (cx, cy) = ((c as i32) % w, (c as i32) / w);
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (cx + dx, cy + dy);
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let ni = (ny * w + nx) as usize;
            if receiver[ni] != -2 || blocked[ni] {
                continue;
            }
            filled[ni] = th[ni].max(filled[c] + 1e-3);
            receiver[ni] = c as i32;
            heap.push(Reverse((key(filled[ni]), seq, ni as u32)));
            seq += 1;
        }
    }
    Flood { receiver, filled, order }
}

/// The routed tile nearest `p` (a source inside blocked water moves out of it).
fn nearest_routed(f: &Flood, p: (i32, i32), w: i32, h: i32) -> (i32, i32) {
    let ok = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && f.receiver[(y * w + x) as usize] >= 0;
    if ok(p.0, p.1) {
        return p;
    }
    for r in 1..40 {
        for dy in -r..=r {
            for dx in -r..=r {
                if (dx as i32).abs() == r || (dy as i32).abs() == r {
                    if ok(p.0 + dx, p.1 + dy) {
                        return (p.0 + dx, p.1 + dy);
                    }
                }
            }
        }
    }
    p
}

/// Follow the receivers from `src` to its outlet.
fn follow(f: &Flood, src: (i32, i32), w: i32) -> Vec<(i32, i32)> {
    let mut out = vec![src];
    let mut i = (src.1 * w + src.0) as usize;
    let mut guard = 0;
    while f.receiver[i] >= 0 && guard < 100_000 {
        i = f.receiver[i] as usize;
        out.push(((i as i32) % w, (i as i32) / w));
        guard += 1;
    }
    out
}

/// Flow accumulation: every routed tile drains one unit into its receiver.
fn accumulate(f: &Flood, w: i32, h: i32) -> Vec<f32> {
    let mut acc = vec![1.0f32; (w * h) as usize];
    for &c in f.order.iter().rev() {
        let r = f.receiver[c as usize];
        if r >= 0 {
            acc[r as usize] += acc[c as usize];
        }
    }
    acc
}

/// A plain 4-way walk from `a` to `b` (the delta's distributaries run over flat
/// new land where a flood has nothing to choose between).
fn walk_to(a: (i32, i32), b: (i32, i32), w: i32, h: i32) -> Vec<(i32, i32)> {
    let mut out = vec![a];
    let mut cur = a;
    let mut guard = 0;
    while cur != b && guard < 4 * (w + h) {
        guard += 1;
        let (dx, dy) = (b.0 - cur.0, b.1 - cur.1);
        cur = if dx.abs() >= dy.abs() { (cur.0 + dx.signum(), cur.1) } else { (cur.0, cur.1 + dy.signum()) };
        cur = (cur.0.clamp(0, w - 1), cur.1.clamp(0, h - 1));
        out.push(cur);
    }
    out
}

/// Points along a polyline every `step` tiles.
fn resample(line: &[(f32, f32)], step: f32) -> Vec<(f32, f32)> {
    if line.len() < 2 {
        return line.to_vec();
    }
    let mut out = vec![line[0]];
    let mut carry = 0.0f32;
    for seg in line.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let l = (b.0 - a.0).hypot(b.1 - a.1);
        if l < 1e-6 {
            continue;
        }
        let mut t = step - carry;
        while t <= l {
            out.push((a.0 + (b.0 - a.0) * t / l, a.1 + (b.1 - a.1) * t / l));
            t += step;
        }
        carry = l - (t - step);
    }
    let last = *line.last().unwrap();
    if out.last().map(|p| (p.0 - last.0).hypot(p.1 - last.1) > 0.3).unwrap_or(true) {
        out.push(last);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{Landform, WorldRecipe};
    use crate::terrain_gen::{generate_checked, MIX_LAND};

    /// The product view's map side at 7040x1440 (`world_for_viewport` at the
    /// real scale).
    const N: i32 = 162;

    fn world(seed: u64, land: Biome, lf: Landform) -> TileMap {
        let mut r = WorldRecipe::roll(seed, Some(land));
        r.landform = lf;
        if lf == Landform::Coast && r.water.coast == 0 {
            r.water.coast = 1;
        }
        if lf == Landform::Delta && r.water.coast == 0 {
            r.water.lake = true;
        }
        try_generate_recipe(seed, N, N, &r, true).unwrap()
    }

    fn still(m: &TileMap, x: i32, y: i32) -> bool {
        m.in_bounds(x, y)
            && matches!(WaterKind::from_code(m.water_class[(y * m.w + x) as usize]), WaterKind::Sea | WaterKind::Lake)
    }

    fn rivers(m: &TileMap) -> Vec<&River> {
        m.river.iter().chain(m.tributaries.iter()).collect()
    }

    /// B223 acceptance: 0 uphill river tiles, 0 dead ends inside the map, and a
    /// delta's mouths only in still water.
    #[test]
    fn rivers_run_downhill_and_end_somewhere() {
        let mut checked = 0;
        for land in [Biome::Temperate, Biome::Desert, Biome::Tundra] {
            for lf in Landform::BUILT {
                for seed in [1u64, 2, 3, 5, 8] {
                    let m = world(seed, land, lf);
                    let rs = rivers(&m);
                    for (ri, r) in rs.iter().enumerate() {
                        // Uphill: the record and the tiles themselves.
                        let mut prev = u8::MAX;
                        let mut prev_tile = u8::MAX;
                        for (k, &(x, y)) in r.path.iter().enumerate() {
                            assert!(r.surface[k] <= prev, "{lf:?} {land:?} {seed} river {ri} rises at {k}");
                            prev = r.surface[k];
                            let t = m.at(x, y);
                            if t.is_water() && WaterKind::from_code(m.water_class[(y * m.w + x) as usize]) == WaterKind::River {
                                let lv = t.corner[0];
                                assert!(
                                    lv <= prev_tile,
                                    "{lf:?} {land:?} {seed} river {ri}: tile ({x},{y}) at {lv} after {prev_tile}"
                                );
                                prev_tile = lv;
                            }
                        }
                        // Dead ends: the last tile is at the map edge, in or beside
                        // still water, or on another river.
                        let (ex, ey) = *r.path.last().unwrap();
                        let at_edge = ex <= 0 || ey <= 0 || ex >= m.w - 1 || ey >= m.h - 1;
                        let near_still = (-1..=1).any(|dy| (-1..=1).any(|dx| still(&m, ex + dx, ey + dy)));
                        let on_other = rs.iter().enumerate().any(|(oj, o)| oj != ri && o.path.contains(&(ex, ey)))
                            || (-1..=1).any(|dy| {
                                (-1..=1).any(|dx| {
                                    rs.iter().enumerate().any(|(oj, o)| oj != ri && o.path.contains(&(ex + dx, ey + dy)))
                                })
                            });
                        assert!(at_edge || near_still || on_other, "{lf:?} {land:?} {seed} river {ri} ends at ({ex},{ey})");
                        checked += 1;
                    }
                    if lf == Landform::Delta {
                        // Every distributary ends in the sea or the lake.
                        let mut mouths = 0;
                        for r in &m.tributaries {
                            let (ex, ey) = *r.path.last().unwrap();
                            if (-1..=1).any(|dy| (-1..=1).any(|dx| still(&m, ex + dx, ey + dy))) {
                                mouths += 1;
                            }
                        }
                        assert!(mouths >= 2, "{land:?} {seed}: a delta with {mouths} mouths in still water");
                        assert!(m.ocean.is_some() || m.lake.is_some());
                    }
                }
            }
        }
        assert!(checked > 60);
    }

    /// Round 2 (desert 012): a river is one piece on screen. Walking each river,
    /// its tiles are on screen when inside the frame's sides and in front of the
    /// land line for their water level (B42b). A river may come out from behind
    /// the horizon (or go behind it) once; it may not dip behind it and come back
    /// (that draws as blue dashes along the back), and no piece it shows is a
    /// stub of a few tiles.
    fn horizon_breaks(m: &TileMap, r: &River) -> Result<(), String> {
        let fr = Frame::of(m.w, m.h);
        // 0 on screen, 1 hidden off a side or below the screen, 2 hidden behind the horizon.
        let state: Vec<u8> = r
            .path
            .iter()
            .enumerate()
            .map(|(k, &(x, y))| {
                let (u, v) = fr.uv(x as f32 + 0.5, y as f32 + 0.5);
                let v_vis = fr.v_hidden(r.surface[k] as f32);
                if u.abs() > 1.0 || v > 1.0 {
                    1
                } else if v < v_vis {
                    2
                } else {
                    0
                }
            })
            .collect();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut k = 0;
        while k < state.len() {
            if state[k] == 0 {
                let a = k;
                while k < state.len() && state[k] == 0 {
                    k += 1;
                }
                runs.push((a, k));
            } else {
                k += 1;
            }
        }
        for w in runs.windows(2) {
            let gap = &state[w[0].1..w[1].0];
            // A dip of a tile or two is a few pixels of a wide channel, not a break.
            if gap.len() > 2 && gap.iter().all(|&s| s == 2) {
                return Err(format!("dips behind the horizon at {:?} and comes back at {:?}", r.path[w[0].1], r.path[w[1].0]));
            }
        }
        for &(a, b) in &runs {
            // Hidden stretches of a tile or two either side are the same pixel
            // jitter as above (a river emerging along the horizon's diagonal).
            let before = state[..a].iter().rev().take_while(|&&s| s == 2).count();
            let after = state[b..].iter().take_while(|&&s| s == 2).count();
            let (behind_before, behind_after) = (before > 2, after > 2);
            if b - a < 8 && behind_before && behind_after {
                return Err(format!("shows a {}-tile stub at {:?} between two stretches behind the horizon", b - a, r.path[a]));
            }
        }
        Ok(())
    }

    #[test]
    fn every_river_is_one_piece_on_screen() {
        let mut bad = Vec::new();
        for land in [Biome::Temperate, Biome::Desert, Biome::Tundra] {
            for seed in 1u64..=24 {
                let r = WorldRecipe::roll(seed, Some(land));
                let m = try_generate_recipe(seed, N, N, &r, true).unwrap();
                for (ri, rv) in rivers(&m).iter().enumerate() {
                    if let Err(e) = horizon_breaks(&m, rv) {
                        bad.push(format!("{land:?} {seed:03} ({}) river {ri}: {e}", r.label()));
                    }
                }
            }
            for lf in Landform::BUILT {
                for seed in [1u64, 4, 9, 12] {
                    let m = world(seed, land, lf);
                    for (ri, rv) in rivers(&m).iter().enumerate() {
                        if let Err(e) = horizon_breaks(&m, rv) {
                            bad.push(format!("{land:?} {seed:03} forced {lf:?} river {ri}: {e}"));
                        }
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} broken rivers:\n{}", bad.len(), bad.join("\n"));
    }

    /// Round 2: no river runs as a ruler line across the screen (B220: no
    /// straight bands). A stretch of 80+ path tiles (a path along a row steps
    /// two tiles a column, so ~18 % of the screen's width) that keeps to one
    /// screen row (q within +-1) on screen is one. The failures this caught
    /// (coast rivers along the horizon band's edge) held a row across more
    /// than half the screen (desert 010).
    #[test]
    fn no_river_is_a_ruler_line_across_the_screen() {
        let mut bad = Vec::new();
        for land in [Biome::Temperate, Biome::Desert, Biome::Tundra] {
            for seed in 1u64..=24 {
                let r = WorldRecipe::roll(seed, Some(land));
                let m = try_generate_recipe(seed, N, N, &r, true).unwrap();
                let fr = Frame::of(m.w, m.h);
                for (ri, rv) in rivers(&m).iter().enumerate() {
                    let mut a = 0;
                    for b in 0..rv.path.len() {
                        let q = |k: usize| (rv.path[k].0 + rv.path[k].1) as f32;
                        while (q(b) - q(a)).abs() > 2.0 {
                            a += 1;
                        }
                        let lo = (a..=b).map(q).fold(f32::MAX, f32::min);
                        let hi = (a..=b).map(q).fold(f32::MIN, f32::max);
                        if hi - lo > 2.0 {
                            a = b;
                        }
                        let (u, v) = fr.uv(rv.path[b].0 as f32, rv.path[b].1 as f32);
                        if b - a >= 80 && u.abs() <= 1.0 && (0.0..=1.0).contains(&v) {
                            bad.push(format!("{land:?} {seed:03} ({}) river {ri} holds row q~{} from {:?}", r.label(), q(b), rv.path[a]));
                            break;
                        }
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} ruler-line rivers:\n{}", bad.len(), bad.join("\n"));
    }

    /// Round 2: every world's main river is in view for a good stretch (one
    /// leaving a pass at the frame's edge used to run down outside it).
    #[test]
    fn every_main_river_is_in_view() {
        let mut bad = Vec::new();
        for land in [Biome::Temperate, Biome::Desert, Biome::Tundra] {
            for seed in 1u64..=40 {
                let r = WorldRecipe::roll(seed, Some(land));
                let m = try_generate_recipe(seed, N, N, &r, true).unwrap();
                let fr = Frame::of(m.w, m.h);
                let rv = m.river.as_ref().unwrap();
                let seen = rv.path.iter().enumerate().filter(|(k, p)| {
                    let (u, v) = fr.uv(p.0 as f32 + 0.5, p.1 as f32 + 0.5);
                    u.abs() <= 1.0 && v <= 1.0 && v >= fr.v_hidden(rv.surface[*k] as f32)
                }).count();
                // 30: a river from a pass at v ~0.3 straight down to the bottom
                // edge is in view its whole way and shows ~30-40 tiles.
                if seen < 30 {
                    bad.push(format!("{land:?} {seed:03} ({}): {seen} tiles in view", r.label()));
                }
            }
        }
        assert!(bad.is_empty(), "main rivers out of view:\n{}", bad.join("\n"));
    }

    /// Round 2: a recipe that says "near a lake" has one (desert 012 did not).
    #[test]
    fn a_lake_recipe_has_its_lake() {
        let mut bad = Vec::new();
        for land in [Biome::Temperate, Biome::Desert, Biome::Tundra] {
            for seed in 1u64..=40 {
                let r = WorldRecipe::roll(seed, Some(land));
                if !r.water.lake || r.landform == Landform::Delta {
                    continue;
                }
                let m = try_generate_recipe(seed, N, N, &r, true).unwrap();
                if m.lake.is_none() {
                    bad.push(format!("{land:?} {seed:03} ({})", r.label()));
                }
            }
        }
        assert!(bad.is_empty(), "lake recipes with no lake:\n{}", bad.join("\n"));
    }

    /// The city's ground: flat, dry, buildable land at level 5 or less round the
    /// middle of the frame on every landform (T92, D35).
    #[test]
    fn every_landform_leaves_the_city_its_ground() {
        for land in [Biome::Temperate, Biome::Desert, Biome::Tundra] {
            for lf in Landform::BUILT {
                for seed in [1u64, 4, 9] {
                    let m = world(seed, land, lf);
                    let fr = Frame::of(m.w, m.h);
                    let (mut flat, mut seen) = (0, 0);
                    for y in 0..m.h {
                        for x in 0..m.w {
                            let (u, v) = fr.uv(x as f32, y as f32);
                            if u.abs() > 0.5 || !(0.2..=0.9).contains(&v) {
                                continue;
                            }
                            seen += 1;
                            if m.flat_buildable(x, y) && m.at(x, y).max_level() <= 5 {
                                flat += 1;
                            }
                        }
                    }
                    let f = flat as f32 / seen as f32;
                    assert!(f > 0.55, "{lf:?} {land:?} {seed}: only {:.0} % of the city's ground is buildable", f * 100.0);
                }
            }
        }
    }

    /// A new world's own recipe regenerates it exactly (B302: the recipe now
    /// carries `land_seed`, the terrain seed's land mix).
    #[test]
    fn a_new_worlds_own_recipe_regenerates_it() {
        for seed in [1u64, 7, 42] {
            for land in [Biome::Temperate, Biome::Desert, Biome::Islands] {
                let a = generate_with(seed, 107, 107, Some(land)).unwrap();
                assert_eq!(a.recipe.land_seed, u8::from(MIX_LAND), "{land:?}: a new world follows MIX_LAND");
                let b = try_generate_recipe(seed, 107, 107, &a.recipe, true).unwrap();
                assert_eq!(a.tiles, b.tiles);
                assert_eq!(a.water_class, b.water_class);
                assert!(b.recipe.is_legacy());
            }
        }
    }

    /// Old worlds: a legacy recipe (no land mix) regenerates exactly the
    /// pre-B302 tiles they were built from.
    #[test]
    fn legacy_recipe_is_byte_identical() {
        for seed in [1u64, 7, 42] {
            for land in [Biome::Temperate, Biome::Desert, Biome::Islands] {
                let old = try_generate_unmarked(seed, 107, 107, Some(land)).unwrap();
                let recipe = WorldRecipe::legacy(land);
                assert_eq!(recipe.land_seed, 0, "an old recipe keeps the shared terrain");
                let b = try_generate_recipe(seed, 107, 107, &recipe, false).unwrap();
                assert_eq!(old.tiles, b.tiles);
                assert_eq!(old.water_class, b.water_class);
                assert!(b.recipe.is_legacy());
                // And the mix is real: the same seed is different ground on a
                // land that is not temperate.
                if land != Biome::Temperate {
                    // B307 r7: the mixed generator, whatever new worlds use.
                    let new = generate_checked(seed, 107, 107, Some(land), true, true);
                    assert_ne!(old.tiles, new.tiles, "{land:?} {seed}: the land must change the ground");
                }
            }
        }
    }

    /// Different landforms of one seed are different worlds.
    #[test]
    fn landforms_differ() {
        let ms: Vec<TileMap> = Landform::BUILT.iter().map(|&lf| world(3, Biome::Temperate, lf)).collect();
        for i in 0..ms.len() {
            for j in i + 1..ms.len() {
                let same = ms[i].tiles.iter().zip(&ms[j].tiles).filter(|(a, b)| a.corner == b.corner).count();
                assert!(same < ms[i].tiles.len() * 9 / 10, "{:?} and {:?} share {same} tiles", Landform::BUILT[i], Landform::BUILT[j]);
            }
        }
    }
}
#[cfg(test)]
mod dbg_tests {
    use super::*;
    #[test]
    #[ignore]
    fn dbg_delta() {
        let mut r = crate::recipe::WorldRecipe::roll(3, Some(Biome::Temperate));
        r.landform = Landform::Delta;
        if r.water.coast == 0 { r.water.lake = true; }
        let m = try_generate_recipe(3, 162, 162, &r, true).unwrap();
        println!("{} coast {} lake {:?} ocean {:?}", r.label(), r.water.coast, m.lake, m.ocean.as_ref().map(|o| o.side));
        for t in &m.tributaries {
            let e = *t.path.last().unwrap();
            println!("trib len {} start {:?} end {:?} class {}", t.path.len(), t.path[0], e, m.water_class[(e.1 * m.w + e.0) as usize]);
        }
        let e = *m.river.as_ref().unwrap().path.last().unwrap();
        println!("main end {:?}", e);
    }
}
