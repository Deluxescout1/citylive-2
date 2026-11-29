//! B154: where is each vehicle *drawn*? For every car, bay car and mover the
//! scene holds, the ground the picture shows under its footprint: the tile
//! whose painted top face (or riser, or cliff face) covers the pixel, the
//! painter key and tag there and the colour. A harness reads it and says
//! whether anything stands on grass, water, a wall or a roof.
//!
//! Nothing here runs unless a tool or a test asks for it.

use super::Scene;
use crate::iso::level_px;
use map::Kind as TK;

/// What the picture shows under one sample point of a vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    /// A lane: road, paved, bridge deck, gravel, dirt.
    Lane,
    /// A pavement.
    Sidewalk,
    /// Open ground: grass, meadow, rock, sand, field...
    Ground,
    Water,
    /// A riser, cliff face or retaining wall of the terrain.
    Face,
    /// A city object (wall, roof, plot) or a prop owns the pixel.
    Building,
    /// Nothing painted (sky, or outside the world).
    Nothing,
}

impl Under {
    pub fn name(self) -> &'static str {
        match self {
            Under::Lane => "lane",
            Under::Sidewalk => "sidewalk",
            Under::Ground => "ground",
            Under::Water => "water",
            Under::Face => "terrain-face",
            Under::Building => "building",
            Under::Nothing => "nothing",
        }
    }
}

/// One sample point under a vehicle.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// The point in tile space.
    pub fx: f32,
    pub fy: f32,
    /// The pixel it is drawn at.
    pub px: i32,
    pub py: i32,
    /// The tile the sim puts it on, and that tile's kind.
    pub tile: (i32, i32),
    pub tile_kind: TK,
    /// The tile whose painted face covers the pixel, and its kind.
    pub drawn_tile: (i32, i32),
    pub drawn_kind: TK,
    pub under: Under,
    /// The painter key at the pixel (even = a city object, odd = ground).
    pub key: u16,
    /// The static layer's tag byte and colour there.
    pub tag: u8,
    pub rgb: [u8; 3],
    /// A lane tile whose pixel is vegetation green: the road is not painted.
    pub green_lane: bool,
    /// Would the draw show the vehicle at this pixel? (Its painter key must
    /// reach the pixel's depth, as `TrafficRenderer::draw` tests it.) A point
    /// behind a hill or a building is not on show, so it cannot be "on grass".
    pub visible: bool,
}

/// Where a vehicle belongs in the scene's lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Traffic,
    Parked,
    Mover,
}

/// One vehicle's audit.
#[derive(Clone, Debug)]
pub struct VehAudit {
    pub source: Source,
    pub idx: usize,
    pub kind: &'static str,
    pub style: &'static str,
    /// Tile space centre, heading, lift.
    pub x: f32,
    pub y: f32,
    pub dir: (f32, f32),
    pub lift: f32,
    /// Drawn pixel of the centre (the wheels).
    pub sx: i32,
    pub sy: i32,
    /// Body length in px (for crops).
    pub len_px: i32,
    pub samples: Vec<Sample>,
    pub state: &'static str,
}

