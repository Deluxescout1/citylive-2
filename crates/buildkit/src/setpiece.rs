//! B243 (D196/D197): a themed world's set pieces: where they stand and what
//! they look like. Every design here is our own pixel art at the product
//! view's scale (art bible §3: 30 px a storey, 10.3 px a metre, the 64x32
//! tile): no crest, emblem, logo, letter or character from any existing work.
//!
//! Set pieces stand on open ground no lot, lane, water or tree holds, and are
//! handed to the scene as kit sprites (`KitCache::set_pieces`), so they sort,
//! cast shadows, take the night pass and repaint like any building.

use map::theme::PropKind;
use map::{Theme, TileMap};
use render::palette::{self, Color};
use render::CityObj;

use crate::geom::{hh, hw};
use crate::types::Sprite;

/// Pixels per metre at the product view (art bible §3).
const PX_M: f32 = 10.29;

/// One set piece on the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Placed {
    pub kind: PropKind,
    pub x: i32,
    pub y: i32,
    pub level: u8,
    pub seed: u32,
    /// Round 2: the growth stage (0 village, 1 town, 2 city), from the sim.
    pub stage: u8,
    /// Round 2, walls only: which neighbours are wall (bit 0 +x, 1 +y, 2 -x,
    /// 3 -y), a tower here (bit 4), a gate tower here (bit 5: a lane runs
    /// through the wall beside it).
    pub mask: u8,
}

pub const M_TOWER: u8 = 1 << 4;
pub const M_GATE: u8 = 1 << 5;

fn hash(seed: u64, k: u64) -> u64 {
    let mut z = seed ^ k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Round 2 (D212): the set pieces are the sim's own reserved ground (lots of
/// kind `ThemeSite`, handed over as [`render::ObjKind::SetPiece`] objects with
/// the piece's code in `style` and its stage in `storeys`). This takes those
/// objects out of `city` (the kit draws them instead) and returns where each
/// piece stands, so a piece never moves: it is where the sim reserved it.
/// Walls get their neighbour mask here (towers at corners, ends and every
/// seventh tile; gate towers beside a lane through the wall).
pub fn from_city(map: &TileMap, city: &mut Vec<CityObj>, theme: Theme) -> Vec<Placed> {
    let mut out = Vec::new();
    if !theme.is_themed() {
        city.retain(|o| o.kind != render::ObjKind::SetPiece || o.kit != 0);
        return out;
    }
    // Walls join only walls of their own kind (a ring wall never runs into
    // a town wall).
    let mut walls = std::collections::HashSet::new();
    for o in city.iter() {
        if o.kind == render::ObjKind::SetPiece && o.kit == 0 {
            if let Some(k) = PropKind::from_code(o.style).filter(|k| k.is_wall()) {
                walls.insert((o.x, o.y, k.code()));
            }
        }
    }
    let lane = |x: i32, y: i32| map.in_bounds(x, y) && (map.at(x, y).kind.is_lane() || map.at(x, y).kind == map::Kind::Bridge);
    city.retain(|o| {
        if o.kind != render::ObjKind::SetPiece || o.kit != 0 {
            return true;
        }
        let Some(kind) = PropKind::from_code(o.style) else { return false };
        let mut mask = 0u8;
        if kind == PropKind::Jetty {
            // A jetty runs out over its water (the sim's `front`).
            mask = o.front % 4;
        }
        if kind.is_wall() {
            let dirs = [(1, 0), (0, 1), (-1, 0), (0, -1)];
            for (b, (dx, dy)) in dirs.iter().enumerate() {
                if walls.contains(&(o.x + dx, o.y + dy, kind.code())) {
                    mask |= 1 << b;
                }
            }
            // A gate: a lane through the wall line next to this tile.
            for (b, (dx, dy)) in dirs.iter().enumerate() {
                let opposite = (b + 2) % 4;
                if mask & (1 << opposite) != 0 && lane(o.x + dx, o.y + dy) {
                    mask |= M_GATE;
                }
            }
            let along_x = mask & 0b0101 != 0;
            let along_y = mask & 0b1010 != 0;
            let n = (mask & 0xF).count_ones();
            let tower = if kind == PropKind::RingWall {
                // A round ring steps at every few tiles: towers only at its
                // ends and at a bastion every ninth tile, not at each step.
                n <= 1 || (o.x * 3 + o.y * 5).rem_euclid(9) == 0
            } else {
                (along_x && along_y) || n <= 1 || (o.x * 3 + o.y * 5).rem_euclid(7) == 0
            };
            if tower && mask & M_GATE == 0 {
                mask |= M_TOWER;
            }
        }
        out.push(Placed { kind, x: o.x, y: o.y, level: o.level, seed: o.seed, stage: o.storeys.min(2), mask });
        false
    });
    out
}

/// What the scene animates for a plan: the windmills' sails and the soft
/// lights round the great tree and the stone rings.
pub fn look(plan: &[Placed], theme: Theme) -> render::theme::ThemeLook {
    use render::theme::Halo;
    let mut l = render::theme::ThemeLook { theme, ..Default::default() };
    let warm = palette::rgb(0xff, 0xb0, 0x50);
    let halo = |x: f32, y: f32, level: u8, z: f32, r: f32, c: Color, k: f32| Halo { x, y, level, z, r, c, k };
    for p in plan {
        let (x, y) = (p.x as f32, p.y as f32);
        let mid = p.kind.size() as f32 * 0.5;
        match p.kind {
            PropKind::Windmill => {
                l.mills.push((p.x, p.y, p.level));
                l.halos.push(halo(x + 0.5, y + 0.8, p.level, 60.0, 34.0, warm, 0.35));
            }
            PropKind::GreatTree => {
                l.glows.push((x + 1.0, y + 1.0, p.level, 32.0 * PX_M * 0.66, 96.0));
                // Round 2: a halo round the crown, the kingdom's night mark.
                l.halos.push(halo(x + 1.0, y + 1.0, p.level, 32.0 * PX_M * 0.64, 200.0, palette::rgb(0x70, 0xe8, 0xc8), 0.42));
                l.halos.push(halo(x + 1.0, y + 1.0, p.level, 32.0 * PX_M * 0.55, 110.0, palette::rgb(0xff, 0xd8, 0x8a), 0.30));
            }
            PropKind::StoneRing => {
                l.glows.push((x + 1.0, y + 1.0, p.level, 26.0, 36.0));
                l.halos.push(halo(x + 1.0, y + 1.0, p.level, 20.0, 70.0, palette::rgb(0x70, 0xe8, 0xc8), 0.35));
            }
            PropKind::Keep => {
                let z = [6.0, 12.0, 14.0][p.stage.min(2) as usize] * PX_M;
                let r = [70.0, 150.0, 190.0][p.stage.min(2) as usize];
                l.halos.push(halo(x + mid, y + mid, p.level, z, r, warm, 0.5));
            }
            PropKind::MarketStalls => {
                l.halos.push(halo(x + mid, y + mid, p.level, 28.0, 80.0 + 30.0 * p.stage as f32, warm, 0.45));
            }
            PropKind::Wall => {
                if p.mask & M_GATE != 0 {
                    l.halos.push(halo(x + 0.5, y + 0.8, p.level, 28.0, 50.0, palette::rgb(0xff, 0x98, 0x3a), 0.55));
                } else if p.mask & M_TOWER != 0 {
                    l.halos.push(halo(x + 0.5, y + 0.8, p.level, 58.0, 26.0, warm, 0.3));
                }
            }
            PropKind::RingWall => {
                let z = map::theme::RING_WALL_M[p.stage.min(2) as usize] * PX_M;
                if p.mask & M_GATE != 0 {
                    l.halos.push(halo(x + 0.5, y + 0.8, p.level, 34.0, 60.0, palette::rgb(0xff, 0x98, 0x3a), 0.6));
                } else if p.mask & M_TOWER != 0 {
                    l.halos.push(halo(x + 0.5, y + 0.5, p.level, z + 4.0 * PX_M, 44.0, palette::rgb(0xff, 0x9a, 0x40), 0.5));
                }
            }
            PropKind::BankHall => {
                l.halos.push(halo(x + mid, y + mid + 0.6, p.level, 30.0, 90.0, warm, 0.4));
            }
            PropKind::Smithy => {
                // The forge glows at night and a little by day.
                l.halos.push(halo(x + 0.7, y + 1.0, p.level, 16.0, 70.0, palette::rgb(0xff, 0x70, 0x20), 0.6));
            }
            PropKind::WizardTower => {
                let top = 26.0 * PX_M + 124.0;
                l.halos.push(halo(x + 1.0, y + 1.0, p.level, top, 130.0, palette::rgb(0x9a, 0x7a, 0xff), 0.55));
                l.halos.push(halo(x + 1.0, y + 1.0, p.level, top, 60.0, palette::rgb(0x70, 0xf0, 0xe0), 0.45));
                l.glows.push((x + 1.0, y + 1.0, p.level, top - 20.0, 50.0));
            }
            PropKind::Mine | PropKind::Jetty => {
                l.halos.push(halo(x + mid, y + mid, p.level, 26.0, 36.0, warm, 0.45));
            }
            PropKind::NeonPlaza => {
                let c = if p.seed % 2 == 0 { palette::rgb(0xff, 0x3a, 0xb4) } else { palette::rgb(0x30, 0xd8, 0xff) };
                l.halos.push(halo(x + mid, y + mid, p.level, 22.0 * PX_M + 30.0, 150.0, c, 0.5));
                l.halos.push(halo(x + mid, y + mid, p.level, 10.0, 120.0, palette::rgb(0x30, 0xd8, 0xff), 0.35));
                l.holos.push((x + 1.5, y + 1.6, p.level, p.seed));
                l.boards.push((x + 0.15, y, p.level, p.seed ^ 11));
                l.boards.push((x + 1.85, y, p.level, p.seed ^ 12));
            }
            PropKind::NightMarket => {
                l.halos.push(halo(x + mid, y + mid, p.level, 26.0, 120.0, palette::rgb(0xff, 0x70, 0xb0), 0.45));
            }
            PropKind::SkyPad => {
                l.halos.push(halo(x + mid, y + mid, p.level, 4.0 * PX_M, 100.0, palette::rgb(0x30, 0xf0, 0xff), 0.45));
            }
            // Stage 4: the brass city.
            PropKind::ClockTower => {
                let z = map::theme::CLOCK_M[p.stage.min(2) as usize] * PX_M;
                l.clocks.push((x + 1.0, y + 1.0, p.level, z));
                l.halos.push(halo(x + 1.0, y + 1.0, p.level, z - 30.0, 90.0, palette::rgb(0xff, 0xe0, 0xa0), 0.45));
            }
            PropKind::AirshipMast => {
                let z = map::theme::MAST_M * PX_M;
                l.moored.push((x + 1.0, y + 1.0, p.level, z, p.seed));
                l.halos.push(halo(x + 1.0, y + 1.0, p.level, z + 26.0, 40.0, palette::rgb(0xff, 0x50, 0x40), 0.5));
                l.halos.push(halo(x + 1.5, y + 1.6, p.level, 14.0, 60.0, warm, 0.4));
            }
            PropKind::Gasometer => {
                let (cu, cv, cz) = GAS_CHIMNEY;
                l.puffs.push((x + cu, y + cv, p.level, cz, p.seed, 0));
                l.halos.push(halo(x + 2.9, y + 2.9, p.level, 32.0, 60.0, warm, 0.45));
                l.halos.push(halo(x + 0.2, y + 2.9, p.level, 32.0, 60.0, warm, 0.45));
            }
            // Stage 4: the resettled ruins: firelight at the market, a few
            // lit rooms once a ruin is lived in.
            PropKind::SalvageMarket => {
                // Round 5: one broad firelight over the whole market, raised
                // to about 4 m so it reads over the roofs in front of it and
                // at phone size (the barrels' own pools are a few pixels).
                l.halos.push(halo(x + 1.5, y + 2.0, p.level, 40.0, 230.0, palette::rgb(0xff, 0x7a, 0x28), 0.55));
                for (k, (bu, bv)) in BARRELS.iter().enumerate() {
                    l.halos.push(halo(x + bu, y + bv, p.level, 14.0, 95.0, palette::rgb(0xff, 0x88, 0x30), 0.7));
                    l.puffs.push((x + bu, y + bv, p.level, 22.0, p.seed ^ k as u32, 1));
                }
            }
            PropKind::RuinTower if p.stage >= 2 => {
                l.halos.push(halo(x + 1.6, y + 1.6, p.level, 2.0 * 3.1 * PX_M, 70.0, warm, 0.35));
            }
            _ => {}
        }
    }
    l
}

// ---------------------------------------------------------------------------
// Drawing. Heights in pixels above the ground; `(u, v)` in tiles from the
// footprint's origin corner.

const EMISSIVE: u32 = 0xFE00_0000;
const OPAQUE: u32 = 0xFF00_0000;

struct Pen<'a> {
    s: &'a mut Sprite,
    night: bool,
    /// Round 2: an offset in tiles, so a plaza can draw a pylon or a
    /// billboard at a spot inside its own footprint.
    o: (f32, f32),
}

impl Pen<'_> {
    fn at(&self, u: f32, v: f32, z: f32) -> (f32, f32) {
        let (u, v) = (u + self.o.0, v + self.o.1);
        (self.s.ox as f32 + (u - v) * hw(), self.s.oy as f32 + (u + v) * hh() - z)
    }

    fn put(&mut self, x: i32, y: i32, c: Color, depth: f32) {
        self.s.set_pixel(x, y, (c & 0x00FF_FFFF) | OPAQUE, depth.max(0.0) as u16);
    }

    /// A light: emissive at night, its unlit colour by day.
    fn lamp(&mut self, x: i32, y: i32, lit: Color, unlit: Color, depth: f32) {
        let c = if self.night { (lit & 0x00FF_FFFF) | EMISSIVE } else { (unlit & 0x00FF_FFFF) | OPAQUE };
        self.s.set_pixel(x, y, c, depth.max(0.0) as u16);
    }

    /// The left (front-left, along `v = v1`) face of a box, column by column,
    /// with a colour function of (column from the face's left, height).
    fn face_l(&mut self, u0: f32, u1: f32, v1: f32, z0: f32, z1: f32, f: &dyn Fn(i32, i32) -> Color) {
        let (sx0, _) = self.at(u0, v1, 0.0);
        let (sx1, _) = self.at(u1, v1, 0.0);
        let (a, b) = (sx0.round() as i32, sx1.round() as i32);
        for sx in a..b {
            let t = (sx - a) as f32 / (b - a).max(1) as f32;
            let u = u0 + t * (u1 - u0);
            let (_, gy) = self.at(u, v1, 0.0);
            for z in z0 as i32..z1 as i32 {
                let c = f(sx - a, z);
                if c != 0 {
                    self.put(sx, (gy - z as f32).round() as i32, c, z as f32);
                }
            }
        }
    }

    /// The right (front-right, along `u = u1`) face.
    fn face_r(&mut self, v0: f32, v1: f32, u1: f32, z0: f32, z1: f32, f: &dyn Fn(i32, i32) -> Color) {
        let (sx0, _) = self.at(u1, v1, 0.0);
        let (sx1, _) = self.at(u1, v0, 0.0);
        let (a, b) = (sx0.round() as i32, sx1.round() as i32);
        for sx in a..b {
            let t = (sx - a) as f32 / (b - a).max(1) as f32;
            let v = v1 + t * (v0 - v1);
            let (_, gy) = self.at(u1, v, 0.0);
            for z in z0 as i32..z1 as i32 {
                let c = f(sx - a, z);
                if c != 0 {
                    self.put(sx, (gy - z as f32).round() as i32, c, z as f32);
                }
            }
        }
    }

    fn poly(&mut self, pts: &[(f32, f32)], c: Color, depth: f32, tag: u8) {
        self.s.on_surface(tag);
        crate::geom::fill_polygon(self.s, pts, (c & 0x00FF_FFFF) | OPAQUE, depth as u16);
        self.s.on_surface(render::snow::NONE);
    }

    fn top(&mut self, u0: f32, v0: f32, u1: f32, v1: f32, z: f32, c: Color, tag: u8) {
        let pts = [self.at(u0, v0, z), self.at(u1, v0, z), self.at(u1, v1, z), self.at(u0, v1, z)];
        self.poly(&pts, c, z, tag);
    }

    /// A plain box: two faces with the given colour functions and a top.
    #[allow(clippy::too_many_arguments)]
    fn block(
        &mut self,
        u0: f32,
        v0: f32,
        u1: f32,
        v1: f32,
        z0: f32,
        z1: f32,
        wall: &dyn Fn(i32, i32) -> Color,
        top: Color,
    ) {
        self.face_l(u0, u1, v1, z0, z1, &|x, z| palette::shade(wall(x, z), 1.0));
        self.face_r(v0, v1, u1, z0, z1, &|x, z| palette::shade(wall(x, z), 0.78));
        self.top(u0, v0, u1, v1, z1, top, render::snow::FLAT);
    }

    /// A round tower: an upright cylinder about `(cu, cv)` of radius `r`
    /// tiles, lit from the left, with a wall colour function of (column, z).
    fn tower(&mut self, cu: f32, cv: f32, r: f32, z0: f32, z1: f32, wall: &dyn Fn(i32, i32) -> Color) {
        let (cx, cy) = self.at(cu, cv, 0.0);
        let rx = r * hw() * std::f32::consts::SQRT_2;
        let ry = r * hh() * std::f32::consts::SQRT_2;
        let n = rx.round() as i32;
        for dx in -n..=n {
            let t = dx as f32 / rx;
            if t.abs() > 1.0 {
                continue;
            }
            let front = ry * (1.0 - t * t).sqrt();
            // Light: the left of the drum is lit, the right in shade.
            let k = 1.06 - (t + 1.0) * 0.16;
            for z in z0 as i32..z1 as i32 {
                let c = palette::shade(wall(dx + n, z), k);
                self.put((cx + dx as f32).round() as i32, (cy + front - z as f32).round() as i32, c, z as f32);
            }
        }
        // Its top, a flat disc.
        let mut pts = Vec::new();
        for i in 0..16 {
            let a = i as f32 / 16.0 * std::f32::consts::TAU;
            pts.push((cx + rx * a.cos(), cy + ry * a.sin() - z1));
        }
        let top = palette::shade(wall(n, z1 as i32), 1.08);
        self.poly(&pts, top, z1, render::snow::FLAT);
    }

    /// A cone roof on a drum: apex `hc` above `z`.
    fn cone(&mut self, cu: f32, cv: f32, r: f32, z: f32, hc: f32, c: Color) {
        let (cx, cy) = self.at(cu, cv, 0.0);
        let rx = r * hw() * std::f32::consts::SQRT_2 + 2.0;
        let ry = r * hh() * std::f32::consts::SQRT_2 + 1.0;
        let n = rx.round() as i32;
        let apex = cy - z - hc;
        self.s.on_surface(render::snow::SLOPE_STEEP);
        for dx in -n..=n {
            let t = dx as f32 / rx;
            if t.abs() > 1.0 {
                continue;
            }
            let base = cy - z + ry * (1.0 - t * t).sqrt();
            let topy = apex + t.abs() * (hc - ry * 0.4).max(0.0);
            let k = 1.08 - (t + 1.0) * 0.2;
            let mut y = topy.round() as i32;
            while y <= base.round() as i32 {
                // Courses of slate every 4 px down the cone.
                let course = ((y as f32 - apex) as i32) % 5 == 0;
                let col = if course { palette::shade(c, k * 0.84) } else { palette::shade(c, k) };
                let d = z + (base - y as f32).max(0.0);
                self.s.set_pixel((cx + dx as f32).round() as i32, y, (col & 0x00FF_FFFF) | OPAQUE, d as u16);
                y += 1;
            }
        }
        self.s.on_surface(render::snow::NONE);
    }

    /// A filled ellipse blob (a leaf clump, a puff), lit from the top left in
    /// three tones. Round 2: the steps are dithered (an ordered 4x4 pattern)
    /// and the light falls off smoothly, so a crown of many clumps no longer
    /// shows a hard diagonal band in every clump.
    #[allow(clippy::too_many_arguments)]
    fn blob(&mut self, x: f32, y: f32, rx: f32, ry: f32, lit: Color, mid: Color, dark: Color, depth: f32) {
        const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
        let (x0, x1) = ((x - rx).floor() as i32, (x + rx).ceil() as i32);
        let (y0, y1) = ((y - ry).floor() as i32, (y + ry).ceil() as i32);
        self.s.on_surface(render::snow::FOLIAGE);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let dx = (px as f32 - x) / rx;
                let dy = (py as f32 - y) / ry;
                let d = dx * dx + dy * dy;
                if d > 1.0 {
                    continue;
                }
                // A rounded clump: lit toward the top left, darker at the rim.
                let light = (-dx * 0.45 - dy * 0.75) * (1.0 - d * 0.35) - d * 0.25;
                let th = (BAYER[((py.rem_euclid(4)) * 4 + px.rem_euclid(4)) as usize] / 16.0 - 0.5) * 0.5;
                let c = if light + th > 0.22 {
                    lit
                } else if light + th > -0.32 {
                    mid
                } else {
                    dark
                };
                self.put(px, py, c, depth);
            }
        }
        self.s.on_surface(render::snow::NONE);
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: Color, depth: f32) {
        let n = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as i32;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.put((a.0 + (b.0 - a.0) * t).round() as i32, (a.1 + (b.1 - a.1) * t).round() as i32, c, depth);
        }
    }
}

/// Ashlar stone: courses every 7 px, staggered joints, two tones.
fn ashlar(base: Color, x: i32, z: i32) -> Color {
    let course = z.div_euclid(7);
    if z.rem_euclid(7) == 0 {
        return palette::shade(base, 0.82);
    }
    if (x + course * 5).rem_euclid(11) == 0 {
        return palette::shade(base, 0.86);
    }
    if (x / 11 + course) % 3 == 0 { palette::shade(base, 0.95) } else { base }
}

/// The sprite box for a piece of `size` tiles reaching `tall` px up.
fn canvas(s: &mut Sprite, size: i32, tall: f32, spread: f32) {
    let wpx = (size as f32 * 2.0 * hw() + spread * 2.0 + 16.0).ceil() as usize;
    let hpx = (tall + size as f32 * 2.0 * hh() + 24.0).ceil() as usize;
    s.resize(wpx, hpx);
    s.ox = (size as f32 * hw() + spread + 8.0) as i32;
    s.oy = (tall + 12.0) as i32;
}

/// Draw one set piece into `s` (resized here). `night` is the night bake;
/// `stage` the growth stage (0 village, 1 town, 2 city); `mask` a wall's
/// neighbours, tower and gate bits ([`Placed::mask`]).
pub fn draw(kind: PropKind, seed: u32, stage: u8, mask: u8, night: bool, s: &mut Sprite) {
    let seed = seed as u64;
    match kind {
        PropKind::Keep => keep(s, seed, stage, night),
        PropKind::Windmill => windmill(s, seed, night),
        PropKind::GreatTree => great_tree(s, seed, night),
        PropKind::Ruins => ruins(s, seed),
        PropKind::StoneRing => stone_ring(s, seed, night),
        PropKind::MarketStalls => market_square(s, seed, stage, night),
        PropKind::NightMarket => {
            canvas(s, 3, 60.0, 10.0);
            let mut p = Pen { s, night, o: (0.0, 0.0) };
            pave(&mut p, 3.0, true);
            p.o = (0.5, 0.5);
            market_at(&mut p, seed, true);
        }
        PropKind::HoloPylon => holo_pylon(s, seed, night),
        PropKind::NeonBillboard => billboard(s, seed, night),
        PropKind::SkyPad => {
            canvas(s, 3, 4.0 * PX_M + 40.0, 10.0);
            let mut p = Pen { s, night, o: (0.0, 0.0) };
            pave(&mut p, 3.0, true);
            p.o = (0.5, 0.5);
            sky_pad_at(&mut p, seed);
        }
        PropKind::NeonPlaza => neon_plaza(s, seed, night),
        PropKind::Wall => wall(s, seed, mask, night),
        PropKind::RingWall => ring_wall(s, seed, stage, mask, night),
        PropKind::Fields => fields(s, seed, stage, night),
        PropKind::BankHall => bank_hall(s, seed, night),
        PropKind::Smithy => smithy(s, seed, night),
        PropKind::WizardTower => wizard_tower(s, seed, night),
        PropKind::TrainingField => training_field(s, seed, night),
        PropKind::Mine => mine(s, seed, night),
        PropKind::Jetty => jetty(s, seed, mask & 3, night),
        PropKind::SteamVent => {
            canvas(s, 1, 40.0, 0.0);
        }
        PropKind::ClockTower => clock_tower(s, seed, stage, night),
        PropKind::AirshipMast => airship_mast(s, seed, night),
        PropKind::Gasometer => gasometer(s, seed, stage, night),
        PropKind::RuinTower => ruin_tower(s, seed, stage, night),
        PropKind::Wrecks => wrecks(s, seed, night),
        PropKind::SalvageMarket => salvage_market(s, seed, stage, night),
        PropKind::Gardens => gardens(s, seed, stage, night),
    }
}

/// A paved square over a `size`-tile footprint: kingdom cobbles, or the
/// megacity's dark tiles with lit inlay lines.
fn pave(p: &mut Pen, size: f32, neon: bool) {
    let (base, joint) = if neon {
        (palette::rgb(0x3a, 0x3c, 0x44), palette::rgb(0x2a, 0x2c, 0x32))
    } else {
        (palette::rgb(0xa8, 0x9e, 0x8a), palette::rgb(0x8a, 0x80, 0x6e))
    };
    let pts = [p.at(0.05, 0.05, 1.0), p.at(size - 0.05, 0.05, 1.0), p.at(size - 0.05, size - 0.05, 1.0), p.at(0.05, size - 0.05, 1.0)];
    p.poly(&pts, base, 1.0, render::snow::FLAT);
    // Joints (cobble courses or the tile grid).
    let n = (size * if neon { 4.0 } else { 6.0 }) as i32;
    for i in 1..n {
        let t = 0.05 + (size - 0.1) * i as f32 / n as f32;
        let c = if neon && i % 4 == 0 { HOLO } else { joint };
        for (a, b) in [((t, 0.05), (t, size - 0.05)), ((0.05, t), (size - 0.05, t))] {
            let (pa, pb) = (p.at(a.0, a.1, 1.0), p.at(b.0, b.1, 1.0));
            if neon && i % 4 == 0 {
                let k = (pb.0 - pa.0).abs().max((pb.1 - pa.1).abs()) as i32;
                for j in 0..=k {
                    let f = j as f32 / k.max(1) as f32;
                    p.lamp((pa.0 + (pb.0 - pa.0) * f) as i32, (pa.1 + (pb.1 - pa.1) * f) as i32, c, palette::rgb(0x4a, 0x6a, 0x72), 1.0);
                }
            } else if !neon || i % 2 == 0 {
                p.line(pa, pb, c, 1.0);
            }
        }
    }
}

/// The megacity's plaza: dark paving with lit inlays, two neon billboards at
/// its back corners and a hologram pylon in the middle.
fn neon_plaza(s: &mut Sprite, seed: u64, night: bool) {
    canvas(s, 3, 22.0 * PX_M + 90.0, 40.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    pave(&mut p, 3.0, true);
    p.o = (0.15, 0.0);
    billboard_at(&mut p, hash(seed, 11), false);
    p.o = (1.85, 0.0);
    billboard_at(&mut p, hash(seed, 12), false);
    p.o = (1.0, 1.1);
    holo_pylon_at(&mut p, seed, true);
}

/// One tile of the kingdom's town wall: a crenellated curtain along the
/// tile's wall neighbours, a round tower with a slate cone at corners, ends
/// and every seventh tile, and a square gatehouse with torches beside a gate.
fn wall(s: &mut Sprite, seed: u64, mask: u8, night: bool) {
    let wall_h = 6.5 * PX_M;
    let tow_h = 9.5 * PX_M;
    let gate = mask & M_GATE != 0;
    canvas(s, 1, tow_h + 60.0, 12.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let st = |x: i32, z: i32| ashlar(STONE, x, z);
    let top = palette::shade(STONE, 1.08);
    let (lo, hi) = (0.32f32, 0.68f32);
    // The curtain: back halves first (painter's order), then the front.
    let seg = |p: &mut Pen, bit: u8| match bit {
        2 => p.block(0.0, lo, 0.5, hi, 0.0, wall_h, &st, top),  // -x
        3 => p.block(lo, 0.0, hi, 0.5, 0.0, wall_h, &st, top),  // -y
        0 => p.block(0.5, lo, 1.0, hi, 0.0, wall_h, &st, top),  // +x
        _ => p.block(lo, 0.5, hi, 1.0, 0.0, wall_h, &st, top),  // +y
    };
    for bit in [2u8, 3, 0, 1] {
        if mask & (1 << bit) != 0 {
            seg(&mut p, bit);
            // Merlons along the segment's top.
            for k in 0..3 {
                let t = 0.08 + k as f32 * 0.17;
                let (u, v) = match bit {
                    2 => (t, lo),
                    0 => (0.5 + t, lo),
                    3 => (lo, t),
                    _ => (lo, 0.5 + t),
                };
                let (du, dv) = if bit % 2 == 0 { (0.08, hi - lo) } else { (hi - lo, 0.08) };
                p.block(u, v, u + du, v + dv, wall_h, wall_h + 6.0, &st, top);
            }
        }
    }
    if mask & 0xF == 0 {
        p.block(lo, lo, hi, hi, 0.0, wall_h, &st, top);
    }
    if gate {
        // A square gatehouse, taller than the wall, with a lit window and two
        // torches on its face.
        let gh = tow_h + 10.0;
        p.block(0.18, 0.18, 0.82, 0.82, 0.0, gh, &st, top);
        for k in 0..4 {
            let t = 0.18 + k as f32 * 0.18;
            p.block(t, 0.74, t + 0.09, 0.82, gh, gh + 7.0, &st, top);
            p.block(0.74, t, 0.82, t + 0.09, gh, gh + 7.0, &st, top);
        }
        let (wx, wy) = p.at(0.5, 0.82, gh * 0.62);
        for dy in 0..9 {
            for dx in 0..3 {
                p.lamp(wx as i32 + dx - 1, wy as i32 - dy, WARM, palette::rgb(0x22, 0x20, 0x24), gh * 0.62);
            }
        }
        for u in [0.28f32, 0.72] {
            let (x, y) = p.at(u, 0.82, 26.0);
            p.put(x as i32, y as i32 + 2, IRON, 24.0);
            for d in 0..3 {
                p.lamp(x as i32, y as i32 - d, palette::rgb(0xff, 0xa8, 0x40), palette::rgb(0x8a, 0x6a, 0x3a), 26.0);
            }
        }
    } else if mask & M_TOWER != 0 {
        p.tower(0.5, 0.5, 0.36, 0.0, tow_h, &st);
        p.cone(0.5, 0.5, 0.36, tow_h, 40.0, SLATE);
        let (wx, wy) = p.at(0.42, 0.85, tow_h * 0.6);
        for dy in 0..7 {
            p.lamp(wx as i32, wy as i32 - dy, WARM, palette::rgb(0x22, 0x20, 0x24), tow_h * 0.6);
            p.lamp(wx as i32 + 1, wy as i32 - dy, WARM, palette::rgb(0x22, 0x20, 0x24), tow_h * 0.6);
        }
    }
    let _ = seed;
}

/// The kingdom's market square: cobbles, stalls under striped awnings round
/// its edge (two in a village, four in a town, six in a city), a well in the
/// middle once it is a town and a stone market cross once it is a city.
fn market_square(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    canvas(s, 4, 6.0 * PX_M + 30.0, 14.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    pave(&mut p, 4.0, false);
    // Stalls go back-to-front so nearer awnings cover farther ones.
    let spots: [(f32, f32); 6] = [(0.2, 0.2), (2.0, 0.2), (0.2, 1.9), (2.4, 1.6), (0.9, 2.9), (2.6, 2.9)];
    let n = [2usize, 4, 6][stage.min(2) as usize];
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| (spots[*a].0 + spots[*a].1).partial_cmp(&(spots[*b].0 + spots[*b].1)).unwrap());
    for i in order {
        p.o = spots[i];
        stall(&mut p, hash(seed, i as u64), i);
        if i == 1 && stage >= 1 {
            // The well, drawn after the back stalls.
            p.o = (0.0, 0.0);
            p.tower(2.0, 2.0, 0.22, 0.0, 9.0, &|x, z| ashlar(OLD_STONE, x, z));
            for u in [1.86f32, 2.14] {
                let (x, y) = p.at(u, 2.0, 9.0);
                p.line((x, y), (x, y - 20.0), TIMBER, 29.0);
            }
            let (a, b) = (p.at(1.8, 2.0, 30.0), p.at(2.2, 2.0, 30.0));
            p.line(a, b, palette::shade(TIMBER, 0.8), 30.0);
        }
    }
    if stage >= 2 {
        // The market cross: a stepped base and a shaft with a cap.
        p.o = (0.0, 0.0);
        p.block(1.65, 2.85, 2.35, 3.45, 0.0, 5.0, &|x, z| ashlar(STONE, x, z), palette::shade(STONE, 1.08));
        p.block(1.85, 3.05, 2.15, 3.3, 5.0, 4.5 * PX_M, &|x, z| ashlar(STONE, x, z), palette::shade(STONE, 1.08));
        p.cone(2.0, 3.17, 0.18, 4.5 * PX_M, 14.0, SLATE);
    }
    // Lantern strings across the square.
    let lights = [WARM, palette::rgb(0xff, 0xd8, 0x8a), WARM];
    p.o = (0.0, 0.0);
    for (k, &((u0, v0), (u1, v1))) in [((0.4f32, 0.6f32), (3.4f32, 0.6f32)), ((0.6, 0.6), (0.6, 3.4)), ((0.6, 3.4), (3.4, 3.4))].iter().enumerate().take(1 + stage as usize) {
        let (a, b) = (p.at(u0, v0, 2.6 * PX_M + 6.0), p.at(u1, v1, 2.6 * PX_M + 6.0));
        let n = 36;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t + t * (1.0 - t) * 24.0);
            if i % 3 == 0 {
                let c = lights[(i / 3 + k) % 3];
                p.lamp(x as i32, y as i32, c, palette::shade(c, 0.55), 2.6 * PX_M);
                p.lamp(x as i32, y as i32 + 1, c, palette::shade(c, 0.55), 2.6 * PX_M);
            } else {
                p.put(x as i32, y as i32, IRON, 2.6 * PX_M);
            }
        }
    }
}

/// One market stall (posts, a counter with goods, a striped awning) at the
/// pen's offset, 0.7 x 0.55 tiles.
fn stall(p: &mut Pen, seed: u64, i: usize) {
    let stripes = [
        (palette::rgb(0xb8, 0x42, 0x3a), palette::rgb(0xf0, 0xe8, 0xdc)),
        (palette::rgb(0x4a, 0x7a, 0x4a), palette::rgb(0xe8, 0xdc, 0xb4)),
        (palette::rgb(0x3a, 0x5a, 0x8a), palette::rgb(0xf0, 0xec, 0xe4)),
        (palette::rgb(0xc8, 0x8a, 0x2a), palette::rgb(0xf0, 0xe4, 0xc8)),
    ];
    let goods = [palette::rgb(0xc0, 0x3a, 0x2a), palette::rgb(0x7a, 0xb0, 0x4a), palette::rgb(0xc8, 0x94, 0x4a), palette::rgb(0xe0, 0xb0, 0x3a)];
    let (a, b) = stripes[(i + seed as usize) % 4];
    let top = 2.4 * PX_M;
    for (du, dv) in [(0.0, 0.0), (0.7, 0.0), (0.0, 0.5), (0.7, 0.5)] {
        let (x, y) = p.at(du, dv, 0.0);
        p.line((x, y), (x, y - top), palette::rgb(0x5a, 0x48, 0x36), top);
    }
    p.block(0.05, 0.3, 0.65, 0.5, 0.0, 9.0, &|_, _| palette::rgb(0x8a, 0x6a, 0x48), palette::rgb(0x9a, 0x7a, 0x56));
    for k in 0..12 {
        let (x, y) = p.at(0.08 + k as f32 * 0.045, 0.4, 10.0);
        p.put(x as i32, y as i32, goods[(k + i) % 4], 10.0);
        p.put(x as i32 + 1, y as i32, goods[(k + i) % 4], 10.0);
    }
    // The awning, striped across: alternate bands of the two colours.
    for k in 0..8 {
        let (u0, u1) = (-0.05 + k as f32 * 0.1, 0.05 + k as f32 * 0.1);
        let pts = [p.at(u0, -0.05, top + 6.0), p.at(u1, -0.05, top + 6.0), p.at(u1, 0.6, top - 2.0), p.at(u0, 0.6, top - 2.0)];
        p.poly(&pts, if k % 2 == 0 { a } else { b }, top, render::snow::SLOPE_GENTLE);
    }
    let (vx0, vy0) = p.at(-0.05, 0.6, top - 2.0);
    let (vx1, vy1) = p.at(0.75, 0.6, top - 2.0);
    p.line((vx0, vy0 + 1.0), (vx1, vy1 + 1.0), palette::shade(a, 0.7), top);
}

const STONE: Color = palette::rgb(0xc9, 0xbf, 0xa6);
const OLD_STONE: Color = palette::rgb(0xb4, 0xae, 0x9c);
const SLATE: Color = palette::rgb(0x4a, 0x5a, 0x78);
const TIMBER: Color = palette::rgb(0x6a, 0x4a, 0x2e);
const IRON: Color = palette::rgb(0x2e, 0x2c, 0x2a);
const WARM: Color = palette::rgb(0xff, 0xc4, 0x6a);
const MAGIC: Color = palette::rgb(0x9f, 0xf0, 0xe0);
const MOSS: Color = palette::rgb(0x5e, 0x7a, 0x3a);