fn tri(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let s = |p1: (f32, f32), p2: (f32, f32), p3: (f32, f32)| {
        (p1.0 - p3.0) * (p2.1 - p3.1) - (p2.0 - p3.0) * (p1.1 - p3.1)
    };
    let d1 = s(p, a, b);
    let d2 = s(p, b, c);
    let d3 = s(p, c, a);
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

fn quad(p: (f32, f32), q: [(f32, f32); 4]) -> bool {
    tri(p, q[0], q[1], q[2]) || tri(p, q[0], q[2], q[3])
}

impl Scene {
    /// The map the picture is drawn from (landforms flattened, soft ground).
    pub fn drawn_map(&self) -> &map::TileMap {
        &self.draw_map
    }

    /// The tile whose top, riser or cliff face the picture shows at pixel
    /// `(px, py)`: front-most diagonal first, as the painter draws them.
    fn face_at(&self, px: f32, py: f32) -> Option<((i32, i32), bool)> {
        let hw = map::iso_consts::half_w() as f32;
        let hh = map::iso_consts::half_h() as f32;
        let u = (px - self.cam.ox as f32) / hw;
        let d0 = (py - self.cam.oy as f32) / hh;
        let reach = (18.0 * map::iso_consts::height_unit() as f32 / hh).ceil() as i32 + 3;
        let base = d0.floor() as i32;
        let lv = |t: &map::Tile, x: i32, y: i32| -> [f32; 4] {
            let d = self.draw_map.soft_dz(x, y);
            [0, 1, 2, 3].map(|i| t.corner[i] as f32 + d[i] as f32 / crate::iso::height_unit() as f32)
        };
        for dd in ((base - 3)..=(base + reach)).rev() {
            let k0 = u.round() as i32;
            for k in (k0 - 3)..=(k0 + 3) {
                if (dd + k) & 1 != 0 {
                    continue;
                }
                let (x, y) = ((dd + k) / 2, (dd - k) / 2);
                if !self.draw_map.in_bounds(x, y) {
                    continue;
                }
                let t = self.draw_map.at(x, y);
                let p = self.cam.corners(x, y, lv(&t, x, y));
                if quad((px, py), p) {
                    return Some(((x, y), false));
                }
                for dir in 0..2 {
                    let (dx, dy, mine, theirs) = if dir == 0 {
                        (1, 0, [1usize, 2usize], [0usize, 3usize])
                    } else {
                        (0, 1, [3usize, 2usize], [0usize, 1usize])
                    };
                    let nb = self.draw_map.at(x + dx, y + dy);
                    let nl = lv(&nb, x + dx, y + dy);
                    let (a, b) = if dir == 0 {
                        (
                            self.cam.project((x + 1) as f32, y as f32, level_px(nl[theirs[0]])),
                            self.cam.project((x + 1) as f32, (y + 1) as f32, level_px(nl[theirs[1]])),
                        )
                    } else {
                        (
                            self.cam.project(x as f32, (y + 1) as f32, level_px(nl[theirs[0]])),
                            self.cam.project((x + 1) as f32, (y + 1) as f32, level_px(nl[theirs[1]])),
                        )
                    };
                    // Level with its neighbour a tile has no face (the painter
                    // draws one only for a drop or a riser).
                    if (a.1 - p[mine[0]].1).abs() < 0.5 && (b.1 - p[mine[1]].1).abs() < 0.5 {
                        continue;
                    }
                    if quad((px, py), [p[mine[0]], p[mine[1]], b, a]) {
                        return Some(((x, y), true));
                    }
                }
            }
        }
        None
    }

    /// One point on the ground, as drawn.
    pub fn audit_point(&self, fx: f32, fy: f32, lift: f32, vkey: u16) -> Sample {
        let z = self.actor_map.ground_px(fx, fy) + lift as i32;
        let (sx, sy) = self.cam.project(fx, fy, z);
        let (px, py) = (sx as i32, sy as i32);
        let tile = (fx.floor() as i32, fy.floor() as i32);
        let tile_kind = self.map.at(tile.0, tile.1).kind;
        let w = self.static_layer.w as i32;
        let h = self.static_layer.h as i32;
        let inside = px >= 0 && py >= 0 && px < w && py < h;
        let (key, tag, rgb) = if inside {
            let i = (py * w + px) as usize;
            let c = self.static_layer.px()[i];
            let key = self.static_layer.depth().map(|d| d[i]).unwrap_or(0);
            (key, (c >> 24) as u8, [crate::palette::r(c), crate::palette::g(c), crate::palette::b(c)])
        } else {
            (0, 0, [0; 3])
        };
        let (drawn_tile, face) = self.face_at(sx, sy).unwrap_or((tile, false));
        let drawn_kind = self.draw_map.at(drawn_tile.0, drawn_tile.1).kind;
        let by_kind = |k: TK| match k {
            TK::Road | TK::Paved | TK::Bridge | TK::Gravel | TK::Dirt => Under::Lane,
            TK::Sidewalk => Under::Sidewalk,
            TK::Water => Under::Water,
            _ => Under::Ground,
        };
        let under = if !inside || key == 0 {
            Under::Nothing
        } else if key & 1 == 0 {
            Under::Building
        } else if face {
            Under::Face
        } else if self.driveways.contains_point(fx, fy) {
            Under::Sidewalk
        } else {
            by_kind(drawn_kind)
        };
        let green_lane = under == Under::Lane
            && rgb[1] as i32 > rgb[0] as i32 + 10
            && rgb[1] as i32 > rgb[2] as i32 + 10;
        let visible = inside && key <= vkey;
        Sample { fx, fy, px, py, tile, tile_kind, drawn_tile, drawn_kind, under, key, tag, rgb, green_lane, visible }
    }

    /// The painter key a vehicle is drawn with (as `TrafficRenderer::draw`).
    fn vehicle_key(&self, x: f32, y: f32) -> u16 {
        let mut key = crate::actors::actor_key(x.floor() as i32, y.floor() as i32);
        let ci = y.floor() as i32 * self.map.w + x.floor() as i32;
        if ci >= 0 {
            if let Some(&ck) = self.city_key.get(ci as usize) {
                key = key.max(ck);
            }
        }
        key
    }

    /// Five points under a body: the centre and the four wheel corners, pulled
    /// in a little so a car at a kerb is judged by its wheels.
    fn audit_body(&self, x: f32, y: f32, dir: (f32, f32), len_px: i32, wid_px: i32, lift: f32) -> Vec<Sample> {
        let vkey = self.vehicle_key(x, y);
        let hw = map::iso_consts::half_w() as f32;
        let l = len_px as f32 / hw * 0.5 * 0.8;
        let w = wid_px as f32 / hw * 0.5 * 0.8;
        let dn = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-4);
        let (dx, dy) = (dir.0 / dn, dir.1 / dn);
        let (nx, ny) = (-dy, dx);
        let mut out = vec![self.audit_point(x, y, lift, vkey)];
        for (a, b) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            out.push(self.audit_point(x + dx * l * a + nx * w * b, y + dy * l * a + ny * w * b, lift, vkey));
        }
        out
    }

    /// Every road vehicle, parked car and rail/bus mover the scene draws.
    pub fn audit_vehicles(&self) -> Vec<VehAudit> {
        let mut out = Vec::new();
        for (list, source) in [(&self.traffic, Source::Traffic), (&self.parked, Source::Parked)] {
            for (i, b) in list.iter().enumerate() {
                let (l, w, _) = b.style.dims();
                let samples = self.audit_body(b.x, b.y, b.dir, l as i32, w as i32, b.lift);
                let z = self.actor_map.ground_px(b.x, b.y) + b.lift as i32;
                let (sx, sy) = self.cam.project(b.x, b.y, z);
                out.push(VehAudit {
                    source,
                    idx: i,
                    kind: kind_name(b.kind),
                    style: b.style.name(),
                    x: b.x,
                    y: b.y,
                    dir: b.dir,
                    lift: b.lift,
                    sx: sx as i32,
                    sy: sy as i32,
                    len_px: l as i32,
                    samples,
                    state: if b.wreck != 0 { "wreck" } else if b.brake { "braking" } else { "" },
                });
            }
        }
        use crate::rail::Kind as RK;
        for (i, m) in self.movers.iter().enumerate() {
            let name = match m.kind {
                RK::Tram => "tram",
                RK::Train => "train",
                RK::Bus => "bus",
                _ => continue,
            };
            let len = match m.kind {
                RK::Bus => 28,
                _ => 26,
            } * map::iso_consts::tile_k();
            let wid = 9 * map::iso_consts::tile_k();
            let mut samples = self.audit_body(m.x, m.y, m.dir, len, wid, 0.0);
            for c in 0..(m.cars as usize).min(8) {
                let (tx, ty) = m.trail[c];
                samples.push(self.audit_point(tx, ty, 0.0, self.vehicle_key(tx, ty)));
            }
            let z = self.actor_map.ground_px(m.x, m.y);
            let (sx, sy) = self.cam.project(m.x, m.y, z);
            out.push(VehAudit {
                source: Source::Mover,
                idx: i,
                kind: name,
                style: "",
                x: m.x,
                y: m.y,
                dir: m.dir,
                lift: 0.0,
                sx: sx as i32,
                sy: sy as i32,
                len_px: len,
                samples,
                state: "",
            });
        }
        out
    }
}

fn kind_name(k: crate::traffic::Kind) -> &'static str {
    use crate::traffic::Kind::*;
    match k {
        Cart => "cart",
        Car => "car",
        Van => "van",
        Taxi => "taxi",
        Bus => "bus",
        Truck => "truck",
        Emergency => "emergency",
        Ev => "ev",
        Bike => "bike",
    }
}