/// The keep on its 4x4 ground, by stage. A village has a timber motte: a
/// palisade ring and a wooden tower. A town has the stone keep: a curtain
/// wall with round towers and slate cones, a tall square keep, a gate with
/// torches and a plain two-colour pennant (no crest). A city's castle stands
/// taller, with a great hall and more lit windows.
fn keep(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    if stage == 0 {
        return motte(s, seed, night);
    }
    let big = stage >= 2;
    let wall_h = if big { 8.5 } else { 7.5 } * PX_M;
    let tow_h = if big { 14.0 } else { 12.0 } * PX_M;
    let keep_h = if big { 22.0 } else { 19.0 } * PX_M;
    canvas(s, 4, keep_h + 80.0, 14.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let st = |x: i32, z: i32| ashlar(STONE, x, z);
    let (a, b) = (0.35f32, 3.65f32);
    let tr = if big { 0.46 } else { 0.40 };
    p.tower(a, a, tr, 0.0, tow_h, &st);
    p.cone(a, a, tr, tow_h, 54.0, SLATE);
    if big {
        // The great hall along the back wall: a steep slate roof.
        p.block(0.8, 0.7, 2.9, 1.35, 0.0, 9.0 * PX_M, &st, palette::shade(STONE, 1.08));
        let r = 9.0 * PX_M;
        let pts = [p.at(0.8, 0.7, r), p.at(2.9, 0.7, r), p.at(2.9, 1.02, r + 34.0), p.at(0.8, 1.02, r + 34.0)];
        p.poly(&pts, palette::shade(SLATE, 0.9), r + 20.0, render::snow::SLOPE_STEEP);
        let pts = [p.at(0.8, 1.02, r + 34.0), p.at(2.9, 1.02, r + 34.0), p.at(2.9, 1.35, r), p.at(0.8, 1.35, r)];
        p.poly(&pts, SLATE, r + 20.0, render::snow::SLOPE_STEEP);
        for k in 0..6 {
            let (x, y) = p.at(1.0 + k as f32 * 0.32, 1.35, 5.0 * PX_M);
            lit_window(&mut p, x as i32, y as i32, 3, 10, hash(seed, 40 + k) % 4 != 0, 5.0 * PX_M);
        }
    }
    let (k0, k1) = if big { (1.25f32, 2.75f32) } else { (1.35f32, 2.65f32) };
    p.block(k0, k0, k1, k1, 0.0, keep_h, &st, palette::shade(STONE, 1.08));
    for i in 0..11 {
        let t = i as f32 / 10.0;
        let u = k0 + (k1 - k0) * t;
        if i % 2 == 0 {
            p.block(u - 0.05, k1 - 0.1, u + 0.07, k1, keep_h, keep_h + 7.0, &st, palette::shade(STONE, 1.08));
            p.block(k1 - 0.1, u - 0.05, k1, u + 0.07, keep_h, keep_h + 7.0, &st, palette::shade(STONE, 1.08));
        }
    }
    // Round 2: big lit windows on both faces of the keep (3 x 9 px), most of
    // them lit at night: the keep is the kingdom's lantern.
    let rows: &[f32] = if big { &[0.38, 0.55, 0.72, 0.86] } else { &[0.45, 0.62, 0.8] };
    for (i, z) in rows.iter().enumerate() {
        for j in 0..3 {
            let f = k0 + 0.25 + j as f32 * (k1 - k0 - 0.5) / 2.0;
            let lit = hash(seed, (i * 3 + j) as u64) % 5 != 0;
            let (x, y) = p.at(f, k1, keep_h * z);
            lit_window(&mut p, x as i32 - 1, y as i32, 3, 9, lit, keep_h * z);
            let (x, y) = p.at(k1, f, keep_h * z);
            lit_window(&mut p, x as i32 - 1, y as i32, 3, 9, lit && j != 1, keep_h * z);
        }
    }
    let (fx, fy) = p.at((k0 + k1) * 0.5, (k0 + k1) * 0.5, keep_h);
    p.line((fx, fy), (fx, fy - 40.0), IRON, keep_h + 40.0);
    let (red, cream) = (palette::rgb(0x9a, 0x2a, 0x2a), palette::rgb(0xe8, 0xdc, 0xc0));
    let flag = if hash(seed, 9) % 2 == 0 { (red, cream) } else { (palette::rgb(0x2c, 0x4a, 0x7a), cream) };
    for dx in 1..20 {
        let h = 10 - dx / 2;
        for dy in 0..h.max(1) {
            let c = if dy < h / 2 { flag.0 } else { flag.1 };
            p.put(fx as i32 + dx, (fy - 39.0) as i32 + dy + dx / 5, c, keep_h + 36.0);
        }
    }
    p.tower(b, a, tr, 0.0, tow_h, &st);
    p.cone(b, a, tr, tow_h, 54.0, SLATE);
    p.tower(a, b, tr, 0.0, tow_h, &st);
    p.cone(a, b, tr, tow_h, 54.0, SLATE);
    p.block(a, b - 0.2, b, b, 0.0, wall_h, &st, palette::shade(STONE, 1.05));
    p.block(b - 0.2, a, b, b, 0.0, wall_h, &st, palette::shade(STONE, 1.05));
    for i in 0..17 {
        let t = i as f32 / 16.0;
        if i % 2 == 0 {
            let u = a + (b - a) * t;
            p.block(u - 0.05, b - 0.2, u + 0.05, b, wall_h, wall_h + 7.0, &st, palette::shade(STONE, 1.08));
            p.block(b - 0.2, u - 0.05, b, u + 0.05, wall_h, wall_h + 7.0, &st, palette::shade(STONE, 1.08));
        }
    }
    // The gate in the left wall: a dark arch, a timber door, two torches.
    let (gx, gy) = p.at(2.0, b, 0.0);
    for dx in -8i32..=8 {
        let top = 36 - (dx * dx) / 6;
        for z in 0..top.max(0) {
            let c = if z < top - 3 && dx.abs() < 8 { palette::shade(TIMBER, if dx % 3 == 0 { 0.8 } else { 1.0 }) } else { palette::rgb(0x2a, 0x26, 0x24) };
            p.put(gx as i32 + dx, (gy + dx as f32 * 0.5) as i32 - z, c, z as f32);
        }
    }
    for dx in [-13, 13] {
        let x = gx as i32 + dx;
        let y = (gy + dx as f32 * 0.5) as i32 - 28;
        p.put(x, y + 3, IRON, 26.0);
        for d in 0..3 {
            p.lamp(x, y + d, palette::rgb(0xff, 0xa8, 0x40), palette::rgb(0x8a, 0x6a, 0x3a), 28.0);
        }
    }
    p.tower(b, b, tr + 0.04, 0.0, tow_h + 10.0, &st);
    p.cone(b, b, tr + 0.04, tow_h + 10.0, 58.0, SLATE);
    for z in [0.45f32, 0.72] {
        let (wx, wy) = p.at(b - 0.25, b + 0.25, tow_h * z);
        lit_window(&mut p, wx as i32 - 1, wy as i32, 3, 8, true, tow_h * z);
    }
}

/// A window `w` x `h` px whose bottom-left is at `(x, y)`: lit (emissive at
/// night, a warm glass by day) or dark.
fn lit_window(p: &mut Pen, x: i32, y: i32, w: i32, h: i32, lit: bool, depth: f32) {
    let dark = palette::rgb(0x22, 0x20, 0x24);
    for dy in 0..h {
        for dx in 0..w {
            if lit {
                p.lamp(x + dx, y - dy, if dy > h - 3 { palette::rgb(0xff, 0xe0, 0x9a) } else { WARM }, palette::rgb(0x3a, 0x34, 0x30), depth);
            } else {
                p.put(x + dx, y - dy, dark, depth);
            }
        }
    }
}

/// The village's keep: a palisade of sharpened logs round the mound, and a
/// square timber tower on it with a lit window and a pennant.
fn motte(s: &mut Sprite, seed: u64, night: bool) {
    let th = 11.0 * PX_M;
    canvas(s, 4, th + 70.0, 14.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let log = |x: i32, z: i32| {
        let c = if x % 3 == 0 { palette::shade(TIMBER, 0.78) } else { TIMBER };
        if z % 11 == 0 { palette::shade(c, 0.9) } else { c }
    };
    // The mound.
    let (cx, cy) = p.at(2.0, 2.0, 0.0);
    p.blob(cx, cy - 6.0, 70.0, 30.0, palette::rgb(0x7a, 0x9a, 0x4a), palette::rgb(0x62, 0x84, 0x3c), palette::rgb(0x4e, 0x6a, 0x30), 6.0);
    // Back palisade, the tower, then the front palisade.
    let ph = 3.2 * PX_M;
    p.block(0.4, 0.4, 3.6, 0.55, 0.0, ph, &log, palette::shade(TIMBER, 1.1));
    p.block(0.4, 0.4, 0.55, 3.6, 0.0, ph, &log, palette::shade(TIMBER, 1.1));
    p.block(1.5, 1.5, 2.5, 2.5, 10.0, th, &log, palette::shade(TIMBER, 1.1));
    let r = th;
    let pts = [p.at(1.4, 1.4, r), p.at(2.6, 1.4, r), p.at(2.6, 2.6, r), p.at(1.4, 2.6, r)];
    let _ = pts;
    p.cone(2.0, 2.0, 0.6, r, 34.0, palette::rgb(0xa8, 0x8a, 0x52));
    let (x, y) = p.at(2.0, 2.5, th * 0.62);
    lit_window(&mut p, x as i32 - 1, y as i32, 3, 8, true, th * 0.62);
    let (fx, fy) = p.at(2.0, 2.0, r + 34.0);
    p.line((fx, fy), (fx, fy - 20.0), IRON, r + 54.0);
    let c = if hash(seed, 9) % 2 == 0 { palette::rgb(0x9a, 0x2a, 0x2a) } else { palette::rgb(0x2c, 0x4a, 0x7a) };
    for dx in 1..12 {
        for dy in 0..(6 - dx / 2).max(1) {
            p.put(fx as i32 + dx, (fy - 19.0) as i32 + dy, c, r + 50.0);
        }
    }
    p.block(0.4, 3.45, 3.6, 3.6, 0.0, ph, &log, palette::shade(TIMBER, 1.1));
    p.block(3.45, 0.4, 3.6, 3.6, 0.0, ph, &log, palette::shade(TIMBER, 1.1));
    // Pointed log tops along the front.
    for k in 0..32 {
        let t = 0.4 + k as f32 * 0.1;
        for (u, v) in [(t, 3.6), (3.6, t)] {
            let (x, y) = p.at(u, v, ph);
            p.put(x as i32, y as i32 - 1, palette::shade(TIMBER, 1.15), ph + 2.0);
            p.put(x as i32, y as i32 - 2, palette::shade(TIMBER, 1.15), ph + 3.0);
        }
    }
    // Torches by the gap that is the gate.
    let (gx, gy) = p.at(2.0, 3.6, 0.0);
    for z in 0..22 {
        for dx in -6..=6 {
            p.put(gx as i32 + dx, (gy + dx as f32 * 0.5) as i32 - z, palette::rgb(0x3a, 0x30, 0x26), z as f32);
        }
    }
    for dx in [-10, 10] {
        for d in 0..3 {
            p.lamp(gx as i32 + dx, (gy + dx as f32 * 0.5) as i32 - 28 + d, palette::rgb(0xff, 0xa8, 0x40), palette::rgb(0x8a, 0x6a, 0x3a), 28.0);
        }
    }
}

/// A stone tower mill: a tapering drum, a timber cap and four lattice sails.
fn windmill(s: &mut Sprite, seed: u64, night: bool) {
    let h = 10.0 * PX_M;
    canvas(s, 1, h + 70.0, 46.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let base = palette::rgb(0xe2, 0xda, 0xc8);
    // The drum: one smooth taper (round 5: three stacked drums left a jog and
    // a pale ring at each joint, the seam). Each row of courses is its own
    // ring, its radius easing from 0.36 at the foot to 0.28 under the cap.
    {
        let (cx, cy) = p.at(0.5, 0.5, 0.0);
        let r_at = |z: f32| 0.36 - 0.08 * (z / h);
        let n = (r_at(0.0) * hw() * std::f32::consts::SQRT_2).round() as i32;
        for z in 0..h as i32 {
            let r = r_at(z as f32);
            let rx = r * hw() * std::f32::consts::SQRT_2;
            let ry = r * hh() * std::f32::consts::SQRT_2;
            let m = rx.round() as i32;
            for dx in -m..=m {
                let t = dx as f32 / rx;
                if t.abs() > 1.0 {
                    continue;
                }
                let front = ry * (1.0 - t * t).sqrt();
                let x = dx + n;
                let c = if z.rem_euclid(9) == 0 {
                    palette::shade(base, 0.86)
                } else if (x + z / 9 * 4) % 13 == 0 {
                    palette::shade(base, 0.9)
                } else {
                    base
                };
                let k = 1.06 - (t + 1.0) * 0.16;
                let (px, py) = ((cx + dx as f32).round() as i32, (cy + front - z as f32).round() as i32);
                // And the pixel above: rounding the taper ring by ring left
                // pinholes; the next ring paints over it where it reaches.
                p.put(px, py - 1, palette::shade(c, k), z as f32);
                p.put(px, py, palette::shade(c, k), z as f32);
            }
        }
        // The drum's top under the cap.
        let r = r_at(h);
        let (rx, ry) = (r * hw() * std::f32::consts::SQRT_2, r * hh() * std::f32::consts::SQRT_2);
        let pts: Vec<(f32, f32)> = (0..16)
            .map(|i| {
                let a = i as f32 / 16.0 * std::f32::consts::TAU;
                (cx + rx * a.cos(), cy + ry * a.sin() - h)
            })
            .collect();
        p.poly(&pts, palette::shade(base, 1.08), h, render::snow::FLAT);
    }
    // A door and a small lit window.
    let (dx, dy) = p.at(0.5, 0.86, 0.0);
    for z in 0..20 {
        for x in -3..=3 {
            p.put(dx as i32 + x, dy as i32 - z, if z > 17 { palette::shade(TIMBER, 0.7) } else { TIMBER }, z as f32);
        }
    }
    let (wx, wy) = p.at(0.5, 0.82, h * 0.6);
    for z in 0..5 {
        p.lamp(wx as i32, wy as i32 - z, WARM, palette::rgb(0x2a, 0x26, 0x24), h * 0.6);
        p.lamp(wx as i32 + 1, wy as i32 - z, WARM, palette::rgb(0x2a, 0x26, 0x24), h * 0.6);
    }
    // The cap: a timber boat roof.
    p.cone(0.5, 0.5, 0.3, h, 22.0, palette::rgb(0x5a, 0x3e, 0x2a));
    // The sails turn: the scene draws them per frame round the hub on the
    // front of the cap (`render::theme::draw_sails`). The hub's iron boss:
    let (hx, hy) = p.at(0.62, 0.78, h + 6.0);
    let _ = seed;
    p.put(hx as i32, hy as i32, IRON, h + 22.0);
}

/// The great tree: a vast trunk with flaring roots and a crown of many leaf
/// clumps, about three times a common oak. Lanterns hang in it, and at night
/// small soft lights drift in the crown (the motion pass adds the drift).
fn great_tree(s: &mut Sprite, seed: u64, night: bool) {
    let h = 32.0 * PX_M;
    canvas(s, 2, h + 20.0, 70.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let bark = palette::rgb(0x5a, 0x44, 0x30);
    // Kept above the kit's night floor (a pixel darker than 74 is swapped for
    // the sky's colour at night, which striped the trunk).
    let bark_d = palette::rgb(0x54, 0x40, 0x2c);
    let bark_l = palette::rgb(0x76, 0x5a, 0x40);
    let (bx, by) = p.at(1.0, 1.0, 0.0);
    let trunk_top = h * 0.45;
    // Roots flaring out over the ground.
    for k in 0..7 {
        let a = k as f32 / 7.0 * std::f32::consts::TAU + (hash(seed, k) % 100) as f32 / 100.0;
        let (ex, ey) = (bx + a.cos() * 34.0, by + a.sin() * 15.0);
        for w in -2..=2 {
            p.line((bx + w as f32, by - 10.0), (ex, ey), if w < 0 { bark_l } else { bark_d }, 4.0);
        }
    }
    // The trunk: wide at the foot, narrowing, with bark grooves.
    for z in 0..trunk_top as i32 {
        let t = z as f32 / trunk_top;
        let half = (26.0 - t * 9.0 + (1.0 - t).powi(4) * 14.0).round() as i32;
        for dx in -half..=half {
            let groove = (dx + (z / 9) % 3).rem_euclid(5) == 0;
            let k = dx as f32 / half as f32;
            let c = if groove { bark_d } else if k < -0.4 { bark_l } else if k > 0.45 { bark_d } else { bark };
            p.put(bx as i32 + dx, by as i32 - z, c, z as f32);
        }
    }
    // Boughs.
    for k in 0..5 {
        let a = -std::f32::consts::FRAC_PI_2 + (k as f32 - 2.0) * 0.55;
        let z0 = trunk_top * (0.75 + 0.05 * k as f32);
        let (sx, sy) = (bx, by - z0);
        let (ex, ey) = (bx + a.cos() * 52.0, by - z0 + a.sin() * 44.0);
        for w in -5..=5 {
            p.line((sx + w as f32 * 1.6, sy), (ex + w as f32 * 0.4, ey), if w < -1 { bark_l } else if w > 2 { bark_d } else { bark }, z0 + 20.0);
        }
    }
    // The crown: leaf clumps, back to front, in three greens (and a fourth,
    // deeper green for the clumps low and behind).
    let greens = [
        (palette::rgb(0x7e, 0xae, 0x4e), palette::rgb(0x58, 0x8a, 0x3a), palette::rgb(0x3a, 0x62, 0x2c)),
        (palette::rgb(0x72, 0xa6, 0x48), palette::rgb(0x4e, 0x80, 0x34), palette::rgb(0x34, 0x5a, 0x28)),
    ];
    let (ccx, ccy) = (bx, by - h * 0.68);
    let mut clumps: Vec<(f32, f32, f32, usize)> = Vec::new();
    for k in 0..90u64 {
        let r1 = (hash(seed, 100 + k) % 1000) as f32 / 1000.0;
        let r2 = (hash(seed, 300 + k) % 1000) as f32 / 1000.0;
        let r3 = (hash(seed, 500 + k) % 1000) as f32 / 1000.0;
        let a = r1 * std::f32::consts::TAU;
        let d = r2.sqrt();
        let x = ccx + a.cos() * d * 118.0;
        let y = ccy + a.sin() * d * 74.0 + (1.0 - d) * -10.0;
        clumps.push((x, y, 14.0 + r3 * 14.0, (k % 2) as usize));
    }
    // Back to front: higher on screen first.
    clumps.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
    for &(x, y, r, g) in &clumps {
        let (l, m, d) = greens[g];
        let depth = (by - y).max(0.0);
        p.blob(x, y, r, r * 0.78, l, m, d, depth);
    }
    // Lanterns hanging under the crown, and soft lights at night.
    for k in 0..9u64 {
        let r1 = (hash(seed, 700 + k) % 1000) as f32 / 1000.0;
        let r2 = (hash(seed, 800 + k) % 1000) as f32 / 1000.0;
        let x = ccx + (r1 - 0.5) * 200.0;
        let y = ccy + 30.0 + r2 * 40.0;
        let depth = (by - y).max(0.0);
        p.put(x as i32, y as i32 - 3, IRON, depth);
        p.lamp(x as i32, y as i32 - 2, WARM, palette::rgb(0x9a, 0x7a, 0x4a), depth);
        p.lamp(x as i32, y as i32 - 1, WARM, palette::rgb(0x8a, 0x6a, 0x3a), depth);
    }
    if night {
        for k in 0..40u64 {
            let r1 = (hash(seed, 900 + k) % 1000) as f32 / 1000.0;
            let r2 = (hash(seed, 1000 + k) % 1000) as f32 / 1000.0;
            let a = r1 * std::f32::consts::TAU;
            let x = ccx + a.cos() * r2.sqrt() * 110.0;
            let y = ccy + a.sin() * r2.sqrt() * 68.0;
            let c = if k % 3 == 0 { WARM } else { MAGIC };
            p.lamp(x as i32, y as i32, c, c, (by - y).max(0.0));
        }
    }
}

/// Old ruins: a broken arcade of columns (some fallen), one standing arch,
/// fallen blocks, moss.
fn ruins(s: &mut Sprite, seed: u64) {
    let h = 7.0 * PX_M;
    canvas(s, 2, h + 20.0, 10.0);
    let mut p = Pen { s, night: false, o: (0.0, 0.0) };
    let st = |x: i32, z: i32| {
        let c = ashlar(OLD_STONE, x, z);
        if (x * 7 + z * 3).rem_euclid(17) < 2 && z < 30 { MOSS } else { c }
    };
    // A back wall stub with a broken top.
    for i in 0..6 {
        let u = 0.2 + i as f32 * 0.28;
        let top = h * (0.35 + (hash(seed, i) % 60) as f32 / 100.0);
        p.block(u, 0.2, u + 0.28, 0.42, 0.0, top, &st, palette::shade(OLD_STONE, 1.08));
    }
    // The arcade: columns along v = 1.3.
    for i in 0..5 {
        let u = 0.3 + i as f32 * 0.36;
        let broken = hash(seed, 20 + i) % 3 == 0;
        let top = if broken { h * 0.3 } else { h * 0.82 };
        p.tower(u, 1.3, 0.09, 0.0, top, &|x, z| if z % 12 == 0 { palette::shade(OLD_STONE, 0.84) } else { st(x, z) });
    }
    // One surviving arch over the middle pair.
    let (ax, ay) = p.at(1.02, 1.3, h * 0.82);
    for dx in -14i32..=14 {
        let lift = ((1.0 - (dx as f32 / 14.0).powi(2)).max(0.0)).sqrt() * 10.0;
        for t in 0..6 {
            p.put(ax as i32 + dx, (ay + dx as f32 * 0.5 - lift) as i32 - t, palette::shade(OLD_STONE, if t == 5 { 1.08 } else { 1.0 }), h);
        }
    }
    // Fallen blocks in the grass.
    for i in 0..6 {
        let u = 0.2 + (hash(seed, 40 + i) % 160) as f32 / 100.0;
        let v = 1.45 + (hash(seed, 50 + i) % 40) as f32 / 100.0;
        p.block(u, v, u + 0.16, v + 0.1, 0.0, 7.0, &st, palette::shade(OLD_STONE, 1.06));
    }
}

/// A ring of standing stones, two pairs with lintels; small glowing marks of
/// our own design on the stones at night.
fn stone_ring(s: &mut Sprite, seed: u64, night: bool) {
    let h = 4.0 * PX_M;
    canvas(s, 2, h + 20.0, 6.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let grey = palette::rgb(0x9a, 0x98, 0x90);
    let mut stones: Vec<(f32, f32, f32)> = (0..10)
        .map(|i| {
            let a = i as f32 / 10.0 * std::f32::consts::TAU;
            (1.0 + a.cos() * 0.72, 1.0 + a.sin() * 0.72, h * (0.7 + (hash(seed, i) % 30) as f32 / 100.0))
        })
        .collect();
    stones.sort_by(|a, b| (a.0 + a.1).partial_cmp(&(b.0 + b.1)).unwrap());
    for (i, &(u, v, top)) in stones.iter().enumerate() {
        let lichen = |x: i32, z: i32| {
            if (x * 5 + z * 7).rem_euclid(23) < 2 {
                palette::rgb(0xa8, 0xb0, 0x6a)
            } else if z.rem_euclid(13) == 0 {
                palette::shade(grey, 0.9)
            } else {
                grey
            }
        };
        p.block(u - 0.08, v - 0.05, u + 0.08, v + 0.05, 0.0, top, &lichen, palette::shade(grey, 1.08));
        // A glowing mark on the stone's front face (abstract: a dot over a bar).
        let (x, y) = p.at(u, v + 0.05, top * 0.55);
        let mark = palette::rgb(0x6a, 0x6a, 0x66);
        p.lamp(x as i32, y as i32 - 3, MAGIC, mark, top * 0.55);
        if i % 2 == 0 {
            for d in -1..=1 {
                p.lamp(x as i32 + d, y as i32, MAGIC, mark, top * 0.55);
            }
        } else {
            p.lamp(x as i32, y as i32, MAGIC, mark, top * 0.55);
            p.lamp(x as i32, y as i32 + 1, MAGIC, mark, top * 0.55);
        }
    }
}

/// Market stalls (or the megacity's night market): three stalls with striped
/// awnings, goods on the counters; the night market has dark tarps and strings
/// of coloured lanterns.
fn market(s: &mut Sprite, seed: u64, night: bool, neon: bool) {
    canvas(s, 2, 50.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    market_at(&mut p, seed, neon);
}

fn market_at(p: &mut Pen, seed: u64, neon: bool) {
    let night = p.night;
    let _ = night;
    let stripes: [(Color, Color); 3] = if neon {
        [
            (palette::rgb(0x2a, 0x2c, 0x34), palette::rgb(0x3a, 0x3c, 0x46)),
            (palette::rgb(0x3a, 0x24, 0x3e), palette::rgb(0x2a, 0x1e, 0x2e)),
            (palette::rgb(0x1e, 0x3a, 0x42), palette::rgb(0x26, 0x2a, 0x30)),
        ]
    } else {
        [
            (palette::rgb(0xb8, 0x42, 0x3a), palette::rgb(0xf0, 0xe8, 0xdc)),
            (palette::rgb(0x4a, 0x7a, 0x4a), palette::rgb(0xe8, 0xdc, 0xb4)),
            (palette::rgb(0x3a, 0x5a, 0x8a), palette::rgb(0xf0, 0xec, 0xe4)),
        ]
    };
    let goods: [Color; 4] = if neon {
        [palette::rgb(0xe0, 0x6a, 0x3a), palette::rgb(0xd8, 0xd0, 0x6a), palette::rgb(0x8a, 0xc0, 0xd0), palette::rgb(0xc0, 0x4a, 0x8a)]
    } else {
        [palette::rgb(0xc0, 0x3a, 0x2a), palette::rgb(0x7a, 0xb0, 0x4a), palette::rgb(0xc8, 0x94, 0x4a), palette::rgb(0xe0, 0xb0, 0x3a)]
    };
    let spots = [(0.25f32, 0.3f32), (1.15, 0.45), (0.55, 1.2)];
    for (i, &(u, v)) in spots.iter().enumerate() {
        let (a, b) = stripes[(i + hash(seed, 1) as usize) % 3];
        let top = 2.4 * PX_M;
        // Posts.
        for (du, dv) in [(0.0, 0.0), (0.6, 0.0), (0.0, 0.4), (0.6, 0.4)] {
            let (x, y) = p.at(u + du, v + dv, 0.0);
            p.line((x, y), (x, y - top), palette::rgb(0x5a, 0x48, 0x36), top);
        }
        // The counter with goods.
        p.block(u + 0.05, v + 0.25, u + 0.55, v + 0.4, 0.0, 9.0, &|_, _| palette::rgb(0x8a, 0x6a, 0x48), palette::rgb(0x9a, 0x7a, 0x56));
        for k in 0..10 {
            let (x, y) = p.at(u + 0.08 + k as f32 * 0.045, v + 0.32, 10.0);
            p.put(x as i32, y as i32, goods[(k + i) % 4], 10.0);
            p.put(x as i32 + 1, y as i32, goods[(k + i) % 4], 10.0);
        }
        // The awning: a sloped roof, striped along u.
        let pts = [p.at(u - 0.05, v - 0.05, top + 6.0), p.at(u + 0.65, v - 0.05, top + 6.0), p.at(u + 0.65, v + 0.5, top - 2.0), p.at(u - 0.05, v + 0.5, top - 2.0)];
        p.poly(&pts, a, top, render::snow::SLOPE_GENTLE);
        let (x0, _) = p.at(u - 0.05, v + 0.5, 0.0);
        let (x1, _) = p.at(u + 0.65, v + 0.5, 0.0);
        let (_, y0) = p.at(u - 0.05, v + 0.5, top - 2.0);
        for x in x0 as i32..x1 as i32 {
            if ((x - x0 as i32) / 4) % 2 == 0 {
                continue;
            }
            // Recolour the stripe columns on the awning.
            for y in (y0 - 40.0) as i32..(y0 + 30.0) as i32 {
                if x >= 0 && y >= 0 && (x as usize) < p.s.w && (y as usize) < p.s.h {
                    let i2 = y as usize * p.s.w + x as usize;
                    if p.s.px[i2] & 0x00FF_FFFF == a & 0x00FF_FFFF {
                        p.s.px[i2] = (b & 0x00FF_FFFF) | OPAQUE;
                    }
                }
            }
        }
        // A valance edge.
        let (vx0, vy0) = p.at(u - 0.05, v + 0.5, top - 2.0);
        let (vx1, vy1) = p.at(u + 0.65, v + 0.5, top - 2.0);
        p.line((vx0, vy0 + 1.0), (vx1, vy1 + 1.0), palette::shade(a, 0.7), top);
    }
    // Lantern strings between the stalls.
    let lights: [Color; 4] = if neon {
        [palette::rgb(0xff, 0x3a, 0xb4), palette::rgb(0x30, 0xf0, 0xff), palette::rgb(0xff, 0xb0, 0x2e), palette::rgb(0x9c, 0xff, 0x3a)]
    } else {
        [WARM, WARM, palette::rgb(0xff, 0xd8, 0x8a), WARM]
    };
    let ends = [((0.25f32, 0.3f32), (1.75f32, 0.45f32)), ((0.25, 0.7), (0.55, 1.6))];
    for (k, &((u0, v0), (u1, v1))) in ends.iter().enumerate() {
        let (a, b) = (p.at(u0, v0, 2.4 * PX_M + 4.0), p.at(u1, v1, 2.4 * PX_M + 4.0));
        let n = 24;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let sag = (t * (1.0 - t)) * 18.0;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t + sag);
            if i % 3 == 0 {
                let c = lights[(i / 3 + k) % 4];
                p.lamp(x as i32, y as i32, c, palette::shade(c, 0.55), 2.4 * PX_M);
            } else {
                p.put(x as i32, y as i32, IRON, 2.4 * PX_M);
            }
        }
    }
}

const STEEL: Color = palette::rgb(0x5a, 0x5e, 0x66);
const STEEL_D: Color = palette::rgb(0x3a, 0x3c, 0x42);
const HOLO: Color = palette::rgb(0x5f, 0xf0, 0xff);
const PINK: Color = palette::rgb(0xff, 0x5a, 0xc8);

/// A hologram pylon: a slim mast with an emitter ring, and a figure of light
/// above it drawn in scan lines (every other row), an abstract fish or a
/// turning diamond. Opaque lines, never half-alpha.
fn holo_pylon(s: &mut Sprite, seed: u64, night: bool) {
    let h = 22.0 * PX_M;
    canvas(s, 1, h + 80.0, 30.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    holo_pylon_at(&mut p, seed, true);
}

fn holo_pylon_at(p: &mut Pen, seed: u64, figure: bool) {
    let night = p.night;
    let _ = night;
    let h = 22.0 * PX_M;
    p.block(0.38, 0.38, 0.62, 0.62, 0.0, 10.0, &|_, z| if z % 5 == 0 { STEEL_D } else { STEEL }, palette::shade(STEEL, 1.08));
    p.tower(0.5, 0.5, 0.05, 10.0, h, &|_, z| if z % 14 == 0 { STEEL_D } else { STEEL });
    // The emitter ring.
    let (cx, cy) = p.at(0.5, 0.5, h);
    for dx in -7i32..=7 {
        let y = (cy + ((1.0 - (dx as f32 / 7.0).powi(2)).max(0.0)).sqrt() * 3.0) as i32;
        p.put(cx as i32 + dx, y, STEEL_D, h);
        p.lamp(cx as i32 + dx, y - 1, HOLO, palette::rgb(0x6a, 0x9a, 0xa4), h);
    }
    // Beacon.
    p.lamp(cx as i32, cy as i32 - 4, palette::rgb(0xff, 0x40, 0x40), palette::rgb(0x8a, 0x30, 0x30), h + 4.0);
    // The figure (round 2: on a plaza the scene animates it instead).
    if !figure {
        return;
    }
    // The figure: scan lines every other row.
    let fig_c = if hash(seed, 2) % 2 == 0 { HOLO } else { PINK };
    let day_c = palette::mix(fig_c, palette::rgb(0xd0, 0xe8, 0xf0), 0.6);
    let fish = hash(seed, 3) % 2 == 0;
    let (fx, fy) = (cx, cy - 34.0);
    for dy in -26i32..=26 {
        if dy.rem_euclid(2) == 1 {
            continue;
        }
        let half = if fish {
            // A fish: an ellipse body with a forked tail.
            let body = (1.0 - (dy as f32 / 14.0).powi(2)).max(0.0).sqrt() * 22.0;
            body as i32
        } else {
            26 - dy.abs()
        };
        for dx in -half..=half {
            let edge = dx.abs() == half || (dx + dy).rem_euclid(9) == 0;
            if fish && dy.abs() > 14 {
                continue;
            }
            if !edge && (dx.rem_euclid(3) != 0) {
                continue;
            }
            let c = if p.night { fig_c } else { day_c };
            if p.night {
                p.lamp(fx as i32 + dx, fy as i32 + dy, c, c, h + 34.0);
            } else {
                p.put(fx as i32 + dx, fy as i32 + dy, c, h + 34.0);
            }
        }
        if fish && dy.abs() <= 10 {
            // The tail.
            let tx = fx as i32 + 22 + (10 - dy.abs()) / 2;
            for k in 0..4 {
                let c = if p.night { fig_c } else { day_c };
                if p.night {
                    p.lamp(tx + k, fy as i32 + dy, c, c, h + 34.0);
                } else {
                    p.put(tx + k, fy as i32 + dy, c, h + 34.0);
                }
            }
        }
    }
}

/// A neon billboard: two steel legs and a board facing front-left, with
/// abstract glyph rows and a simple shape (circle, wave); no text or logo.
fn billboard(s: &mut Sprite, seed: u64, night: bool) {
    let h = 15.0 * PX_M;
    canvas(s, 1, h + 20.0, 40.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    billboard_at(&mut p, seed, true);
}

fn billboard_at(p: &mut Pen, seed: u64, face: bool) {
    let night = p.night;
    let _ = night;
    let h = 15.0 * PX_M;
    for u in [0.25f32, 0.75] {
        p.tower(u, 0.5, 0.05, 0.0, h * 0.62, &|_, z| if z % 10 == 0 { STEEL_D } else { STEEL });
    }
    // The board: a slab along v = 0.55 from u = -0.3 to 1.3.
    let (u0, u1, v) = (-0.3f32, 1.3f32, 0.55f32);
    let (z0, z1) = (h * 0.62, h);
    p.block(u0, v - 0.06, u1, v, z0, z1, &|_, _| palette::rgb(0x1a, 0x18, 0x22), palette::rgb(0x2a, 0x28, 0x30));
    let accents = [palette::rgb(0xff, 0x3a, 0xb4), palette::rgb(0x30, 0xf0, 0xff), palette::rgb(0x9c, 0xff, 0x3a), palette::rgb(0xff, 0xb0, 0x2e)];
    let a = accents[(hash(seed, 1) % 4) as usize];
    let b = accents[(hash(seed, 2) % 4) as usize];
    let (sx0, gy0) = p.at(u0, v, 0.0);
    let (sx1, _) = p.at(u1, v, 0.0);
    let width = (sx1 - sx0) as i32;
    let tall = (z1 - z0) as i32;
    for col in 0..width {
        let gy = gy0 + col as f32 * 0.5;
        for zz in 0..tall {
            let x = sx0 as i32 + col;
            let y = (gy - z0 - zz as f32) as i32;
            // The frame.
            let frame = col == 1 || col == width - 2 || zz == 1 || zz == tall - 2;
            // The shape on the left third: a ring.
            let (rx, rz) = (col - width / 6, zz - tall / 2);
            let ring = {
                let d = rx * rx + rz * rz * 2;
                let r = (tall / 3).pow(2);
                d <= r && d >= r - tall
            };
            // Glyph rows on the right: 3x5 cells from the hash.
            let glyph = if col > width / 3 + 2 && col < width - 4 && zz > 4 && zz < tall - 4 {
                let cell = ((col - width / 3) / 4) as u64;
                let row = ((zz - 4) / 7) as u64;
                let gx = (col - width / 3) % 4;
                let gz = (zz - 4) % 7;
                gx < 3 && gz < 5 && (hash(seed ^ row, cell) >> (gz * 3 + gx)) & 1 == 1
            } else {
                false
            };
            if frame || (face && ring) {
                p.lamp(x, y, a, palette::shade(a, 0.7), z0 + zz as f32);
            } else if face && glyph {
                p.lamp(x, y, b, palette::shade(b, 0.7), z0 + zz as f32);
            }
        }
    }
}

/// A landing pad on legs with a lit ring and a parked flyer.
fn sky_pad(s: &mut Sprite, seed: u64, night: bool) {
    let h = 4.0 * PX_M;
    canvas(s, 2, h + 40.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    sky_pad_at(&mut p, seed);
}

fn sky_pad_at(p: &mut Pen, seed: u64) {
    let night = p.night;
    let _ = night;
    let h = 4.0 * PX_M;
    for (u, v) in [(0.3f32, 0.3f32), (1.7, 0.3), (0.3, 1.7), (1.7, 1.7)] {
        p.tower(u, v, 0.05, 0.0, h, &|_, z| if z % 8 == 0 { STEEL_D } else { STEEL });
    }
    p.block(0.15, 0.15, 1.85, 1.85, h - 4.0, h, &|_, _| STEEL, palette::rgb(0x4a, 0x4c, 0x54));
    // The ring of lights.
    for k in 0..24 {
        let a = k as f32 / 24.0 * std::f32::consts::TAU;
        let (x, y) = p.at(1.0 + a.cos() * 0.62, 1.0 + a.sin() * 0.62, h);
        p.lamp(x as i32, y as i32, HOLO, palette::rgb(0x8a, 0xa8, 0xb0), h);
    }
    // A parked flyer: a teardrop body, a canopy and a glowing underside.
    let body = if hash(seed, 1) % 2 == 0 { palette::rgb(0xc8, 0x3a, 0x4a) } else { palette::rgb(0xd8, 0xd4, 0xcc) };
    let (x, y) = p.at(1.0, 1.0, h + 6.0);
    p.blob(x, y, 14.0, 6.0, palette::shade(body, 1.1), body, palette::shade(body, 0.72), h + 6.0);
    p.blob(x - 3.0, y - 3.0, 6.0, 3.0, palette::rgb(0x8a, 0xc8, 0xe8), palette::rgb(0x4a, 0x6a, 0x8a), palette::rgb(0x2a, 0x3a, 0x5a), h + 9.0);
    for dx in -8..=8 {
        p.lamp(x as i32 + dx, y as i32 + 5, HOLO, palette::rgb(0x3a, 0x3c, 0x44), h + 1.0);
    }
}


// ---------------------------------------------------------------------------
// Stage 3: the walled city and the adventure realm.

const GREY: Color = palette::rgb(0xb4, 0xae, 0xa0);
const DARK: Color = palette::rgb(0x2a, 0x26, 0x24);
const OAK: Color = palette::rgb(0x8a, 0x62, 0x3c);
const TORCH: Color = palette::rgb(0xff, 0xa8, 0x40);

/// A torch on a bracket: three lit pixels over an iron stub.
fn torch(p: &mut Pen, x: i32, y: i32, depth: f32) {
    p.put(x, y + 3, IRON, depth);
    for d in 0..3 {
        p.lamp(x, y + d, TORCH, palette::rgb(0x8a, 0x6a, 0x3a), depth);
    }
}

/// One tile of the walled city's great ring wall: a thick curtain of grey
/// ashlar (6 m in the village, 11 m in the town, 13 m in the city), a
/// crenellated walk, arrow slits lit at night, a square bastion with a
/// brazier at the ends and every ninth tile, and at a gate a tall gatehouse
/// with a deep arch, a portcullis and torches. In the city, cannons stand on
/// the walk, their muzzles out through the merlons.
fn ring_wall(s: &mut Sprite, seed: u64, stage: u8, mask: u8, night: bool) {
    let wall_h = map::theme::RING_WALL_M[stage.min(2) as usize] * PX_M;
    let tow_h = wall_h + 4.5 * PX_M;
    let gate = mask & M_GATE != 0;
    canvas(s, 1, tow_h + 60.0, 16.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    // Weathered at the foot, cleaner up high; a string course at the walk.
    let st = |x: i32, z: i32| {
        let c = ashlar(GREY, x, z);
        if z < 9 { palette::shade(c, 0.88) } else if (z - wall_h as i32 + 8).abs() < 2 { palette::shade(GREY, 0.8) } else { c }
    };
    let top = palette::shade(GREY, 1.1);
    let (lo, hi) = (0.2f32, 0.8f32);
    let seg = |p: &mut Pen, bit: u8| match bit {
        2 => p.block(0.0, lo, 0.5, hi, 0.0, wall_h, &st, top),
        3 => p.block(lo, 0.0, hi, 0.5, 0.0, wall_h, &st, top),
        0 => p.block(0.5, lo, 1.0, hi, 0.0, wall_h, &st, top),
        _ => p.block(lo, 0.5, hi, 1.0, 0.0, wall_h, &st, top),
    };
    let merlons = |p: &mut Pen, bit: u8| {
        for k in 0..3 {
            let t = 0.06 + k as f32 * 0.16;
            for (edge_a, edge_b) in [(lo, lo + 0.1), (hi - 0.1, hi)] {
                let (u0, v0, u1, v1) = match bit {
                    2 => (t, edge_a, t + 0.09, edge_b),
                    0 => (0.5 + t, edge_a, 0.5 + t + 0.09, edge_b),
                    3 => (edge_a, t, edge_b, t + 0.09),
                    _ => (edge_a, 0.5 + t, edge_b, 0.5 + t + 0.09),
                };
                p.block(u0, v0, u1, v1, wall_h, wall_h + 8.0, &st, top);
            }
        }
    };
    let n = mask & 0xF;
    for bit in [2u8, 3, 0, 1] {
        if n & (1 << bit) != 0 {
            seg(&mut p, bit);
        }
    }
    if n == 0 || (n.count_ones() == 2 && n != 0b0101 && n != 0b1010) || n.count_ones() > 2 {
        // A corner (or a lone tile): the middle square, so the run turns.
        p.block(lo, lo, hi, hi, 0.0, wall_h, &st, top);
    }
    // Arrow slits on the two faces the camera sees, lit at night.
    for (k, bit) in [(0u64, 0u8), (1, 1)] {
        if n & (1 << bit) == 0 {
            continue;
        }
        let (u, v) = if bit == 0 { (0.75, hi) } else { (hi, 0.75) };
        let (x, y) = p.at(u, v, wall_h * 0.55);
        let lit = hash(seed ^ (mask as u64), k) % 3 != 0;
        for dy in 0..7 {
            if lit {
                p.lamp(x as i32, y as i32 - dy, WARM, DARK, wall_h * 0.55);
            } else {
                p.put(x as i32, y as i32 - dy, DARK, wall_h * 0.55);
            }
        }
    }
    for bit in [2u8, 3, 0, 1] {
        if n & (1 << bit) != 0 {
            merlons(&mut p, bit);
        }
    }
    if gate {
        // The gatehouse: a tall square block with a deep arch, a portcullis
        // half raised, two torches and a walk of merlons on top.
        let gh = tow_h + 12.0;
        p.block(0.1, 0.1, 0.9, 0.9, 0.0, gh, &st, top);
        for k in 0..5 {
            let t = 0.1 + k as f32 * 0.17;
            p.block(t, 0.8, t + 0.09, 0.9, gh, gh + 9.0, &st, top);
            p.block(0.8, t, 0.9, t + 0.09, gh, gh + 9.0, &st, top);
        }
        for (u, v, on_l) in [(0.5f32, 0.9f32, true), (0.9, 0.5, false)] {
            let (gx, gy) = p.at(u, v, 0.0);
            let slope = if on_l { 0.5 } else { -0.5 };
            for dx in -11i32..=11 {
                let tp = 52 - (dx * dx) / 5;
                for z in 0..tp.max(0) {
                    let grid = z % 6 == 0 || dx.rem_euclid(4) == 0;
                    let c = if z > tp - 24 && grid { IRON } else { DARK };
                    p.put(gx as i32 + dx, (gy + dx as f32 * slope) as i32 - z, c, z as f32);
                }
            }
            for dx in [-16, 16] {
                torch(&mut p, gx as i32 + dx, (gy + dx as f32 * slope) as i32 - 40, 40.0);
            }
        }
        let (wx, wy) = p.at(0.5, 0.9, gh * 0.75);
        lit_window(&mut p, wx as i32 - 1, wy as i32, 3, 9, true, gh * 0.75);
    } else if mask & M_TOWER != 0 {
        // A square bastion, a storey and a half above the walk, with a
        // brazier on its top.
        p.block(0.08, 0.08, 0.92, 0.92, 0.0, tow_h, &st, top);
        for k in 0..5 {
            let t = 0.08 + k as f32 * 0.18;
            p.block(t, 0.82, t + 0.1, 0.92, tow_h, tow_h + 9.0, &st, top);
            p.block(0.82, t, 0.92, t + 0.1, tow_h, tow_h + 9.0, &st, top);
        }
        for z in [0.45f32, 0.75] {
            let (wx, wy) = p.at(0.5, 0.92, tow_h * z);
            lit_window(&mut p, wx as i32 - 1, wy as i32, 2, 7, hash(seed, (z * 10.0) as u64) % 3 != 0, tow_h * z);
        }
        let (bx, by) = p.at(0.5, 0.5, tow_h + 2.0);
        for dx in -3..=3 {
            p.put(bx as i32 + dx, by as i32, IRON, tow_h + 2.0);
        }
        for dy in 1..6 {
            for dx in -(3 - dy / 2)..=(3 - dy / 2) {
                let c = if dy < 3 { palette::rgb(0xff, 0x90, 0x30) } else { palette::rgb(0xff, 0xd0, 0x70) };
                p.lamp(bx as i32 + dx, by as i32 - dy, c, palette::rgb(0x4a, 0x40, 0x38), tow_h + 4.0);
            }
        }
    } else if stage >= 2 && n.count_ones() == 2 && (n == 0b0101 || n == 0b1010) && hash(seed ^ mask as u64, 77) % 2 == 0 {
        // A cannon on the walk: a dark barrel on a timber carriage, its
        // muzzle out between the merlons on the camera's side.
        let along_x = n == 0b0101;
        let z = wall_h + 2.0;
        let (cu, cv) = (0.5f32, 0.5f32);
        p.block(cu - 0.1, cv - 0.1, cu + 0.1, cv + 0.1, wall_h, z + 3.0, &|_, _| OAK, palette::shade(OAK, 1.1));
        let (a, b) = if along_x { (p.at(cu, cv, z + 6.0), p.at(cu, hi + 0.08, z + 7.0)) } else { (p.at(cu, cv, z + 6.0), p.at(hi + 0.08, cv, z + 7.0)) };
        for w in 0..3 {
            p.line((a.0, a.1 - w as f32), (b.0, b.1 - w as f32), palette::rgb(0x30, 0x30, 0x34), z + 8.0);
        }
        p.put(b.0 as i32, b.1 as i32 - 1, palette::rgb(0x10, 0x10, 0x12), z + 9.0);
    }
    if stage == 0 {
        // The village's rings are still going up: a timber scaffold on the
        // front face.
        for k in 0..3 {
            let u = 0.25 + k as f32 * 0.25;
            let (x, y) = p.at(u, hi + 0.05, 0.0);
            p.line((x, y), (x, y - wall_h - 6.0), OAK, wall_h);
        }
        for z in [wall_h * 0.4, wall_h * 0.8] {
            let (a, b) = (p.at(0.15, hi + 0.05, z), p.at(0.85, hi + 0.05, z));
            p.line(a, b, OAK, z);
        }
    }
}

/// Walled fields inside the rings: a low dry-stone dyke round strips of
/// wheat, green crops and fresh plough (more ripe wheat later in the town's
/// life), and a scarecrow.
fn fields(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    canvas(s, 3, 3.0 * PX_M + 20.0, 6.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let wheat = palette::rgb(0xd8, 0xb8, 0x5a);
    let green = palette::rgb(0x6a, 0x9a, 0x3e);
    let soil = palette::rgb(0x7a, 0x5a, 0x3a);
    let strips = 6;
    for k in 0..strips {
        let (v0, v1) = (0.1 + k as f32 * 2.8 / strips as f32, 0.1 + (k + 1) as f32 * 2.8 / strips as f32);
        let pick = (hash(seed, k as u64) + stage as u64) % 4;
        let c = match pick {
            0 | 1 => wheat,
            2 => green,
            _ => soil,
        };
        let pts = [p.at(0.1, v0, 1.0), p.at(2.9, v0, 1.0), p.at(2.9, v1, 1.0), p.at(0.1, v1, 1.0)];
        p.poly(&pts, c, 1.0, render::snow::FLAT);
        // Furrows or rows along the strip.
        for r in 0..4 {
            let v = v0 + (v1 - v0) * (r as f32 + 0.5) / 4.0;
            let (a, b) = (p.at(0.15, v, 1.5), p.at(2.85, v, 1.5));
            let rc = match pick {
                0 | 1 => palette::shade(wheat, 0.86),
                2 => palette::shade(green, 0.78),
                _ => palette::shade(soil, 0.8),
            };
            p.line(a, b, rc, 1.5);
        }
    }
    // The dyke: low rough stone round all four sides, a gap on the front.
    let dyke = |x: i32, z: i32| if (x + z * 3) % 5 == 0 { palette::shade(OLD_STONE, 0.82) } else { OLD_STONE };
    let t = palette::shade(OLD_STONE, 1.06);
    p.block(0.0, 0.0, 3.0, 0.1, 0.0, 8.0, &dyke, t);
    p.block(0.0, 0.0, 0.1, 3.0, 0.0, 8.0, &dyke, t);
    p.block(2.9, 0.0, 3.0, 3.0, 0.0, 8.0, &dyke, t);
    p.block(0.0, 2.9, 1.2, 3.0, 0.0, 8.0, &dyke, t);
    p.block(1.8, 2.9, 3.0, 3.0, 0.0, 8.0, &dyke, t);
    // A scarecrow: a post, a crossbar, a straw hat.
    let (sx, sy) = p.at(1.6, 1.4, 0.0);
    p.line((sx, sy), (sx, sy - 22.0), TIMBER, 20.0);
    p.line((sx - 6.0, sy - 16.0), (sx + 6.0, sy - 16.0), palette::rgb(0x6a, 0x4a, 0x3a), 18.0);
    for dx in -3..=3 {
        p.put(sx as i32 + dx, sy as i32 - 22, palette::rgb(0xc8, 0xa8, 0x50), 22.0);
    }
    let (lx, ly) = p.at(1.5, 2.95, 9.0);
    p.lamp(lx as i32, ly as i32, WARM, palette::shade(OLD_STONE, 0.9), 9.0);
}

/// The bank hall: a stone hall with a low slate roof, a portico of four
/// columns under a plain pediment on its front, broad steps, a heavy
/// strongroom door banded in iron, and tall windows lit late.
fn bank_hall(s: &mut Sprite, seed: u64, night: bool) {
    let h = 9.0 * PX_M;
    canvas(s, 3, h + 70.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let sand = palette::rgb(0xe0, 0xd2, 0xb0);
    let st = |x: i32, z: i32| ashlar(sand, x, z);
    let top = palette::shade(sand, 1.08);
    let (u0, v0, u1, v1) = (0.35f32, 0.3f32, 2.65f32, 2.2f32);
    p.block(u0, v0, u1, v1, 0.0, h, &st, top);
    // The roof: a shallow hip of slate.
    let r = h;
    let rise = 26.0;
    let mu = (u0 + u1) * 0.5;
    let pts_l = [p.at(u0, v1, r), p.at(u1, v1, r), p.at(u1 - 0.4, (v0 + v1) * 0.5, r + rise), p.at(u0 + 0.4, (v0 + v1) * 0.5, r + rise)];
    p.poly(&pts_l, SLATE, r + rise * 0.5, render::snow::SLOPE_GENTLE);
    let pts_r = [p.at(u1, v0, r), p.at(u1, v1, r), p.at(u1 - 0.4, (v0 + v1) * 0.5, r + rise)];
    p.poly(&pts_r, palette::shade(SLATE, 0.8), r + rise * 0.5, render::snow::SLOPE_GENTLE);
    let _ = mu;
    // Tall windows on the side face (the right face), lit at night.
    for k in 0..4 {
        let v = v0 + 0.3 + k as f32 * 0.42;
        let (x, y) = p.at(u1, v, h * 0.3);
        lit_window(&mut p, x as i32 - 1, y as i32, 3, 16, hash(seed, k) % 4 != 0, h * 0.3);
    }
    // The portico on the front (the +v face): steps, four columns, a beam
    // and a pediment.
    let (pv0, pv1) = (v1, v1 + 0.55);
    p.block(u0 + 0.3, pv0, u1 - 0.3, pv1 + 0.15, 0.0, 4.0, &st, top);
    p.block(u0 + 0.35, pv0, u1 - 0.35, pv1, 4.0, 8.0, &st, top);
    // The door: dark oak banded in iron, behind the columns.
    let (dx, dy) = p.at(mu_of(u0, u1), v1, 8.0);
    for z in 0..34 {
        for x in -7i32..=7 {
            let band = z % 9 == 0 || x.abs() == 7;
            p.put(dx as i32 + x, (dy + x as f32 * 0.5) as i32 - z, if band { IRON } else { palette::shade(OAK, 0.75) }, z as f32 + 8.0);
        }
    }
    let ch = h - 8.0;
    for k in 0..4 {
        let u = u0 + 0.5 + k as f32 * (u1 - u0 - 1.0) / 3.0;
        p.tower(u, pv1 - 0.12, 0.08, 8.0, 8.0 + ch, &|x, z| if x % 3 == 0 { palette::shade(sand, 0.9) } else if z % 40 == 0 { palette::shade(sand, 0.86) } else { palette::shade(sand, 1.04) });
    }
    p.block(u0 + 0.3, pv0, u1 - 0.3, pv1, h - 2.0, h + 8.0, &st, top);
    // The pediment: a low triangle over the beam on the front face.
    let (a, b) = (p.at(u0 + 0.3, pv1, h + 8.0), p.at(u1 - 0.3, pv1, h + 8.0));
    let apex = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5 - 22.0);
    p.poly(&[a, b, apex], palette::shade(sand, 1.02), h + 12.0, render::snow::SLOPE_GENTLE);
    p.line(a, apex, palette::shade(sand, 0.8), h + 14.0);
    p.line(apex, b, palette::shade(sand, 0.8), h + 14.0);
    // Two lamps by the door.
    for du in [-0.55f32, 0.55] {
        let (x, y) = p.at(mu_of(u0, u1) + du, pv1, 26.0);
        torch(&mut p, x as i32, y as i32, 26.0);
    }
}

fn mu_of(a: f32, b: f32) -> f32 {
    (a + b) * 0.5
}

/// The smithy: a stone forge with a tall chimney and an open-fronted timber
/// shed under a lean-to roof; the hearth glows (bright at night, a dull red
/// by day), an anvil in front, a rack of blades and shovels.
fn smithy(s: &mut Sprite, seed: u64, night: bool) {
    let h = 4.2 * PX_M;
    canvas(s, 2, 9.0 * PX_M + 40.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let st = |x: i32, z: i32| ashlar(OLD_STONE, x, z);
    let top = palette::shade(OLD_STONE, 1.06);
    // The forge block at the back left, its chimney.
    p.block(0.15, 0.15, 0.85, 0.85, 0.0, h * 0.8, &st, top);
    p.block(0.3, 0.3, 0.7, 0.7, h * 0.8, 9.0 * PX_M, &st, top);
    // The hearth opening on the forge's front, glowing.
    let (hx, hy) = p.at(0.5, 0.85, 8.0);
    for z in 0..12 {
        for x in -6i32..=6 {
            let hot = if z < 6 { palette::rgb(0xff, 0x9a, 0x30) } else { palette::rgb(0xff, 0x60, 0x18) };
            let c = if night { (hot & 0x00FF_FFFF) | EMISSIVE } else { (palette::shade(hot, 0.85) & 0x00FF_FFFF) | OPAQUE };
            p.s.set_pixel(hx as i32 + x, (hy + x as f32 * 0.5) as i32 - z, c, (z + 8) as u16);
        }
    }
    // The shed: four posts and a lean-to roof of wooden shingles.
    for (u, v) in [(0.9f32, 0.15f32), (1.85, 0.15), (0.9, 1.85), (1.85, 1.85)] {
        let (x, y) = p.at(u, v, 0.0);
        for w in 0..2 {
            p.line((x + w as f32, y), (x + w as f32, y - h), OAK, h);
        }
    }
    let shingle = palette::rgb(0x7a, 0x5a, 0x40);
    for k in 0..10 {
        let (v0, v1) = (0.05 + k as f32 * 0.19, 0.05 + (k + 1) as f32 * 0.19);
        let pts = [p.at(0.85, v0, h + 18.0), p.at(1.95, v0, h), p.at(1.95, v1, h), p.at(0.85, v1, h + 18.0)];
        p.poly(&pts, if k % 2 == 0 { shingle } else { palette::shade(shingle, 0.9) }, h + 10.0, render::snow::SLOPE_MEDIUM);
    }
    // The anvil, on its block.
    p.block(1.2, 1.2, 1.4, 1.38, 0.0, 6.0, &|_, _| OAK, palette::shade(OAK, 1.1));
    p.block(1.14, 1.24, 1.46, 1.34, 6.0, 10.0, &|_, _| palette::rgb(0x40, 0x40, 0x44), palette::rgb(0x6a, 0x6a, 0x70));
    // A rack of blades and tools against the back of the shed.
    let (rx, ry) = p.at(1.9, 0.6, 0.0);
    for k in 0..6 {
        let x = rx as i32 + k * 3;
        let y = ry as i32 - k;
        let c = if k % 2 == 0 { palette::rgb(0xc8, 0xcc, 0xd4) } else { palette::rgb(0x8a, 0x7a, 0x6a) };
        p.line((x as f32, y as f32), (x as f32, y as f32 - 16.0), c, 16.0);
    }
    let (lx, ly) = p.at(1.85, 1.85, h - 4.0);
    let _ = seed;
    torch(&mut p, lx as i32 - 3, ly as i32, h);
}

/// The wizard's tower: a slender round tower of dark stone, leaning a little
/// as it rises, windows climbing it, a tall violet cone and a glowing orb on
/// a spike at the very top.
fn wizard_tower(s: &mut Sprite, seed: u64, night: bool) {
    let h = 26.0 * PX_M;
    canvas(s, 2, h + 130.0, 24.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let stone = palette::rgb(0x86, 0x7e, 0x92);
    let st = |x: i32, z: i32| {
        let c = ashlar(stone, x, z);
        if (x * 5 + z * 3).rem_euclid(29) < 2 && z < 70 { MOSS } else { c }
    };
    // One drum tapering as it rises (thin courses, each a little narrower)
    // and a timber gallery under the roof.
    let n = 24;
    for i in 0..n {
        let (z0, z1) = (h * i as f32 / n as f32, h * (i + 1) as f32 / n as f32);
        let r = 0.6 - 0.16 * i as f32 / n as f32;
        p.tower(1.0, 1.0, r, z0, z1 + 1.0, &st);
    }
    p.tower(1.0, 1.0, 0.56, h - 2.0, h + 6.0, &|x, _| if x % 4 == 0 { palette::shade(OAK, 0.8) } else { OAK });
    // Windows climbing round the front, the top one always lit.
    for (k, (u, v, z)) in [(1.2f32, 1.55f32, 0.18f32), (1.5, 1.25, 0.42), (1.18, 1.52, 0.62), (1.42, 1.3, 0.82)].iter().enumerate() {
        let (wx, wy) = p.at(*u, *v, h * z);
        lit_window(&mut p, wx as i32 - 1, wy as i32, 3, 9, k == 3 || hash(seed, 10 + k as u64) % 2 == 0, h * z);
    }
    let violet = palette::rgb(0x52, 0x3a, 0x86);
    p.cone(1.0, 1.0, 0.62, h + 6.0, 118.0, violet);
    // Small gold stars painted on the cone (our own pattern).
    for k in 0..7 {
        let (u, v) = (0.75 + (hash(seed, 50 + k) % 50) as f32 / 100.0, 1.3 + (hash(seed, 60 + k) % 30) as f32 / 100.0);
        let z = h + 20.0 + (hash(seed, 70 + k) % 60) as f32;
        let (x, y) = p.at(u, v, z);
        p.put(x as i32, y as i32, palette::rgb(0xf0, 0xd0, 0x60), z);
    }
    // The spike and the orb (lit at night).
    let (sx, sy) = p.at(1.0, 1.0, h + 124.0);
    p.line((sx, sy), (sx, sy + 8.0), IRON, h + 120.0);
    let orb = palette::rgb(0x8a, 0xf8, 0xe8);
    for dy in -4i32..=4 {
        for dx in -4i32..=4 {
            if dx * dx + dy * dy <= 16 {
                let c = if dx * dx + dy * dy <= 4 { palette::rgb(0xf0, 0xff, 0xfc) } else { orb };
                p.lamp(sx as i32 + dx, sy as i32 - 4 + dy, c, palette::shade(orb, 0.85), h + 130.0);
            }
        }
    }
    // A door at the foot.
    let (dx, dy) = p.at(1.0, 1.6, 0.0);
    for z in 0..24 {
        for x in -4i32..=4 {
            p.put(dx as i32 + x, (dy + x as f32 * 0.5) as i32 - z, if z > 20 - x.abs() { DARK } else { palette::shade(OAK, 0.7) }, z as f32);
        }
    }
}

/// The training field: a worn paddock inside a rail fence with a gap for a
/// gate, a straw sparring dummy, a little hen house and a feed trough. The
/// chickens, the critters and the adventurers are figures (the sim's).
fn training_field(s: &mut Sprite, seed: u64, night: bool) {
    canvas(s, 3, 3.0 * PX_M + 20.0, 6.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let worn = palette::rgb(0x9a, 0xa0, 0x5a);
    let pts = [p.at(0.1, 0.1, 0.5), p.at(2.9, 0.1, 0.5), p.at(2.9, 2.9, 0.5), p.at(0.1, 2.9, 0.5)];
    p.poly(&pts, worn, 0.5, render::snow::FLAT);
    // Bare patches.
    for k in 0..7 {
        let (u, v) = (0.4 + (hash(seed, k) % 220) as f32 / 100.0, 0.4 + (hash(seed, 20 + k) % 220) as f32 / 100.0);
        let (x, y) = p.at(u, v, 0.6);
        p.blob(x, y, 9.0, 4.0, palette::rgb(0xb0, 0x98, 0x6a), palette::rgb(0xa4, 0x8c, 0x60), palette::rgb(0x98, 0x80, 0x58), 0.6);
    }
    // The hen house at the back corner: a little timber hut, a ramp.
    p.block(0.2, 0.2, 0.7, 0.6, 0.0, 14.0, &|x, _| if x % 4 == 0 { palette::shade(OAK, 0.8) } else { OAK }, palette::shade(OAK, 1.1));
    let pts = [p.at(0.15, 0.4, 24.0), p.at(0.75, 0.4, 24.0), p.at(0.75, 0.65, 13.0), p.at(0.15, 0.65, 13.0)];
    p.poly(&pts, palette::rgb(0xa8, 0x50, 0x3a), 20.0, render::snow::SLOPE_STEEP);
    // The dummy: a post, a crossbar and a straw body with a sack head.
    let (dx, dy) = p.at(2.3, 0.7, 0.0);
    p.line((dx, dy), (dx, dy - 24.0), TIMBER, 22.0);
    p.line((dx - 7.0, dy - 17.0), (dx + 7.0, dy - 17.0), TIMBER, 22.0);
    p.blob(dx, dy - 14.0, 3.5, 6.0, palette::rgb(0xe0, 0xc8, 0x6a), palette::rgb(0xc8, 0xb0, 0x58), palette::rgb(0xa8, 0x90, 0x48), 20.0);
    p.blob(dx, dy - 24.0, 3.0, 3.0, palette::rgb(0xd0, 0xc0, 0x9a), palette::rgb(0xb8, 0xa8, 0x84), palette::rgb(0xa0, 0x90, 0x70), 24.0);
    // The trough.
    p.block(1.3, 0.25, 1.9, 0.4, 0.0, 5.0, &|_, _| OAK, palette::rgb(0xc8, 0xb0, 0x6a));
    // The fence: posts every 0.35 tile, two rails; a gate gap on the front.
    let rail = palette::rgb(0x9a, 0x74, 0x4a);
    let edges: [((f32, f32), (f32, f32)); 4] = [((0.05, 0.05), (2.95, 0.05)), ((0.05, 0.05), (0.05, 2.95)), ((2.95, 0.05), (2.95, 2.95)), ((0.05, 2.95), (2.95, 2.95))];
    for (ei, &(a, b)) in edges.iter().enumerate() {
        let n = 9;
        for k in 0..=n {
            let t = k as f32 / n as f32;
            if ei == 3 && (0.4..0.6).contains(&t) {
                continue; // the gate
            }
            let (u, v) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let (x, y) = p.at(u, v, 0.0);
            p.line((x, y), (x, y - 11.0), palette::shade(rail, 0.8), 10.0);
            if k < n && !(ei == 3 && (0.3..0.6).contains(&t)) {
                let t2 = (k + 1) as f32 / n as f32;
                let (u2, v2) = (a.0 + (b.0 - a.0) * t2, a.1 + (b.1 - a.1) * t2);
                for z in [5.0f32, 9.5] {
                    p.line(p.at(u, v, z), p.at(u2, v2, z), rail, z);
                }
            }
        }
    }
    // A lantern on the gate post.
    let (lx, ly) = p.at(1.15, 2.95, 13.0);
    p.lamp(lx as i32, ly as i32, WARM, palette::rgb(0x6a, 0x5a, 0x40), 13.0);
    p.lamp(lx as i32, ly as i32 - 1, WARM, palette::rgb(0x6a, 0x5a, 0x40), 13.0);
}

/// A mine mouth: a rocky knoll with a timber-framed portal (a dark adit),
/// rails running out to an ore heap with a cart on them, a lantern on the
/// post.
fn mine(s: &mut Sprite, seed: u64, night: bool) {
    canvas(s, 2, 4.5 * PX_M + 30.0, 24.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let rock = palette::rgb(0x8a, 0x80, 0x74);
    // The knoll behind the portal.
    let (kx, ky) = p.at(0.55, 0.55, 0.0);
    p.blob(kx, ky - 16.0, 46.0, 30.0, palette::shade(rock, 1.12), rock, palette::shade(rock, 0.78), 20.0);
    for k in 0..6 {
        let (bx, by) = (kx - 30.0 + (hash(seed, k) % 60) as f32, ky - 30.0 + (hash(seed, 9 + k) % 26) as f32);
        p.blob(bx, by, 9.0, 6.0, palette::shade(rock, 1.18), palette::shade(rock, 1.0), palette::shade(rock, 0.8), 30.0);
    }
    // Grass tufts on the knoll's crown.
    p.blob(kx - 6.0, ky - 40.0, 16.0, 6.0, palette::rgb(0x7a, 0x9a, 0x4a), palette::rgb(0x62, 0x84, 0x3c), palette::rgb(0x4e, 0x6a, 0x30), 40.0);
    // The adit, dark, in a timber frame on the front of the knoll.
    let (ax, ay) = p.at(0.6, 1.0, 0.0);
    for z in 0..26 {
        for x in -8i32..=8 {
            p.put(ax as i32 + x, (ay + x as f32 * 0.5) as i32 - z, palette::rgb(0x16, 0x14, 0x14), z as f32 + 20.0);
        }
    }
    for x in [-10i32, 10] {
        for w in 0..3 {
            let xx = ax + (x + w) as f32;
            let yy = ay + (x + w) as f32 * 0.5;
            p.line((xx, yy), (xx, yy - 30.0), OAK, 28.0);
        }
    }
    let (l0, l1) = ((ax - 12.0, ay - 6.0 - 30.0), (ax + 12.0, ay + 6.0 - 30.0));
    for w in 0..3 {
        p.line((l0.0, l0.1 - w as f32), (l1.0, l1.1 - w as f32), palette::shade(OAK, 0.85), 32.0);
    }
    // Rails out of the adit to the heap.
    for off in [-0.08f32, 0.08] {
        p.line(p.at(0.6 + off, 1.0, 0.5), p.at(0.6 + off, 1.85, 0.5), palette::rgb(0x5a, 0x56, 0x52), 0.5);
    }
    // The ore heap, with flecks of copper and silver.
    let (hx, hy) = p.at(1.5, 1.6, 0.0);
    p.blob(hx, hy - 5.0, 16.0, 8.0, palette::rgb(0x8a, 0x84, 0x7c), palette::rgb(0x6e, 0x68, 0x60), palette::rgb(0x56, 0x50, 0x4a), 6.0);
    for k in 0..9 {
        let (fx, fy) = (hx - 10.0 + (hash(seed, 30 + k) % 20) as f32, hy - 9.0 + (hash(seed, 40 + k) % 8) as f32);
        let c = if k % 3 == 0 { palette::rgb(0xd8, 0x84, 0x48) } else { palette::rgb(0xc8, 0xcc, 0xd0) };
        p.put(fx as i32, fy as i32, c, 8.0);
    }
    // The cart on the rails.
    p.block(0.5, 1.45, 0.72, 1.7, 2.0, 9.0, &|_, _| palette::rgb(0x5a, 0x4a, 0x3a), palette::rgb(0x7a, 0x74, 0x6c));
    // A lantern on the frame.
    torch(&mut p, ax as i32 + 13, (ay + 6.0) as i32 - 26, 30.0);
}

/// A fishing jetty: a plank walk on posts from the bank out over the water
/// (towards `dir`, the sim's water side), a mooring post and a lantern.
fn jetty(s: &mut Sprite, seed: u64, dir: u8, night: bool) {
    canvas(s, 2, 2.0 * PX_M + 20.0, 60.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let (du, dv) = [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][(dir % 4) as usize];
    let along = |t: f32| (0.5 + du * t, 0.5 + dv * t);
    let deck = 6.0;
    let plank = palette::rgb(0xa0, 0x7a, 0x52);
    // Posts down into the water.
    for t in [0.2f32, 0.7, 1.2] {
        for side in [-0.18f32, 0.18] {
            let (u, v) = along(t);
            let (u, v) = (u + dv * side, v + du * side);
            let (x, y) = p.at(u, v, 0.0);
            p.line((x, y + 6.0), (x, y - deck), palette::shade(OAK, 0.7), deck);
        }
    }
    // The deck: planks across the walk.
    let n = 14;
    for k in 0..n {
        let (t0, t1) = (k as f32 * 1.35 / n as f32, (k as f32 + 0.85) * 1.35 / n as f32);
        let (a, b) = (along(t0), along(t1));
        let w = 0.2;
        let pts = [
            p.at(a.0 - dv * w, a.1 - du * w, deck),
            p.at(b.0 - dv * w, b.1 - du * w, deck),
            p.at(b.0 + dv * w, b.1 + du * w, deck),
            p.at(a.0 + dv * w, a.1 + du * w, deck),
        ];
        p.poly(&pts, if k % 3 == 0 { palette::shade(plank, 0.9) } else { plank }, deck, render::snow::FLAT);
    }
    // A mooring post and a coiled rope; a lantern on a pole at the end.
    let (mu, mv) = along(1.25);
    let (x, y) = p.at(mu + dv * 0.2, mv + du * 0.2, deck);
    p.line((x, y), (x, y - 8.0), palette::shade(OAK, 0.8), deck + 8.0);
    let (lu, lv) = along(1.3);
    let (lx, ly) = p.at(lu - dv * 0.2, lv - du * 0.2, deck);
    p.line((lx, ly), (lx, ly - 20.0), IRON, deck + 20.0);
    p.lamp(lx as i32 + 1, ly as i32 - 20, WARM, palette::rgb(0x6a, 0x5a, 0x40), deck + 20.0);
    p.lamp(lx as i32 + 1, ly as i32 - 19, WARM, palette::rgb(0x6a, 0x5a, 0x40), deck + 20.0);
    // A basket of the catch.
    let (bu, bv) = along(0.5);
    p.block(bu + dv * 0.1, bv + du * 0.1, bu + dv * 0.1 + 0.12, bv + du * 0.1 + 0.12, deck, deck + 5.0, &|_, _| palette::rgb(0xb8, 0x96, 0x5a), palette::rgb(0x9a, 0xb4, 0xc0));
    let _ = seed;
}

// ---------------------------------------------------------------------------
// B243 stage 4: the brass city (clock tower, airship mast, gasworks) and the
// resettled ruins (ruined tower, wrecks, salvage market, gardens). Our own
// designs: no dial numerals, no maker's plate, no emblem, no sign text.

const BRICK: Color = palette::rgb(0x8a, 0x4a, 0x3a);
const BRASS: Color = palette::rgb(0xd0, 0xa0, 0x48);
const VERDI: Color = palette::rgb(0x5f, 0xa8, 0x8e);
const CAST: Color = palette::rgb(0x3c, 0x40, 0x44);
const RUST: Color = palette::rgb(0x8a, 0x4e, 0x2e);
const CONC: Color = palette::rgb(0x9a, 0x98, 0x8e);
const LEAF: [Color; 4] = [
    palette::rgb(0x2f, 0x6b, 0x2e),
    palette::rgb(0x3f, 0x8a, 0x3a),
    palette::rgb(0x58, 0xa8, 0x4a),
    palette::rgb(0x4a, 0x7a, 0x36),
];

/// Red brick in stretcher bond: courses every 3 px, joints staggered, a few
/// darker headers.
fn brick(base: Color, x: i32, z: i32) -> Color {
    let course = z.div_euclid(3);
    if z.rem_euclid(3) == 0 {
        return palette::shade(base, 0.8);
    }
    if (x + course * 3).rem_euclid(7) == 0 {
        return palette::shade(base, 0.78);
    }
    if (x / 7 + course * 5).rem_euclid(11) == 0 { palette::shade(base, 0.88) } else { base }
}

/// A four-sided pyramid roof over `(u0, v0)-(u1, v1)` from `z` up `rise`.
fn pyramid(p: &mut Pen, u0: f32, v0: f32, u1: f32, v1: f32, z: f32, rise: f32, c: Color) {
    let (mu, mv) = ((u0 + u1) * 0.5, (v0 + v1) * 0.5);
    let apex = p.at(mu, mv, z + rise);
    p.poly(&[p.at(u0, v1, z), p.at(u1, v1, z), apex], c, z + rise * 0.5, render::snow::SLOPE_STEEP);
    p.poly(&[p.at(u1, v0, z), p.at(u1, v1, z), apex], palette::shade(c, 0.76), z + rise * 0.5, render::snow::SLOPE_STEEP);
    // Standing seams down the copper.
    for k in 1..4 {
        let t = k as f32 / 4.0;
        let a = p.at(u0 + (u1 - u0) * t, v1, z);
        p.line(a, apex, palette::shade(c, 0.86), z + rise * 0.5);
        let b = p.at(u1, v0 + (v1 - v0) * t, z);
        p.line(b, apex, palette::shade(c, 0.66), z + rise * 0.5);
    }
}

/// The clock tower: a stone plinth, a slender brick shaft with stone
/// quoins and brass bands, a dial on each front face (numeral-free; the
/// hands and the belfry gear are drawn turning by the scene), an open
/// belfry on brass posts, a cornice and a verdigris spire with a finial.
fn clock_tower(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    let h = map::theme::CLOCK_M[stage.min(2) as usize] * PX_M;
    canvas(s, 2, h + 140.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let stone = palette::rgb(0xc8, 0xb8, 0x98);
    let st = |x: i32, z: i32| ashlar(stone, x, z);
    p.block(0.25, 0.25, 1.75, 1.75, 0.0, 14.0, &st, palette::shade(stone, 1.06));
    let (u0, v0, u1, v1) = (0.5f32, 0.5f32, 1.5f32, 1.5f32);
    let wall = move |x: i32, z: i32| {
        if z.rem_euclid(62) < 3 && z > 20 {
            BRASS
        } else if x < 4 || (32..36).contains(&x) {
            ashlar(stone, x, z)
        } else {
            brick(BRICK, x, z)
        }
    };
    p.block(u0, v0, u1, v1, 14.0, h, &wall, palette::shade(BRICK, 1.1));
    // Tall arched windows up the shaft, lit at night now and then.
    for k in 0..((h / 70.0) as i32).max(1) {
        let z = 40.0 + k as f32 * 70.0;
        if z + 30.0 > h - 50.0 {
            break;
        }
        let (x, y) = p.at(1.0, v1, z);
        lit_window(&mut p, x as i32 - 2, y as i32, 4, 18, hash(seed, k as u64) % 3 == 0, z);
        let (x, y) = p.at(u1, 1.0, z);
        lit_window(&mut p, x as i32 - 1, y as i32, 4, 18, hash(seed, 9 + k as u64) % 3 == 0, z);
    }
    // The dials: a brass rim, a cream face (lit at night), twelve marks.
    let dz = h - 30.0;
    for (face, (cu, cv)) in [(0, (1.0f32, v1)), (1, (u1, 1.0f32))] {
        let (cx, cy) = p.at(cu, cv, dz);
        let (ax, ay) = if face == 0 { (0.894f32, 0.447f32) } else { (-0.894, 0.447) };
        let r = 13.0f32;
        for b in -14i32..=14 {
            for a in -15i32..=15 {
                let d = ((a * a + b * b) as f32).sqrt();
                if d > r + 1.5 {
                    continue;
                }
                let (x, y) = (cx + a as f32 * ax, cy + a as f32 * ay - b as f32);
                let ang = (b as f32).atan2(a as f32);
                let mark = d > r - 3.5 && d <= r && ((ang / std::f32::consts::TAU * 12.0).fract() < 0.12);
                if d > r {
                    p.put(x.round() as i32, y.round() as i32, BRASS, dz + 2.0);
                } else if mark {
                    p.put(x.round() as i32, y.round() as i32, CAST, dz + 2.0);
                } else {
                    p.lamp(x.round() as i32, y.round() as i32, palette::rgb(0xf8, 0xec, 0xc8), palette::rgb(0xec, 0xe2, 0xc8), dz + 2.0);
                }
            }
        }
    }
    // The belfry: four brass posts, open between (the gear shows through).
    let bh = 40.0;
    p.top(u0, v0, u1, v1, h, palette::shade(stone, 1.0), render::snow::FLAT);
    for (u, v) in [(u0, v0), (u1, v0), (u0, v1), (u1, v1)] {
        let (u, v) = (u.clamp(u0 + 0.06, u1 - 0.06), v.clamp(v0 + 0.06, v1 - 0.06));
        let (x, y) = p.at(u, v, h);
        for w in 0..3 {
            p.line((x - 1.0 + w as f32, y), (x - 1.0 + w as f32, y - bh), if w == 0 { palette::shade(BRASS, 1.15) } else { BRASS }, h + bh);
        }
    }
    p.block(u0 - 0.06, v0 - 0.06, u1 + 0.06, v1 + 0.06, h + bh, h + bh + 7.0, &|x, z| ashlar(stone, x, z), palette::shade(stone, 1.05));
    pyramid(&mut p, u0 - 0.06, v0 - 0.06, u1 + 0.06, v1 + 0.06, h + bh + 7.0, 74.0, VERDI);
    let (fx, fy) = p.at(1.0, 1.0, h + bh + 81.0);
    p.line((fx, fy), (fx, fy - 16.0), BRASS, h + bh + 90.0);
    for dy in -2i32..=2 {
        for dx in -2i32..=2 {
            if dx * dx + dy * dy <= 4 {
                p.put(fx as i32 + dx, fy as i32 - 10 + dy, palette::shade(BRASS, 1.2), h + bh + 90.0);
            }
        }
    }
    for (u, v) in [(0.3f32, 1.75f32), (1.75, 0.3)] {
        let (x, y) = p.at(u, v, 22.0);
        torch(&mut p, x as i32, y as i32, 22.0);
    }
}

/// The airship mast: a stone pad, four lattice legs leaning in to a mooring
/// head 30 m up, braced in X panels, a ladder, a red lamp on the head. The
/// moored ship is drawn by the scene (it swings and bobs).
fn airship_mast(s: &mut Sprite, seed: u64, night: bool) {
    let h = map::theme::MAST_M * PX_M;
    canvas(s, 2, h + 40.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let pad = palette::rgb(0x9a, 0x92, 0x82);
    p.block(0.15, 0.15, 1.85, 1.85, 0.0, 4.0, &|x, z| ashlar(pad, x, z), palette::shade(pad, 1.05));
    let (b0, b1, t0, t1) = (0.3f32, 1.7f32, 0.86f32, 1.14f32);
    let leg = |k: f32, z: f32| -> (f32, f32) {
        let f = z / h;
        let lo = b0 + (t0 - b0) * f;
        let hi = b1 + (t1 - b1) * f;
        (lo, hi + (k - 1.0) * 0.0)
    };
    let pt = |p: &Pen, cu: u8, cv: u8, z: f32| {
        let (lo, hi) = leg(1.0, z);
        p.at(if cu == 0 { lo } else { hi }, if cv == 0 { lo } else { hi }, z)
    };
    let panels = 9;
    // Back legs first, then the bracing, then the front legs.
    for &(cu, cv) in &[(0u8, 0u8), (1, 0), (0, 1), (1, 1)] {
        let c = if (cu, cv) == (1, 1) { palette::shade(CAST, 1.2) } else { CAST };
        let (a, b) = (pt(&p, cu, cv, 4.0), pt(&p, cu, cv, h));
        p.line(a, b, c, h * 0.5);
        p.line((a.0 + 1.0, a.1), (b.0 + 1.0, b.1), c, h * 0.5);
    }
    for i in 0..panels {
        let (za, zb) = (4.0 + (h - 4.0) * i as f32 / panels as f32, 4.0 + (h - 4.0) * (i + 1) as f32 / panels as f32);
        for (f0, f1) in [((0u8, 1u8), (1u8, 1u8)), ((1, 0), (1, 1))] {
            let (a0, a1) = (pt(&p, f0.0, f0.1, za), pt(&p, f1.0, f1.1, za));
            let (c0, c1) = (pt(&p, f0.0, f0.1, zb), pt(&p, f1.0, f1.1, zb));
            let c = palette::shade(CAST, 1.1);
            p.line(a0, c1, c, zb);
            p.line(a1, c0, c, zb);
            p.line(c0, c1, palette::shade(CAST, 1.25), zb);
        }
    }
    // The mooring head: a drum with a cone and the lamp.
    p.tower(1.0, 1.0, 0.2, h, h + 12.0, &|x, _| if x % 5 == 0 { CAST } else { palette::shade(CAST, 1.3) });
    p.cone(1.0, 1.0, 0.14, h + 12.0, 14.0, BRASS);
    let (lx, ly) = p.at(1.0, 1.0, h + 28.0);
    for d in 0..3 {
        p.lamp(lx as i32, ly as i32 - d, palette::rgb(0xff, 0x40, 0x30), palette::rgb(0x8a, 0x2a, 0x22), h + 30.0);
        p.lamp(lx as i32 + 1, ly as i32 - d, palette::rgb(0xff, 0x40, 0x30), palette::rgb(0x8a, 0x2a, 0x22), h + 30.0);
    }
    // A winch house at the foot, gas-lit.
    p.block(1.25, 1.3, 1.8, 1.8, 4.0, 30.0, &|x, z| brick(BRICK, x, z), palette::shade(SLATE, 1.0));
    let (wx, wy) = p.at(1.52, 1.8, 10.0);
    lit_window(&mut p, wx as i32 - 2, wy as i32, 4, 9, hash(seed, 3) % 2 == 0, 12.0);
}

/// The gasworks: a gas holder (a banded tank inside a guide frame of iron
/// columns and two ring girders), a brick retort house with a tall chimney
/// (its smoke is drawn by the scene) and gas lamps.
fn gasometer(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    let frame = 20.0 * PX_M;
    canvas(s, 3, 28.0 * PX_M + 20.0, 12.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let ground = palette::rgb(0x6a, 0x64, 0x5a);
    p.poly(&[p.at(0.05, 0.05, 1.0), p.at(2.95, 0.05, 1.0), p.at(2.95, 2.95, 1.0), p.at(0.05, 2.95, 1.0)], ground, 1.0, render::snow::FLAT);
    let (cu, cv) = (1.55f32, 1.35f32);
    let r = 1.12f32;
    let col_at = |k: usize| {
        let a = k as f32 / 10.0 * std::f32::consts::TAU;
        (cu + a.cos() * (r + 0.12), cv + a.sin() * (r + 0.12))
    };
    // The guide columns behind the tank.
    let behind = |u: f32, v: f32| u + v < cu + cv;
    for k in 0..10 {
        let (u, v) = col_at(k);
        if behind(u, v) {
            p.tower(u, v, 0.05, 0.0, frame, &|_, _| CAST);
        }
    }
    // The tank rises with the stage (more gas stored as the town grows).
    let tank = [10.0, 13.0, 16.0][stage.min(2) as usize] * PX_M;
    let green = palette::rgb(0x5a, 0x6e, 0x62);
    p.tower(cu, cv, r, 0.0, tank, &|_, z| if z.rem_euclid(34) < 3 { palette::shade(green, 0.72) } else { green });
    // The crown of the tank: a shallow dome.
    let (tx, ty) = p.at(cu, cv, tank);
    let rx = r * hw() * std::f32::consts::SQRT_2;
    let ry = r * hh() * std::f32::consts::SQRT_2;
    let mut pts = Vec::new();
    for i in 0..24 {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        pts.push((tx + rx * a.cos(), ty + ry * a.sin() - 6.0 * (1.0 - a.sin().abs()) * 0.0));
    }
    p.poly(&pts, palette::shade(green, 1.12), tank + 2.0, render::snow::FLAT);
    for k in 0..10 {
        let (u, v) = col_at(k);
        if !behind(u, v) {
            p.tower(u, v, 0.05, 0.0, frame, &|_, _| palette::shade(CAST, 1.2));
        }
    }
    // Two ring girders joining the column heads.
    for z in [frame * 0.55, frame] {
        for k in 0..10 {
            let (a, b) = (col_at(k), col_at((k + 1) % 10));
            let (pa, pb) = (p.at(a.0, a.1, z), p.at(b.0, b.1, z));
            p.line(pa, pb, palette::shade(CAST, 1.35), z + if behind(a.0, a.1) && behind(b.0, b.1) { -200.0 } else { 0.0 });
            p.line((pa.0, pa.1 + 1.0), (pb.0, pb.1 + 1.0), CAST, z);
        }
    }
    // The retort house and its chimney, front right.
    p.block(2.15, 0.15, 2.9, 1.05, 0.0, 6.0 * PX_M, &|x, z| brick(BRICK, x, z), SLATE);
    for k in 0..3 {
        let (x, y) = p.at(2.9, 0.3 + k as f32 * 0.25, 14.0);
        lit_window(&mut p, x as i32 - 1, y as i32, 3, 14, hash(seed, k) % 2 == 0, 16.0);
    }
    p.tower(2.5, 0.45, 0.16, 6.0 * PX_M, 28.0 * PX_M, &|x, z| if z.rem_euclid(50) < 3 { palette::shade(BRICK, 0.6) } else { brick(palette::shade(BRICK, 0.9), x, z) });
    p.tower(2.5, 0.45, 0.19, 28.0 * PX_M - 6.0, 28.0 * PX_M, &|_, _| palette::shade(BRICK, 0.55));
    for (u, v) in [(0.2f32, 2.9f32), (2.9, 2.9)] {
        let (x, y) = p.at(u, v, 0.0);
        p.line((x, y), (x, y - 30.0), CAST, 30.0);
        torch(&mut p, x as i32, y as i32 - 33, 33.0);
    }
}

/// The chimney head of a gasworks (tile offset and height): its smoke.
pub const GAS_CHIMNEY: (f32, f32, f32) = (2.5, 0.45, 28.0 * PX_M);

/// The shell of an old tower block: a concrete frame of floor slabs and
/// columns with empty window holes, broken off at uneven heights, vines up
/// its lower floors. Stage 0 bare; 1 a scaffold of poles and planks on the
/// front faces, tarps in a few holes; 2 the lower floors made good (lit
/// rooms, planted terraces on the broken tops, a small wind rotor).
fn ruin_tower(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    let floor = 3.1 * PX_M;
    let floors = 9 + (hash(seed, 1) % 6) as i32;
    canvas(s, 2, floors as f32 * floor + 60.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    // Four quarter blocks broken at their own heights, back to front.
    let q = [(0.2f32, 0.2f32), (1.0, 0.2), (0.2, 1.0), (1.0, 1.0)];
    let tone = palette::shade(CONC, 0.9 + (hash(seed, 2) % 20) as f32 / 100.0);
    let vine_up = (2 + hash(seed, 3) % 4) as f32 * floor;
    for (i, &(u, v)) in q.iter().enumerate() {
        let lost = (hash(seed, 10 + i as u64) % 5) as i32;
        let top = (floors - lost) as f32 * floor;
        let lived = stage >= 2;
        let s2 = seed;
        let wall = move |x: i32, z: i32| -> Color {
            let fz = z.rem_euclid(floor as i32);
            let slab = fz < 4;
            let col = x.rem_euclid(14) < 3;
            if slab || col {
                return if slab { palette::shade(tone, 1.08) } else { tone };
            }
            let hole = (6..floor as i32 - 3).contains(&fz) && (4..13).contains(&x.rem_euclid(14));
            if hole {
                let k = hash(s2, (x / 14) as u64 * 97 + (z / floor as i32) as u64) % 10;
                if lived && z < (3.0 * floor) as i32 && k < 8 {
                    // A room made good: boarded (timber), glazed with a
                    // curtain, or a coloured shutter.
                    return match k % 4 {
                        0 => if fz % 3 == 0 { palette::rgb(0x6a, 0x4e, 0x32) } else { palette::rgb(0x9a, 0x74, 0x4a) },
                        1 => if x.rem_euclid(14) < 7 { palette::rgb(0x7a, 0x9a, 0xa8) } else { palette::rgb(0xb8, 0x5a, 0x3a) },
                        2 => palette::rgb(0x4a, 0x7a, 0x8a),
                        _ => palette::rgb(0xc8, 0xa0, 0x5a),
                    };
                }
                return palette::rgb(0x1a, 0x1c, 0x1e);
            }
            palette::shade(tone, 0.94)
        };
        let wall_v = move |x: i32, z: i32| -> Color {
            // Vines in tongues up the lower floors; once the shell is lived
            // in, the lived floors are cleared and the vines start above.
            let reach = vine_up * (0.5 + ((x / 5) as u64 * 31 % 7) as f32 / 7.0);
            let cleared = if lived { 3.0 * floor } else { 0.0 };
            let zf = z as f32;
            if zf >= cleared && zf < reach + cleared * 0.5 {
                let k = hash(s2 ^ 0x51, (x as u64) * 977 + z as u64) % 10;
                if k < 7 {
                    return LEAF[(k % 4) as usize];
                }
            }
            wall(x, z)
        };
        p.block(u, v, u + 0.8, v + 0.8, 0.0, top, &wall_v, palette::shade(tone, 1.1));
        // Rebar sticking up from the broken top.
        for k in 0..3 {
            let (x, y) = p.at(u + 0.15 + k as f32 * 0.25, v + 0.75, top);
            p.line((x, y), (x + 1.0, y - 7.0 - (k * 3) as f32), palette::rgb(0x6a, 0x3a, 0x22), top + 8.0);
        }
        if stage >= 2 && lost > 0 {
            // A planted terrace on the broken top.
            for k in 0..5 {
                let (x, y) = p.at(u + 0.15 + (k % 3) as f32 * 0.25, v + 0.2 + (k / 3) as f32 * 0.35, top);
                let c = LEAF[(k + i) % 4];
                p.blob(x, y - 3.0, 6.0, 4.0, palette::shade(c, 1.2), c, palette::shade(c, 0.7), top + 4.0);
            }
        }
    }
    let front = (floors - (hash(seed, 13) % 5) as i32) as f32 * floor;
    if stage >= 1 {
        // The scaffold over the front faces' lower floors: poles, ledgers,
        // planks.
        let up = (5.0 * floor).min(front - 4.0);
        // Bright galvanised poles (two px), timber ledgers with a plank
        // deck (three px, warm) every floor: readable at phone size.
        let pole = palette::rgb(0xd0, 0xd0, 0xd4);
        let plank = palette::rgb(0xc8, 0x94, 0x52);
        for k in 0..6 {
            let u = 0.25 + k as f32 * 0.3;
            let (x, y) = p.at(u, 1.9, 0.0);
            p.line((x, y), (x, y - up), pole, up + 20.0);
            p.line((x + 1.0, y), (x + 1.0, y - up), palette::shade(pole, 0.8), up + 20.0);
        }
        for k in 0..6 {
            let v = 0.25 + k as f32 * 0.3;
            let (x, y) = p.at(1.9, v, 0.0);
            p.line((x, y), (x, y - up), pole, up + 20.0);
            p.line((x + 1.0, y), (x + 1.0, y - up), palette::shade(pole, 0.8), up + 20.0);
        }
        let mut z = floor;
        while z <= up {
            for d in 0..3 {
                let c = if d == 0 { palette::shade(plank, 1.1) } else if d == 1 { plank } else { palette::shade(plank, 0.7) };
                let (a, b) = (p.at(0.2, 1.9, z), p.at(1.9, 1.9, z));
                p.line((a.0, a.1 + d as f32), (b.0, b.1 + d as f32), c, z + 20.0);
                let (a, b) = (p.at(1.9, 0.2, z), p.at(1.9, 1.9, z));
                p.line((a.0, a.1 + d as f32), (b.0, b.1 + d as f32), palette::shade(c, 0.88), z + 20.0);
            }
            z += floor;
        }
        // Tarps hung on the scaffold's faces, a floor high.
        for k in 0..4u64 {
            let left = k % 2 == 0;
            let t = 0.35 + (k / 2) as f32 * 0.7 + (hash(seed, 25 + k) % 3) as f32 * 0.1;
            let fl = 1 + (hash(seed, 28 + k) % 3) as i32;
            let z0 = fl as f32 * floor + 4.0;
            let c = [palette::rgb(0x3a, 0x6a, 0xb0), palette::rgb(0xd0, 0x7a, 0x2a), palette::rgb(0x5a, 0x8a, 0x4a), palette::rgb(0xb8, 0xb0, 0x9a)][(hash(seed, 20 + k) % 4) as usize];
            for i in 0..12 {
                let f = t + i as f32 * 0.035;
                let (x, y) = if left { p.at(f, 1.92, z0) } else { p.at(1.92, f, z0) };
                for dz in 0..(floor as i32 - 6) {
                    let cc = if i % 4 == 0 { palette::shade(c, 0.85) } else if left { c } else { palette::shade(c, 0.85) };
                    p.put(x as i32, y as i32 - dz, cc, z0 + 30.0);
                    p.put(x as i32 + 1, y as i32 - dz, cc, z0 + 30.0);
                }
            }
        }
    }
    if stage >= 2 {
        // Lit rooms on the lower floors.
        for k in 0..8u64 {
            let fl = 1 + (hash(seed, 30 + k) % 3) as i32;
            let (face_l, t) = (k % 2 == 0, 0.25 + (hash(seed, 40 + k) % 6) as f32 * 0.25);
            let (x, y) = if face_l { p.at(t, 1.8, fl as f32 * floor + 8.0) } else { p.at(1.8, t, fl as f32 * floor + 8.0) };
            lit_window(&mut p, x as i32, y as i32, 5, 12, hash(seed, 50 + k) % 3 != 0, fl as f32 * floor + 10.0);
        }
        // A wind rotor on a pole on the highest block.
        let top = floors as f32 * floor;
        let (x, y) = p.at(0.6, 0.6, top);
        p.line((x, y), (x, y - 40.0), palette::rgb(0xc8, 0xc8, 0xcc), top + 40.0);
        for (dx, dy) in [(0.0f32, -14.0f32), (12.0, 7.0), (-12.0, 7.0)] {
            p.line((x, y - 40.0), (x + dx, y - 40.0 + dy), palette::rgb(0xe8, 0xe8, 0xec), top + 42.0);
        }
    }
}

/// A heap of rusted cars on cracked tarmac, weeds through the cracks: one
/// on its roof on another, one on its side, the rest in a row, stripped.
fn wrecks(s: &mut Sprite, seed: u64, night: bool) {
    canvas(s, 2, 6.0 * PX_M, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let tar = palette::rgb(0x4a, 0x4a, 0x48);
    p.poly(&[p.at(0.05, 0.05, 1.0), p.at(1.95, 0.05, 1.0), p.at(1.95, 1.95, 1.0), p.at(0.05, 1.95, 1.0)], tar, 1.0, render::snow::FLAT);
    for k in 0..9 {
        let (a, b) = (p.at(0.1 + (hash(seed, k) % 18) as f32 / 10.0, 0.1, 1.0), p.at(0.1 + (hash(seed, k + 50) % 18) as f32 / 10.0, 1.9, 1.0));
        p.line(a, ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5), palette::shade(tar, 0.7), 1.0);
    }
    let paints = [
        palette::rgb(0x8a, 0x4e, 0x2e),
        palette::rgb(0x6a, 0x5a, 0x4a),
        palette::rgb(0x5a, 0x6a, 0x72),
        palette::rgb(0x9a, 0x7a, 0x4a),
        palette::rgb(0x7a, 0x3a, 0x2a),
    ];
    // A car: a 1.3 x 0.52 tile body 1.4 m high with a cabin, rust streaks.
    let car = |p: &mut Pen, u: f32, v: f32, z: f32, along_u: bool, c: Color, k: u64| {
        let rust = move |x: i32, zz: i32| {
            let h = hash(seed ^ k, (x * 31 + zz) as u64) % 10;
            if h < 3 { RUST } else if h < 4 { palette::shade(RUST, 0.7) } else if zz % 7 == 0 { palette::shade(c, 0.8) } else { c }
        };
        let (du, dv) = if along_u { (1.3, 0.52) } else { (0.52, 1.3) };
        p.block(u, v, u + du, v + dv, z, z + 0.9 * PX_M, &rust, palette::shade(c, 1.05));
        let (cu0, cv0, cu1, cv1) = if along_u { (u + 0.35, v + 0.05, u + 0.95, v + dv - 0.05) } else { (u + 0.05, v + 0.35, u + du - 0.05, v + 0.95) };
        let glassless = move |x: i32, zz: i32| if zz > 3 && x % 9 > 1 { palette::rgb(0x1a, 0x1c, 0x1e) } else { rust(x, zz) };
        p.block(cu0, cv0, cu1, cv1, z + 0.9 * PX_M, z + 1.45 * PX_M, &glassless, palette::shade(RUST, 1.1));
    };
    let c = |k: u64| paints[(hash(seed, 60 + k) % 5) as usize];
    car(&mut p, 0.2, 0.15, 0.0, true, c(0), 1);
    car(&mut p, 0.2, 0.15, 1.45 * PX_M, true, c(1), 2);
    car(&mut p, 1.35, 0.25, 0.0, false, c(2), 3);
    car(&mut p, 0.3, 1.2, 0.0, true, c(3), 4);
    // Weeds and a young tree through the heap.
    for k in 0..10 {
        let (x, y) = p.at(0.1 + (hash(seed, 80 + k) % 18) as f32 / 10.0, 0.1 + (hash(seed, 90 + k) % 18) as f32 / 10.0, 1.0);
        let g = LEAF[(k % 4) as usize];
        p.blob(x, y - 2.0, 4.0, 2.5, palette::shade(g, 1.2), g, palette::shade(g, 0.7), 4.0);
    }
    let (x, y) = p.at(1.7, 1.6, 0.0);
    p.line((x, y), (x, y - 26.0), palette::rgb(0x5a, 0x44, 0x30), 26.0);
    p.blob(x, y - 34.0, 12.0, 10.0, LEAF[2], LEAF[1], LEAF[0], 40.0);
}

/// The salvage market: packed earth, stalls of trestles under tarps on
/// poles, heaps of salvage, two fire barrels (lit at night) and a rain tank.
fn salvage_market(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    canvas(s, 3, 6.0 * PX_M + 30.0, 12.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let earth = palette::rgb(0x8a, 0x7a, 0x5e);
    p.poly(&[p.at(0.05, 0.05, 1.0), p.at(2.95, 0.05, 1.0), p.at(2.95, 2.95, 1.0), p.at(0.05, 2.95, 1.0)], earth, 1.0, render::snow::FLAT);
    // The rain tank at the back.
    p.tower(2.55, 0.45, 0.3, 0.0, 26.0, &|x, z| if z % 8 == 0 { palette::shade(palette::rgb(0x4a, 0x5a, 0x62), 0.7) } else if x % 6 == 0 { palette::rgb(0x42, 0x50, 0x58) } else { palette::rgb(0x4a, 0x5a, 0x62) });
    let tarps = [palette::rgb(0x3a, 0x6a, 0x9a), palette::rgb(0xb8, 0x6a, 0x2a), palette::rgb(0x6a, 0x7a, 0x4a), palette::rgb(0x9a, 0x9a, 0x8e)];
    let n = [2usize, 3, 4][stage.min(2) as usize];
    let spots = [(0.25f32, 0.35f32), (1.05, 0.35), (1.85, 1.15), (0.25, 1.15)];
    for i in 0..n {
        let (u, v) = spots[i];
        let tz = 2.3 * PX_M;
        for (pu, pv) in [(u, v), (u + 0.7, v), (u, v + 0.5), (u + 0.7, v + 0.5)] {
            let (x, y) = p.at(pu, pv, 0.0);
            p.line((x, y), (x, y - tz), palette::rgb(0x6a, 0x5a, 0x48), tz);
        }
        // Trestle and goods.
        p.block(u + 0.08, v + 0.1, u + 0.62, v + 0.4, 0.0, 9.0, &|_, _| palette::rgb(0x7a, 0x5e, 0x40), palette::rgb(0x8a, 0x6e, 0x4e));
        for k in 0..8 {
            let (x, y) = p.at(u + 0.12 + (k % 4) as f32 * 0.13, v + 0.15 + (k / 4) as f32 * 0.12, 9.0);
            let c = [RUST, CONC, palette::rgb(0xc8, 0xa0, 0x40), palette::rgb(0x5a, 0x7a, 0x8a), palette::rgb(0x6a, 0x8a, 0x4a)][(hash(seed, i as u64 * 10 + k) % 5) as usize];
            p.put(x as i32, y as i32 - 1, c, 11.0);
            p.put(x as i32 + 1, y as i32 - 1, palette::shade(c, 0.8), 11.0);
            p.put(x as i32, y as i32 - 2, palette::shade(c, 1.1), 11.0);
        }
        // The tarp, sagging and sloped to the front.
        let c = tarps[(hash(seed, 100 + i as u64) % 4) as usize];
        let pts = [p.at(u - 0.05, v - 0.05, tz + 6.0), p.at(u + 0.75, v - 0.05, tz + 6.0), p.at(u + 0.75, v + 0.6, tz - 6.0), p.at(u - 0.05, v + 0.6, tz - 6.0)];
        p.poly(&pts, c, tz, render::snow::SLOPE_GENTLE);
        let (a, b) = (p.at(u - 0.05, v + 0.6, tz - 6.0), p.at(u + 0.75, v + 0.6, tz - 6.0));
        p.line(a, b, palette::shade(c, 0.7), tz);
    }
    // Fire barrels.
    for (u, v) in [(0.6f32, 2.3f32), (2.3, 2.2)] {
        p.tower(u, v, 0.11, 0.0, 10.0, &|x, z| if z == 3 || z == 7 { palette::shade(RUST, 0.6) } else if x % 3 == 0 { palette::shade(RUST, 0.8) } else { RUST });
        let (x, y) = p.at(u, v, 10.0);
        for dz in 0..6 {
            for dx in -2i32..=2 {
                if dx.abs() * 2 + dz <= 6 {
                    let c = if dz < 2 { palette::rgb(0xff, 0xd0, 0x60) } else { palette::rgb(0xff, 0x80, 0x30) };
                    p.lamp(x as i32 + dx, y as i32 - dz, c, palette::rgb(0x5a, 0x3a, 0x2a), 14.0);
                }
            }
        }
    }
}

/// The fire barrels' spots in the salvage market (their light and smoke).
pub const BARRELS: [(f32, f32); 2] = [(0.6, 2.3), (2.3, 2.2)];

/// The survivors' gardens: rows of raised beds (more as the week goes on),
/// a plastic tunnel, a rain tank, a scarecrow of our own design.
fn gardens(s: &mut Sprite, seed: u64, stage: u8, night: bool) {
    canvas(s, 3, 4.0 * PX_M + 20.0, 10.0);
    let mut p = Pen { s, night, o: (0.0, 0.0) };
    let soil = palette::rgb(0x6a, 0x52, 0x3a);
    p.poly(&[p.at(0.05, 0.05, 1.0), p.at(2.95, 0.05, 1.0), p.at(2.95, 2.95, 1.0), p.at(0.05, 2.95, 1.0)], palette::rgb(0x7a, 0x8a, 0x4a), 1.0, render::snow::FLAT);
    let beds = [2usize, 4, 6][stage.min(2) as usize];
    for b in 0..beds {
        let (u, v) = (0.2 + (b % 2) as f32 * 1.35, 0.2 + (b / 2) as f32 * 0.9);
        p.block(u, v, u + 1.15, v + 0.6, 0.0, 4.0, &|x, _| if x % 9 == 0 { palette::shade(TIMBER, 0.8) } else { TIMBER }, soil);
        for k in 0..6 {
            let (x, y) = p.at(u + 0.12 + k as f32 * 0.18, v + 0.3, 4.0);
            let c = LEAF[((k + b) % 4) as usize];
            let ripe = (hash(seed, (b * 10 + k) as u64) % 4 == 0) && stage >= 1;
            p.blob(x, y - 3.0, 4.0, 3.0, palette::shade(c, 1.2), c, palette::shade(c, 0.7), 8.0);
            if ripe {
                p.put(x as i32, y as i32 - 4, palette::rgb(0xd8, 0x3a, 0x2a), 9.0);
            }
        }
    }
    // The tunnel along the back right, a half drum of milky plastic.
    if stage >= 1 {
        let (v0, v1) = (2.05f32, 2.85f32);
        for i in 0..=40 {
            let u = 0.3 + 2.4 * i as f32 / 40.0;
            for j in 0..=24 {
                let a = j as f32 / 24.0 * std::f32::consts::PI;
                let v = (v0 + v1) * 0.5 - a.cos() * (v1 - v0) * 0.5;
                let z = a.sin() * 2.2 * PX_M;
                let (x, y) = p.at(u, v, z);
                let rib = i % 6 == 0;
                let c = if rib { palette::rgb(0xb8, 0xc0, 0xb8) } else { palette::shade(palette::rgb(0xd8, 0xe0, 0xd6), 0.9 + a.cos() * 0.1) };
                p.put(x as i32, y as i32, c, z);
            }
        }
    }
    // The rain tank and the scarecrow.
    p.tower(2.7, 0.3, 0.2, 0.0, 18.0, &|x, _| if x % 5 == 0 { palette::rgb(0x2e, 0x3a, 0x44) } else { palette::rgb(0x3a, 0x4a, 0x56) });
    let (x, y) = p.at(1.4, 1.5, 0.0);
    p.line((x, y), (x, y - 22.0), TIMBER, 22.0);
    p.line((x - 7.0, y - 17.0), (x + 7.0, y - 17.0), TIMBER, 22.0);
    p.blob(x, y - 24.0, 3.0, 3.0, palette::rgb(0xd8, 0xc0, 0x80), palette::rgb(0xc0, 0xa8, 0x6a), palette::rgb(0x9a, 0x84, 0x52), 26.0);
    for dz in 0..8 {
        p.put(x as i32 - 1, y as i32 - 10 - dz, palette::rgb(0x6a, 0x3a, 0x4a), 20.0);
        p.put(x as i32 + 1, y as i32 - 10 - dz, palette::rgb(0x6a, 0x3a, 0x4a), 20.0);
        p.put(x as i32, y as i32 - 10 - dz, palette::rgb(0x7a, 0x4a, 0x5a), 20.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces() -> Vec<PropKind> {
        PropKind::ALL.iter().copied().filter(|k| *k != PropKind::SteamVent).collect()
    }

    #[test]
    fn every_piece_draws_and_lights_at_night() {
        for k in pieces() {
            for stage in 0..3u8 {
                let mask = if k.is_wall() { 0b0101 | M_TOWER } else { 0 };
                let mut d = Sprite::new(1, 1);
                draw(k, 7, stage, mask, false, &mut d);
                let mut n = Sprite::new(1, 1);
                draw(k, 7, stage, mask, true, &mut n);
                let opaque = d.px.iter().filter(|c| (**c >> 24) >= 0x80).count();
                assert!(opaque > 300, "{k:?} stage {stage} draws only {opaque} px");
                assert!(d.px.iter().all(|c| (*c >> 24) != 0xFE), "{k:?} glows by day");
                let lit = n.px.iter().filter(|c| (**c >> 24) == 0xFE).count();
                // Dark by design: the old ruins, the stage 4 wrecks and
                // gardens, and a ruined tower until people live in it.
                let dark = matches!(k, PropKind::Ruins | PropKind::Wrecks | PropKind::Gardens)
                    || (k == PropKind::RuinTower && stage < 2);
                if !dark {
                    assert!(lit > 0, "{k:?} stage {stage} has no lights at night");
                }
            }
        }
    }

    /// Round 2: the keep and the market grow with the town (more drawn at
    /// each stage), and the keep's night is many lit windows.
    #[test]
    fn the_keep_and_the_market_grow() {
        for k in [PropKind::Keep, PropKind::MarketStalls] {
            let lit = |stage| {
                let mut n = Sprite::new(1, 1);
                draw(k, 5, stage, 0, true, &mut n);
                (n.px.iter().filter(|c| (**c >> 24) == 0xFE).count(), n.px.iter().filter(|c| (**c >> 24) >= 0x80).count())
            };
            let (l0, o0) = lit(0);
            let (l1, o1) = lit(1);
            let (l2, o2) = lit(2);
            assert!(o2 > o1 && o1 > o0 / 2, "{k:?} size by stage {o0} {o1} {o2}");
            assert!(l2 >= l1 && l1 > l0, "{k:?} lights by stage {l0} {l1} {l2}");
        }
        let mut n = Sprite::new(1, 1);
        draw(PropKind::Keep, 5, 2, 0, true, &mut n);
        let lit = n.px.iter().filter(|c| (**c >> 24) == 0xFE).count();
        assert!(lit > 350, "the castle's night is {lit} lit px");
    }

    fn obj(kind: PropKind, x: i32, y: i32) -> CityObj {
        CityObj {
            arch: 0,
            x,
            y,
            w: kind.size(),
            h: kind.size(),
            level: 0,
            kind: render::ObjKind::SetPiece,
            storeys: 1,
            style: kind.code(),
            stage: render::city::Stage::Finished,
            seed: 9,
            front: 1,
            t: 0.0,
            kit: 0,
            wear: render::Wear::default(),
            driveway: 0,
        }
    }

    /// The pieces are where the sim put them; walls learn their neighbours,
    /// towers and gates; a realistic world draws none.
    #[test]
    fn pieces_come_from_the_sims_sites() {
        let mut map = map::generate(5, 60, 60);
        // A lane crossing the wall line at x = 20.
        let mut t = map.at(20, 10);
        t.kind = map::Kind::Dirt;
        map.set(20, 10, t);
        let mut city = vec![obj(PropKind::Keep, 30, 30), obj(PropKind::MarketStalls, 36, 30)];
        for x in 14..27 {
            if x != 20 {
                city.push(obj(PropKind::Wall, x, 10));
            }
        }
        let n = city.len();
        let plan = from_city(&map, &mut city, Theme::FantasyKingdom);
        assert!(city.is_empty(), "the sites leave the city list");
        assert_eq!(plan.len(), n);
        assert!(plan.iter().any(|p| p.kind == PropKind::Keep && (p.x, p.y) == (30, 30) && p.stage == 1));
        let wall = |x| plan.iter().find(|p| p.kind == PropKind::Wall && p.x == x).unwrap().mask;
        assert_ne!(wall(19) & M_GATE, 0, "a gate beside the lane");
        assert_ne!(wall(21) & M_GATE, 0, "a gate beside the lane");
        assert_eq!(wall(17) & M_GATE, 0);
        assert_ne!(wall(14) & M_TOWER, 0, "a tower at the end");
        assert_eq!(wall(17) & 0b0101, 0b0101, "a straight run along x");
        let mut realistic = vec![obj(PropKind::Keep, 30, 30)];
        assert!(from_city(&map, &mut realistic, Theme::None).is_empty());
        assert!(realistic.is_empty());
    }

    /// The great tree is about three common oaks tall (art bible §3: a large
    /// oak is 108 px), the keep is the tallest thing in a kingdom.
    #[test]
    fn true_scale() {
        let tall = |k, stage| {
            let mut s = Sprite::new(1, 1);
            draw(k, 3, stage, 0, false, &mut s);
            *s.depth.iter().max().unwrap() as f32
        };
        let tree = tall(PropKind::GreatTree, 0);
        assert!((260.0..420.0).contains(&tree), "great tree {tree} px");
        let keep = tall(PropKind::Keep, 1);
        assert!((180.0..280.0).contains(&keep), "keep {keep} px");
        let castle = tall(PropKind::Keep, 2);
        assert!(castle > keep && castle < 320.0, "castle {castle} px");
    }
}
