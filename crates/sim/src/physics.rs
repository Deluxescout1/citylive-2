//! B202/D182: nothing passes through anything. One world-collision audit for
//! every kind of thing that moves.
//!
//! Each mover is reduced to its **ground body** (a box in tile space, the same
//! box the renderer stands its sprite on) and checked, every frame it is
//! sampled, against:
//!
//! * the building footprints (the engine's own inset of a built plot),
//! * the retaining walls between two levels,
//! * the trees' trunks, bushes, boulders and logs,
//! * the street furniture (lamp poles, sign posts, signal posts),
//! * water (a land mover) or land (a boat),
//! * the other movers (two bodies may touch, never overlap),
//! * its own surface (a car on the pavement or a lawn, a walker on a
//!   carriageway outside a crossing, a train off its rails).
//!
//! The audit reads the sim and never changes it. The `physics-check` tool runs
//! it over many worlds and adds the creatures the sim does not own (wildlife).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::collide::{drivable_lot, Aabb};
use crate::people::{Figure, Pose, Prop};
use crate::rail::MoverKind;
use crate::traffic::VehicleKind;
use crate::landmarks::LandmarkKind;
use crate::{LotKind, Sim};

/// What a body belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Person,
    Car,
    Bus,
    Lorry,
    Emergency,
    Bike,
    Cart,
    Train,
    Tram,
    Boat,
    Animal,
    Bird,
    Plane,
    /// A fish, a duck, a swan: must stay in the water.
    Swimmer,
}

impl Kind {
    pub const ALL: [Kind; 14] = [
        Kind::Person,
        Kind::Car,
        Kind::Bus,
        Kind::Lorry,
        Kind::Emergency,
        Kind::Bike,
        Kind::Cart,
        Kind::Train,
        Kind::Tram,
        Kind::Boat,
        Kind::Animal,
        Kind::Bird,
        Kind::Plane,
        Kind::Swimmer,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Kind::Person => "person",
            Kind::Car => "car",
            Kind::Bus => "bus",
            Kind::Lorry => "lorry",
            Kind::Emergency => "emergency",
            Kind::Bike => "bike",
            Kind::Cart => "cart",
            Kind::Train => "train",
            Kind::Tram => "tram",
            Kind::Boat => "boat",
            Kind::Animal => "animal",
            Kind::Bird => "bird",
            Kind::Plane => "plane",
            Kind::Swimmer => "swimmer",
        }
    }
    /// A road vehicle (traffic).
    pub fn road(self) -> bool {
        matches!(self, Kind::Car | Kind::Bus | Kind::Lorry | Kind::Emergency | Kind::Bike | Kind::Cart)
    }
    /// Something on foot (or paw, or claw).
    pub fn foot(self) -> bool {
        matches!(self, Kind::Person | Kind::Animal | Kind::Bird)
    }
    fn of_vehicle(k: VehicleKind) -> Kind {
        match k {
            VehicleKind::Car | VehicleKind::Taxi | VehicleKind::Ev | VehicleKind::Van => Kind::Car,
            VehicleKind::Truck => Kind::Lorry,
            VehicleKind::Bus => Kind::Bus,
            VehicleKind::Emergency => Kind::Emergency,
            VehicleKind::Bike => Kind::Bike,
            VehicleKind::Cart => Kind::Cart,
        }
    }
}

/// What a body went through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Hit {
    Building,
    Wall,
    Tree,
    /// A bush, a boulder, a log.
    Plant,
    /// A lamp pole, a sign post, a signal post.
    Furniture,
    /// A land mover in water.
    Water,
    /// A boat on land.
    Land,
    /// Another mover (any overlap beyond touching).
    Mover,
    /// The wrong surface: a car on the pavement, a person on the carriageway.
    Pavement,
    Lawn,
    Carriageway,
    OffRails,
}

impl Hit {
    pub const ALL: [Hit; 12] = [
        Hit::Building,
        Hit::Wall,
        Hit::Tree,
        Hit::Plant,
        Hit::Furniture,
        Hit::Water,
        Hit::Land,
        Hit::Mover,
        Hit::Pavement,
        Hit::Lawn,
        Hit::Carriageway,
        Hit::OffRails,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Hit::Building => "building",
            Hit::Wall => "wall",
            Hit::Tree => "tree",
            Hit::Plant => "bush/rock/log",
            Hit::Furniture => "lamp/sign/signal",
            Hit::Water => "water",
            Hit::Land => "land",
            Hit::Mover => "mover",
            Hit::Pavement => "on pavement",
            Hit::Lawn => "on lawn/verge",
            Hit::Carriageway => "on carriageway",
            Hit::OffRails => "off rails",
        }
    }
    /// The classes the brief wants at zero: through something solid, or on the
    /// wrong surface.
    pub fn must_be_zero(self) -> bool {
        !matches!(self, Hit::Mover)
    }
}

/// One body on the ground this frame.
#[derive(Clone, Debug)]
pub struct Body {
    pub kind: Kind,
    /// Ground box, tile units.
    pub b: Aabb,
    /// Heading (unit-ish).
    pub dir: (f32, f32),
    /// Moving now (a walker walking, a vehicle rolling).
    pub moving: bool,
    /// Bodies with the same group never collide with each other (a train's
    /// units, a walker and their dog).
    pub group: u64,
    /// Exempt from the building/wall/prop tests (a worker on a site, a body
    /// stepping through its own doorway, a figure on a scaffold).
    pub on_site: bool,
    /// A wreck may touch another wreck (that is the crash).
    pub wreck: bool,
    /// Index into the source list (traffic vehicle, figure, transport mover), for the notes.
    pub src: u32,
    pub note: &'static str,
    /// A figure's pose and prop codes (0 for everything else), for the notes.
    pub pose: u8,
    pub prop: u8,
}

impl Body {
    pub fn centre(&self) -> (f32, f32) {
        self.b.centre()
    }
}

/// A worst case, for the crops.
#[derive(Clone, Debug)]
pub struct Case {
    pub kind: Kind,
    pub hit: Hit,
    pub x: f32,
    pub y: f32,
    pub depth: f32,
    pub frame: u32,
    pub text: String,
}

/// What the audit found over a run.
#[derive(Default, Clone, Debug)]
pub struct Report {
    pub frames: u32,
    /// Body-frames per kind.
    pub seen: BTreeMap<Kind, u64>,
    /// Body-frames with each fault, per kind.
    pub counts: BTreeMap<(Kind, Hit), u64>,
    /// Mover/mover: overlapping pairs summed over frames, by the two kinds.
    pub pairs: BTreeMap<(Kind, Kind), u64>,
    /// Pairs deeper than `DEEP`.
    pub deep_pairs: u64,
    pub deepest: f32,
    /// The worst few per (kind, hit), deepest first.
    pub worst: BTreeMap<(Kind, Hit), Vec<Case>>,
    /// Body-frames overlapping another mover (for the 1 % target).
    pub mover_overlap_frames: u64,
    /// The same counts split by the layer that put the body there.
    pub by_source: BTreeMap<(Kind, Hit, &'static str), u64>,
    /// Diagnostics: every fault's line, up to `log_cap` (0 = none).
    pub log_cap: usize,
    pub log: Vec<String>,
}

/// A mover overlap deeper than this (tiles, ~5 px) is "deep".
pub const DEEP: f32 = 0.12;
/// How many cases to keep per class.
const KEEP: usize = 6;

impl Report {
    pub fn total(&self, hit: Hit) -> u64 {
        self.counts.iter().filter(|((_, h), _)| *h == hit).map(|(_, v)| *v).sum()
    }
    pub fn body_frames(&self) -> u64 {
        self.seen.values().sum()
    }
    pub fn merge(&mut self, o: &Report) {
        self.frames += o.frames;
        for (k, v) in &o.seen {
            *self.seen.entry(*k).or_default() += v;
        }
        for (k, v) in &o.counts {
            *self.counts.entry(*k).or_default() += v;
        }
        for (k, v) in &o.pairs {
            *self.pairs.entry(*k).or_default() += v;
        }
        self.deep_pairs += o.deep_pairs;
        self.deepest = self.deepest.max(o.deepest);
        self.mover_overlap_frames += o.mover_overlap_frames;
        if self.log.len() < self.log_cap {
            self.log.extend(o.log.iter().take(self.log_cap - self.log.len()).cloned());
        }
        for (k, v) in &o.by_source {
            *self.by_source.entry(*k).or_default() += v;
        }
        for (k, v) in &o.worst {
            for c in v {
                keep(self.worst.entry(*k).or_default(), c.clone());
            }
        }
    }
    fn add(&mut self, b: &Body, hit: Hit, depth: f32, text: impl FnOnce() -> String) {
        *self.counts.entry((b.kind, hit)).or_default() += 1;
        *self.by_source.entry((b.kind, hit, b.note)).or_default() += 1;
        let logging = self.log.len() < self.log_cap;
        let list = self.worst.entry((b.kind, hit)).or_default();
        if logging || list.len() < KEEP || list.last().is_some_and(|c| depth > c.depth) {
            let (x, y) = b.centre();
            let t = text();
            if logging {
                self.log.push(format!("[{} {}] {t}", b.kind.name(), hit.name()));
            }
            keep(list, Case { kind: b.kind, hit, x, y, depth, frame: self.frames, text: t });
        }
    }
    /// A table: one row per kind, one column per fault.
    pub fn table(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!("{:<10} {:>9}", "kind", "frames"));
        for h in Hit::ALL {
            s.push_str(&format!(" {:>8}", short(h)));
        }
        s.push('\n');
        for k in Kind::ALL {
            let n = self.seen.get(&k).copied().unwrap_or(0);
            if n == 0 {
                continue;
            }
            s.push_str(&format!("{:<10} {:>9}", k.name(), n));
            for h in Hit::ALL {
                let c = self.counts.get(&(k, h)).copied().unwrap_or(0);
                s.push_str(&format!(" {:>8}", if c == 0 { "-".to_string() } else { c.to_string() }));
            }
            s.push('\n');
        }
        s.push_str(&format!(
            "mover overlap: {} of {} body-frames ({:.3} %), {} deep pairs (> {DEEP} tile), deepest {:.2}\n",
            self.mover_overlap_frames,
            self.body_frames(),
            100.0 * self.mover_overlap_frames as f64 / self.body_frames().max(1) as f64,
            self.deep_pairs,
            self.deepest
        ));
        if !self.by_source.is_empty() {
            s.push_str("by source:");
            for ((k, h, n), c) in &self.by_source {
                s.push_str(&format!(" {}/{}/{n} {c};", k.name(), short(*h)));
            }
            s.push('\n');
        }
        if !self.pairs.is_empty() {
            s.push_str("pairs:");
            for ((a, b), n) in &self.pairs {
                s.push_str(&format!(" {}-{} {n};", a.name(), b.name()));
            }
            s.push('\n');
        }
        s
    }
}

fn short(h: Hit) -> &'static str {
    match h {
        Hit::Building => "bldg",
        Hit::Wall => "wall",
        Hit::Tree => "tree",
        Hit::Plant => "plant",
        Hit::Furniture => "furn",
        Hit::Water => "water",
        Hit::Land => "land",
        Hit::Mover => "mover",
        Hit::Pavement => "pavemt",
        Hit::Lawn => "lawn",
        Hit::Carriageway => "carrwy",
        Hit::OffRails => "offrail",
    }
}

fn keep(list: &mut Vec<Case>, c: Case) {
    list.push(c);
    list.sort_by(|a, b| b.depth.partial_cmp(&a.depth).unwrap_or(std::cmp::Ordering::Equal));
    list.truncate(KEEP);
}

/// A post or a trunk: a disc on the ground.
#[derive(Clone, Copy, Debug)]
struct Post {
    x: f32,
    y: f32,
    r: f32,
    hit: Hit,
    what: u8,
}

/// The fixed world, indexed once per sampled window (the city changes slowly).
pub struct World {
    w: i32,
    h: i32,
    /// Per tile: the building lot covering it (index + 1), 0 = none.
    bld: Vec<u32>,
    /// Building boxes by lot index.
    boxes: HashMap<u32, Aabb>,
    posts: HashMap<(i32, i32), Vec<Post>>,
    rail: HashSet<(i32, i32)>,
    tram: HashSet<(i32, i32)>,
    /// Tiles a car may leave the lane for (a car place's plot, a house's drive).
    car_ok: HashSet<(i32, i32)>,
    motor: bool,
}

/// The engine's inset of a built plot (`render::city::CityObj::footprint`).
pub const BUILT_INSET: f32 = 0.13;

/// Does a lot of this kind put a building on its plot (rather than a lawn, a
/// car park, a plaza)?
pub fn builds_on_plot(k: LotKind) -> bool {
    !(drivable_lot(k)
        || matches!(
            k,
            LotKind::Park
                | LotKind::Cemetery
                | LotKind::Landmark(LandmarkKind::Plaza)
                | LotKind::Landmark(LandmarkKind::Zoo)
                | LotKind::Landmark(LandmarkKind::Stadium)
        ))
}

impl World {
    pub fn of(s: &Sim) -> World {
        let (w, h) = (s.map.w, s.map.h);
        let mut bld = vec![0u32; (w * h) as usize];
        let mut boxes = HashMap::new();
        let mut car_ok = HashSet::new();
        for (i, l) in s.lots.iter().enumerate() {
            if !builds_on_plot(l.kind) {
                if drivable_lot(l.kind) {
                    for y in l.y - 1..=l.y + l.h {
                        for x in l.x - 1..=l.x + l.w {
                            car_ok.insert((x, y));
                        }
                    }
                }
                continue;
            }
            let id = i as u32 + 1;
            boxes.insert(
                id,
                Aabb {
                    x0: l.x as f32 + BUILT_INSET,
                    y0: l.y as f32 + BUILT_INSET,
                    x1: (l.x + l.w) as f32 - BUILT_INSET,
                    y1: (l.y + l.h) as f32 - BUILT_INSET,
                },
            );
            let house = l.kind == LotKind::House;
            let drive = house && s.lot_driveway_spec(l).has_driveway();
            for y in l.y..l.y + l.h {
                for x in l.x..l.x + l.w {
                    if !s.map.in_bounds(x, y) || s.map.at(x, y).kind.is_lane() {
                        continue;
                    }
                    if drive && s.driveway_covers_tile(l, x, y) {
                        car_ok.insert((x, y));
                        continue;
                    }
                    bld[(y * w + x) as usize] = id;
                }
            }
            if drive {
                if let Some((mt, dir)) = map::driveways::mouth_tile_and_dir(l.x, l.y, l.w, l.h, l.front, s.lot_driveway_spec(l)) {
                    car_ok.insert(mt);
                    car_ok.insert((mt.0 + dir.0, mt.1 + dir.1));
                }
            }
        }
        let mut posts: HashMap<(i32, i32), Vec<Post>> = HashMap::new();
        for y in 0..h {
            for x in 0..w {
                let t = s.map.at(x, y);
                let (r, hit, what) = match t.prop {
                    map::Prop::Tree { size, .. } => (if size > 0 { 0.08 } else { 0.05 }, Hit::Tree, 0),
                    map::Prop::Bush(_) => (0.16, Hit::Plant, 1),
                    map::Prop::Boulder(_) => (0.18, Hit::Plant, 2),
                    map::Prop::Log(_) => (0.15, Hit::Plant, 3),
                    _ => continue,
                };
                posts.entry((x, y)).or_default().push(Post { x: x as f32 + 0.5, y: y as f32 + 0.5, r, hit, what });
            }
        }
        let sw = &s.streetworks;
        for &(x, y) in &sw.lamps {
            let (fx, fy) = lamp_foot(&s.map, x, y);
            posts.entry((x, y)).or_default().push(Post { x: fx, y: fy, r: 0.035, hit: Hit::Furniture, what: 10 });
        }
        for &(x, y, _) in &sw.signs {
            let (px, py) = map::posts::sign_foot(&s.map, x, y);
            posts.entry((x, y)).or_default().push(Post { x: px, y: py, r: 0.03, hit: Hit::Furniture, what: 11 });
        }
        for &(x, y) in &sw.lights {
            let (px, py) = map::posts::signal_foot(&s.map, x, y);
            posts.entry((x, y)).or_default().push(Post { x: px, y: py, r: 0.035, hit: Hit::Furniture, what: 12 });
        }
        let mut rail: HashSet<(i32, i32)> = s.rail.line.iter().chain(&s.rail.twin).chain(&s.rail.sidings).copied().collect();
        if let Some(y) = s.rail.yard {
            for ty in y.y..y.y + y.h {
                for tx in y.x..y.x + y.w {
                    rail.insert((tx, ty));
                }
            }
        }
        let tram = s.rail.tram_line.iter().copied().collect();
        World { w, h, bld, boxes, posts, rail, tram, car_ok, motor: s.motor_traffic() }
    }

    fn lot_at(&self, x: i32, y: i32) -> u32 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        self.bld[(y * self.w + x) as usize]
    }
}

/// Where a street lamp's pole stands (`render::street::lamp_geom`): at the kerb
/// side of its lane tile, 15.5 px (of a 35.8 px tile step) off the centre.
pub fn lamp_foot(map: &map::TileMap, x: i32, y: i32) -> (f32, f32) {
    let lane = |x: i32, y: i32| map.in_bounds(x, y) && map.at(x, y).kind.is_lane();
    // The renderer's `runs_along_x`: lanes either side along x.
    let along_x = lane(x - 1, y) || lane(x + 1, y);
    let (px, py) = if along_x { (0, 1) } else { (1, 0) };
    if lane(x + px, y + py) && lane(x - px, y - py) {
        return map::posts::lamp_foot(map, x, y);
    }
    let side = if !lane(x + px, y + py) { 1.0 } else { -1.0 };
    let off = 15.5 / 35.78 * side;
    (x as f32 + 0.5 + px as f32 * off, y as f32 + 0.5 + py as f32 * off)
}

/// The height step across edge `e` (`[+x, +y, -x, -y]`) of tile `(x, y)` to its
/// neighbour, whatever stands on it (0 = the two meet level).
fn edge_step(map: &map::TileMap, x: i32, y: i32, e: usize) -> i32 {
    let (dx, dy) = [(1, 0), (0, 1), (-1, 0), (0, -1)][e & 3];
    if !map.in_bounds(x + dx, y + dy) {
        return 0;
    }
    let (a, bb) = (map.at(x, y).corner, map.at(x + dx, y + dy).corner);
    // Same height along the shared edge: no step to walk off.
    match e & 3 {
        0 => (a[1] as i32 - bb[0] as i32).abs().max((a[2] as i32 - bb[3] as i32).abs()),
        1 => (a[3] as i32 - bb[0] as i32).abs().max((a[2] as i32 - bb[1] as i32).abs()),
        2 => (a[0] as i32 - bb[1] as i32).abs().max((a[3] as i32 - bb[2] as i32).abs()),
        _ => (a[0] as i32 - bb[3] as i32).abs().max((a[1] as i32 - bb[2] as i32).abs()),
    }
}

/// B202: the retaining wall's height across edge `e` of tile `(x, y)` (0 = no
/// wall there, or one the ground meets level).
pub fn wall_step(map: &map::TileMap, x: i32, y: i32, e: usize) -> i32 {
    let (dx, dy) = [(1, 0), (0, 1), (-1, 0), (0, -1)][e & 3];
    if !map.in_bounds(x, y) || !map.in_bounds(x + dx, y + dy) {
        return 0;
    }
    let wall = map::types::edge_works(map.at(x, y).aux, e) == 2 || map::types::edge_works(map.at(x + dx, y + dy).aux, (e + 2) % 4) == 2;
    if wall { edge_step(map, x, y, e) } else { 0 }
}

fn depth(a: &Aabb, b: &Aabb) -> f32 {
    (a.x1.min(b.x1) - a.x0.max(b.x0)).min(a.y1.min(b.y1) - a.y0.max(b.y0))
}

/// How far a disc reaches into a box (0 or less = clear).
fn disc_depth(b: &Aabb, p: &Post) -> f32 {
    let cx = p.x.clamp(b.x0, b.x1);
    let cy = p.y.clamp(b.y0, b.y1);
    let d = ((p.x - cx).powi(2) + (p.y - cy).powi(2)).sqrt();
    if d > 0.0 {
        p.r - d
    } else {
        // The centre is inside the box: as deep as the nearest side plus the radius.
        p.r + (p.x - b.x0).min(b.x1 - p.x).min(p.y - b.y0).min(b.y1 - p.y)
    }
}

/// A person's ground body: half a shoulder width (0.07 tile, ~0.8 m with the
/// sprite's outline) either way.
pub const PERSON_HALF: f32 = 0.07;

/// The ground bodies of everything the sim moves, now.
pub fn bodies(s: &Sim, people: &[Figure], tags: &[u8]) -> Vec<Body> {
    let mut out = Vec::new();
    for (i, v) in s.traffic.vehicles.iter().enumerate() {
        let (_, d) = v.pose();
        out.push(Body {
            kind: Kind::of_vehicle(v.kind),
            b: v.footprint(),
            dir: d,
            moving: v.vel > 0.05,
            group: 1 << 40 | i as u64,
            on_site: false,
            wreck: v.wreck,
            src: i as u32,
            note: "traffic",
            pose: 0,
            prop: 0,
        });
    }
    let mut weekly = Vec::new();
    s.weekly_vehicles_into(&mut weekly);
    for (i, v) in weekly.iter().enumerate() {
        let (_, d) = v.pose();
        out.push(Body {
            kind: Kind::of_vehicle(v.kind),
            b: v.footprint(),
            dir: d,
            moving: v.vel > 0.05,
            group: 2 << 40 | i as u64,
            on_site: false,
            wreck: false,
            src: i as u32,
            note: "weekly",
            pose: 0,
            prop: 0,
        });
    }
    for (i, f) in people.iter().enumerate() {
        let (kind, half) = match f.prop {
            Prop::Fox | Prop::FoxStill => (Kind::Animal, 0.06),
            Prop::Pigeon | Prop::PigeonPeck => (Kind::Bird, 0.025),
            Prop::PigeonFlyA | Prop::PigeonFlyB => continue,
            Prop::BikeA | Prop::BikeB => (Kind::Bike, 0.08),
            _ if f.pose == Pose::Object => continue,
            _ => (Kind::Person, PERSON_HALF),
        };
        let d = match f.dir & 3 {
            0 => (1.0, 0.0),
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            _ => (0.0, -1.0),
        };
        out.push(Body {
            kind,
            b: Aabb::around(f.x, f.y, half, half),
            dir: d,
            moving: matches!(f.pose, Pose::Walk | Pose::Run | Pose::Play),
            group: 3 << 40 | i as u64,
            on_site: f.open || f.lift > 0 || f.gait.door.is_some(),
            wreck: false,
            src: i as u32,
            note: FIGURE_SOURCES[tags.get(i).copied().unwrap_or(5) as usize],
            pose: f.pose.to_u8(),
            prop: f.prop.to_u8(),
        });
    }
    for (i, m) in s.rail.movers.iter().enumerate() {
        let group = 4 << 40 | i as u64;
        match m.kind {
            MoverKind::Train | MoverKind::Tram => {
                let kind = if m.kind == MoverKind::Train { Kind::Train } else { Kind::Tram };
                let hidden = m.hidden_units(&s.rail.portals);
                let units = m.cars as usize + 1;
                let pitch = if m.kind == MoverKind::Train { crate::rail::UNIT_BACK } else { 0.62 };
                let half = if m.kind == MoverKind::Train { crate::rail::UNIT_HALF * 0.9 } else { 0.3 };
                for u in 0..units.min(9) {
                    let bit = if u == 0 { 1u16 << 8 } else { 1u16 << (u - 1) };
                    if hidden & bit != 0 {
                        continue;
                    }
                    let back = u as f32 * pitch;
                    let ((x, y), d) = m.tram_pose_at((m.travelled - back).max(0.0));
                    let along_x = d.0.abs() >= d.1.abs();
                    let (hx, hy) = if along_x { (half, 0.15) } else { (0.15, half) };
                    out.push(Body {
                        kind,
                        b: Aabb::around(x, y, hx, hy),
                        dir: d,
                        moving: m.dwell <= 0.0,
                        group,
                        on_site: false,
                        wreck: false,
                        src: i as u32,
                        note: "rail",
                        pose: 0,
                        prop: 0,
                    });
                }
            }
            MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship => {
                let ((x, y), d) = m.boat_pose();
                let half = match m.kind {
                    MoverKind::Ship => 1.2,
                    MoverKind::Ferry => 0.5,
                    _ => 0.3,
                };
                let along_x = d.0.abs() >= d.1.abs();
                let (hx, hy) = if along_x { (half, half * 0.4) } else { (half * 0.4, half) };
                out.push(Body {
                    kind: Kind::Boat,
                    b: Aabb::around(x, y, hx, hy),
                    dir: d,
                    moving: true,
                    group,
                    on_site: false,
                    wreck: false,
                    src: i as u32,
                    note: "boat",
                    pose: 0,
                    prop: 0,
                });
            }
            MoverKind::Aircraft if m.lift <= 0 => {
                let ((x, y), d) = m.pose();
                out.push(Body {
                    kind: Kind::Plane,
                    b: Aabb::around(x, y, 0.5, 0.5),
                    dir: d,
                    moving: true,
                    group,
                    on_site: false,
                    wreck: false,
                    src: i as u32,
                    note: "taxiing",
                    pose: 0,
                    prop: 0,
                });
            }
            _ => {}
        }
    }
    out
}

/// Audit one frame: every body against the world and against each other.
pub fn audit_frame(s: &Sim, w: &World, bodies: &[Body], rep: &mut Report) {
    rep.frames += 1;
    for b in bodies {
        *rep.seen.entry(b.kind).or_default() += 1;
        check_ground(s, w, b, rep);
    }
    // Mover against mover, through a one-tile hash of the centres.
    let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (i, b) in bodies.iter().enumerate() {
        let c = b.centre();
        cells.entry((c.0.floor() as i32, c.1.floor() as i32)).or_default().push(i);
    }
    let mut hit = vec![0.0f32; bodies.len()];
    let mut partner = vec![usize::MAX; bodies.len()];
    for (&(cx, cy), list) in &cells {
        for dy in -2..=2 {
            for dx in -2..=2 {
                let Some(other) = cells.get(&(cx + dx, cy + dy)) else { continue };
                for &i in list {
                    for &j in other {
                        if j <= i {
                            continue;
                        }
                        let (a, b) = (&bodies[i], &bodies[j]);
                        if a.group == b.group || (a.wreck && b.wreck) {
                            continue;
                        }
                        // Two people standing together (a chat, a queue, a
                        // bench) are a group, not a collision: only a body on
                        // the move can walk into another.
                        if a.kind.foot() && b.kind.foot() && !(a.moving || b.moving) {
                            continue;
                        }
                        // A boat and a land mover never meet (a bridge is above);
                        // a fish or a duck is under or beside a hull.
                        if a.kind == Kind::Swimmer || b.kind == Kind::Swimmer || (a.kind == Kind::Boat) != (b.kind == Kind::Boat) {
                            continue;
                        }
                        if !a.b.overlaps(&b.b) {
                            continue;
                        }
                        let d = depth(&a.b, &b.b);
                        let (ka, kb) = if a.kind <= b.kind { (a.kind, b.kind) } else { (b.kind, a.kind) };
                        *rep.pairs.entry((ka, kb)).or_default() += 1;
                        if d > DEEP {
                            rep.deep_pairs += 1;
                        }
                        rep.deepest = rep.deepest.max(d);
                        if d > hit[i] {
                            hit[i] = d;
                            partner[i] = j;
                        }
                        if d > hit[j] {
                            hit[j] = d;
                            partner[j] = i;
                        }
                    }
                }
            }
        }
    }
    for (i, b) in bodies.iter().enumerate() {
        if hit[i] > 0.0 {
            rep.mover_overlap_frames += 1;
            let o = &bodies[partner[i]];
            let d = hit[i];
            rep.add(b, Hit::Mover, d, || {
                format!(
                    "{} {} #{} ({:.2},{:.2}) dir {:?} moving {} site {} pose {} vs {} {} #{} ({:.2},{:.2}) dir {:?} moving {} site {} pose {} depth {d:.2}",
                    b.kind.name(), b.note, b.src, b.centre().0, b.centre().1, b.dir, b.moving, b.on_site, b.pose,
                    o.kind.name(), o.note, o.src, o.centre().0, o.centre().1, o.dir, o.moving, o.on_site, o.pose
                )
            });
        }
    }
}

fn check_ground(s: &Sim, w: &World, b: &Body, rep: &mut Report) {
    let map = &s.map;
    let (cx, cy) = b.centre();
    let (ctx, cty) = (cx.floor() as i32, cy.floor() as i32);
    if !map.in_bounds(ctx, cty) {
        return;
    }
    let ct = map.at(ctx, cty);
    let rail_kind = matches!(b.kind, Kind::Train | Kind::Tram);
    let skin = if b.kind.foot() { 0.02 } else { 0.08 };
    let (x0, x1) = ((b.b.x0 + skin).floor() as i32, (b.b.x1 - skin).floor() as i32);
    let (y0, y1) = ((b.b.y0 + skin).floor() as i32, (b.b.y1 - skin).floor() as i32);
    let what = |b: &Body| format!("{} {} #{} pose {} prop {} at ({cx:.2},{cy:.2}) dir {:?} moving {} on {:?}", b.kind.name(), b.note, b.src, b.pose, b.prop, b.dir, b.moving, ct.kind);
    if matches!(b.kind, Kind::Boat | Kind::Swimmer) {
        // The hull's centre must float (a boat under a bridge floats too).
        if !ct.kind.is_water() && ct.kind != map::Kind::Bridge && ct.aux & map::AUX_BRIDGE == 0 {
            rep.add(b, Hit::Land, 0.5, || what(b));
        }
        return;
    }
    // Water: the body's centre in water that is not a bridge (a train on its
    // own viaduct is on rails).
    if ct.kind.is_water() && ct.aux & map::AUX_BRIDGE == 0 && !(rail_kind && w.rail.contains(&(ctx, cty))) && b.kind != Kind::Plane {
        rep.add(b, Hit::Water, 0.5, || what(b));
    }
    if !b.on_site {
        // Buildings.
        let mut worst = 0.0f32;
        let mut lot = 0;
        for ty in y0..=y1 {
            for tx in x0..=x1 {
                let id = w.lot_at(tx, ty);
                if id == 0 {
                    continue;
                }
                let bb = w.boxes[&id];
                // Only the part of the box over this tile counts (a drive or a
                // lane tile inside the plot is not under the building).
                let tile = Aabb { x0: (tx as f32).max(bb.x0), y0: (ty as f32).max(bb.y0), x1: ((tx + 1) as f32).min(bb.x1), y1: ((ty + 1) as f32).min(bb.y1) };
                let d = depth(&b.b, &tile);
                if d > skin && d > worst {
                    worst = d;
                    lot = id;
                }
            }
        }
        if worst > 0.0 && !(rail_kind && w.rail.contains(&(ctx, cty))) {
            let l = &s.lots[lot as usize - 1];
            rep.add(b, Hit::Building, worst, || format!("{} into {:?} lot {},{} {}x{} front {} stage {:?} depth {worst:.2}", what(b), l.kind, l.x, l.y, l.w, l.h, l.front, l.stage));
        }
        // Walls: a retaining wall on an edge the body's box straddles, between
        // two tiles at different heights.
        let mut wall = None;
        for ty in y0..=y1 {
            for tx in x0..=x1 {
                if !map.in_bounds(tx, ty) {
                    continue;
                }
                let t = map.at(tx, ty);
                for (e, (dx, dy)) in [(1, 0), (0, 1), (-1, 0), (0, -1)].iter().enumerate() {
                    if map::types::edge_works(t.aux, e) != 2 {
                        continue;
                    }
                    let (nx, ny) = (tx + dx, ty + dy);
                    if nx < x0 || nx > x1 || ny < y0 || ny > y1 || !map.in_bounds(nx, ny) {
                        continue;
                    }
                    let step = edge_step(map, tx, ty, e);
                    if step > 0 {
                        wall = Some((tx, ty, e, step));
                    }
                }
            }
        }
        if let Some((tx, ty, e, step)) = wall {
            rep.add(b, Hit::Wall, step as f32, || format!("{} across a wall at {tx},{ty} edge {e} step {step}", what(b)));
        }
        // Trees, plants, furniture.
        let mut worst: [(f32, Option<Post>); 3] = [(0.0, None); 3];
        for ty in y0 - 1..=y1 + 1 {
            for tx in x0 - 1..=x1 + 1 {
                let Some(list) = w.posts.get(&(tx, ty)) else { continue };
                for p in list {
                    let d = disc_depth(&b.b, p);
                    if d <= 0.01 {
                        continue;
                    }
                    let k = match p.hit {
                        Hit::Tree => 0,
                        Hit::Plant => 1,
                        _ => 2,
                    };
                    // A bird walks under a bush, and so does a rabbit.
                    if k == 1 && (b.kind == Kind::Bird || (p.what == 1 && b.kind == Kind::Animal && b.b.x1 - b.b.x0 <= 0.1)) {
                        continue;
                    }
                    if d > worst[k].0 {
                        worst[k] = (d, Some(*p));
                    }
                }
            }
        }
        for (d, p) in worst {
            if let Some(p) = p {
                rep.add(b, p.hit, d, || format!("{} through {} at ({:.2},{:.2}) depth {d:.2}", what(b), post_name(p.what), p.x, p.y));
            }
        }
    }
    // Surface.
    if b.kind.road() && b.kind != Kind::Bike {
        if !ct.kind.is_lane() && !w.car_ok.contains(&(ctx, cty)) && !rail_kind {
            let in_place = s.lots.iter().any(|l| l.covers(ctx, cty) && (drivable_lot(l.kind) || (l.kind == LotKind::House && s.driveway_covers_point(l, cx, cy))));
            if !in_place {
                let hit = if ct.kind == map::Kind::Sidewalk { Hit::Pavement } else { Hit::Lawn };
                rep.add(b, hit, 0.5, || what(b));
            }
        }
    } else if b.kind == Kind::Person && w.motor && b.moving {
        if crate::sidewalks::jaywalking(map, cx, cy) {
            rep.add(b, Hit::Carriageway, 0.5, || what(b));
        }
    } else if b.kind == Kind::Train {
        if !w.rail.contains(&(ctx, cty)) {
            rep.add(b, Hit::OffRails, 0.5, || what(b));
        }
    } else if b.kind == Kind::Tram && !w.tram.contains(&(ctx, cty)) && !ct.kind.is_lane() && !w.rail.contains(&(ctx, cty)) {
        rep.add(b, Hit::OffRails, 0.5, || what(b));
    }
}

fn post_name(w: u8) -> &'static str {
    match w {
        0 => "a tree trunk",
        1 => "a bush",
        2 => "a boulder",
        3 => "a log",
        10 => "a lamp pole",
        11 => "a sign post",
        _ => "a signal post",
    }
}

/// Which layer put a figure on the street (`Sim::people_view_tagged`).
pub const FIGURE_SOURCES: [&str; 6] = ["resident", "bay walker", "weekly", "little lives", "waiting", "figure"];

impl Sim {
    /// The same figures as [`Sim::people_view_into`], each tagged with the layer
    /// that drew it (an index into [`FIGURE_SOURCES`]).
    pub fn people_view_tagged(&self, out: &mut Vec<Figure>, tags: &mut Vec<u8>) {
        out.clear();
        tags.clear();
        let t = self.motion_smooth();
        let hour = ((t + self.clock_offset) / 3600.0).rem_euclid(24.0);
        let world = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: self.motor_traffic() };
        let mut seg = Vec::new();
        for k in 0..5u8 {
            seg.clear();
            match k {
                0 => self.people.view_planned_into(&world, hour, t, self.weekday(), &mut seg),
                1 => self.bay_walkers(hour, &mut seg),
                2 => self.weekly_figures(hour, t, &mut seg),
                3 => self.little_lives_into(hour, t, &mut seg),
                _ => self.waiting_figures(hour, &mut seg),
            }
            self.people.shelter_filter(&mut seg);
            tags.extend(std::iter::repeat_n(k, seg.len()));
            out.extend_from_slice(&seg);
        }
        if self.motor_traffic() {
            self.keep_to_pavement(out);
            let mut i = 0;
            let mut keep_tags = Vec::with_capacity(tags.len());
            out.retain(|f| {
                let k = f.gait.door.map_or(true, |d| d.phase != 255);
                if k {
                    keep_tags.push(tags[i]);
                }
                i += 1;
                k
            });
            *tags = keep_tags;
        }
        {
            let mut i = 0;
            let mut keep_tags = Vec::with_capacity(tags.len());
            let w = crate::people::World { map: &self.map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor: self.motor_traffic() };
            out.retain(|f| {
                let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
                let k = f.open || f.lift > 0 || f.gait.door.is_some() || matches!(f.pose, Pose::Walk | Pose::Run) || !self.map.in_bounds(tx, ty)
                    || self.map.at(tx, ty).kind == map::Kind::Sidewalk || self.map.at(tx, ty).kind.is_lane()
                    || crate::people::clear_ground(&w, f.x, f.y);
                if k {
                    keep_tags.push(tags[i]);
                }
                i += 1;
                k
            });
            *tags = keep_tags;
        }
        self.make_room(out);
    }

    /// B202: one audit frame of everything the sim moves, at this instant.
    pub fn physics_frame(&self, w: &World, extra: &[Body], rep: &mut Report) {
        let (mut people, mut tags) = (Vec::new(), Vec::new());
        self.people_view_tagged(&mut people, &mut tags);
        let mut b = bodies(self, &people, &tags);
        b.extend_from_slice(extra);
        // Only what is drawn: on screen, in front of the horizon belt.
        b.retain(|b| {
            let (x, y) = b.centre();
            let (tx, ty) = (x.floor() as i32, y.floor() as i32);
            self.map.in_bounds(tx, ty) && self.in_view(tx, ty, 0) && !self.behind_horizon(tx, ty)
        });
        audit_frame(self, w, &b, rep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pace;

    fn town(seed: u64, biome: map::Biome, days: f64) -> Sim {
        let vp = map::world_for_viewport(2347, 480);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, (vp.w as f32 * 0.5, vp.h as f32 * 0.5), Some(biome));
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        s
    }

    /// B202: the whole audit over a few worlds, day and night (run by hand:
    /// `cargo test -p sim --release physics_audit -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn physics_audit() {
        let mut all = Report::default();
        let seeds: Vec<u64> = std::env::var("SEEDS").ok().map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or(vec![7, 3]);
        for seed in seeds {
            for biome in [map::Biome::Temperate, map::Biome::Desert] {
                let mut s = town(seed, biome, 30.0);
                let mut rep = Report::default();
                for hour in [8.0, 13.0, 17.5, 22.5] {
                    s.run_to((s.time / 86400.0).floor() * 86400.0 + 86400.0 + hour * 3600.0);
                    let w = World::of(&s);
                    for step in 0..600 {
                        crate::jn_tests::tick(&mut s);
                        if step % 4 == 0 {
                            s.physics_frame(&w, &[], &mut rep);
                        }
                    }
                }
                println!("== seed {seed} {biome:?}\n{}", rep.table());
                all.merge(&rep);
            }
        }
        println!("== all\n{}", all.table());
        for (k, v) in &all.worst {
            for c in v.iter().take(2) {
                println!("  [{} {}] {}", k.0.name(), k.1.name(), c.text);
            }
        }
    }
}

/// B202: the largest share (0..1) of a step that still lands somewhere a body
/// may be, found by halving: continuous in where the step starts, so a body
/// that runs out of room slows its side-step instead of snapping back.
/// B309 r2: how far a body whose centre is `c` (across a retaining wall on
/// `line`) is pushed to keep `lim` clear of it: to the side its centre is on,
/// unless that lands it inside a building and the other side is open ground.
/// A graded tower lot has its retaining wall on the lot edge, and a child
/// walking out along that edge (centre exactly on the line, so "the side it is
/// on" was the far one) was put 0.1 tiles inside a 21-storey tower's walls (the
/// gate's 40-day `person-in`, four worlds).
pub(crate) fn wall_push(c: f32, line: f32, lim: f32, lands: &dyn Fn(f32) -> bool) -> f32 {
    let (own, other) = if c < line { (line - lim - c, line + lim - c) } else { (line + lim - c, line - lim - c) };
    if !lands(own) && lands(other) {
        other
    } else {
        own
    }
}

fn room(fits: &dyn Fn(f32) -> bool) -> f32 {
    if fits(1.0) {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..7 {
        let mid = (lo + hi) * 0.5;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// B202: the trunks, plants and street posts round `(x, y)` (tiles either
/// side) as `(x, y, radius)`, for a body of half width `half`.
fn posts_near(s: &Sim, signs: &HashMap<(i32, i32), u8>, x: f32, y: f32, half: f32, posts: &mut Vec<(f32, f32, f32)>) {
    let map = &s.map;
    let sw = &s.streetworks;
    let (tx, ty) = (x.floor() as i32, y.floor() as i32);
    posts.clear();
    for y in ty - 1..=ty + 1 {
        for x in tx - 1..=tx + 1 {
            if !map.in_bounds(x, y) {
                continue;
            }
            let r = match map.at(x, y).prop {
                map::Prop::Tree { size, .. } => if size > 0 { 0.08 } else { 0.05 },
                map::Prop::Bush(_) | map::Prop::Log(_) if half > 0.03 => 0.16,
                map::Prop::Boulder(_) => 0.18,
                _ => 0.0,
            };
            if r > 0.0 {
                posts.push((x as f32 + 0.5, y as f32 + 0.5, r));
            }
            if sw.lamps.contains(&(x, y)) {
                let (px, py) = lamp_foot(map, x, y);
                posts.push((px, py, 0.035));
            }
            if signs.contains_key(&(x, y)) {
                let (px, py) = map::posts::sign_foot(map, x, y);
                posts.push((px, py, 0.03));
            }
            if sw.lights.contains(&(x, y)) {
                let (px, py) = map::posts::signal_foot(map, x, y);
                posts.push((px, py, 0.035));
            }
        }
    }
}

/// A figure's ground half width, by what it is (0 = not a body on the ground).
pub fn figure_half(f: &Figure) -> f32 {
    match f.prop {
        Prop::Fox | Prop::FoxStill => 0.06,
        Prop::Pigeon | Prop::PigeonPeck => 0.025,
        Prop::PigeonFlyA | Prop::PigeonFlyB => 0.0,
        Prop::BikeA | Prop::BikeB => 0.08,
        _ if f.pose == Pose::Object => 0.0,
        _ => PERSON_HALF,
    }
}

/// B202: how strongly an encounter at `along` (tiles, along the way the
/// walker goes) pushes, 0..1: fully while the two bodies are level (within
/// `need`), easing in (smoothstep) over the two body widths before that.
fn ease(need: f32, along: f32) -> f32 {
    let a = along.abs();
    if a <= need {
        return 1.0;
    }
    let t = ((3.0 * need - a) / (2.0 * need)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// B247: how much of a push across a walker's way is on (0..1): none at a
/// turn of its line, all of it a fifth of a tile either side (smoothstep).
fn turn_fade(f: &Figure) -> f32 {
    let t = (f.gait.turn / 0.2).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// B202: which side a body passes something on, from where its own way
/// already runs (`ac`: the other thing's offset across the way, so the body
/// goes to `-side`): the side it is already on, and dead on line, keep right
/// (a walker heading +x keeps to -y, -x to +y, +y to +x, -y to -x).
fn pass_side(ac: f32, dir: u8) -> f32 {
    if ac.abs() > 0.02 {
        return ac.signum();
    }
    match dir & 3 {
        0 => 1.0,
        1 => -1.0,
        2 => -1.0,
        _ => 1.0,
    }
}

impl Sim {
    /// B202/D182: bodies on foot make room. A walker who would pass through a
    /// lamp pole, a sign post or a tree trunk steps round it, and two people
    /// who would walk through each other side-step, half each. Every push is
    /// worked out from where the people view put everyone (not from another
    /// push), on a side fixed by where their ways already run, easing in as
    /// they close and out as they part; the pushes add up, and a body takes as
    /// much of its step as there is room for (no wall, pond or traffic). So the
    /// result moves smoothly with the clock: nothing jumps, and the same
    /// instant gives the same street. The last pass of the people view.
    pub(crate) fn make_room(&self, out: &mut [Figure]) {
        if out.is_empty() {
            return;
        }
        // B307: where each body was before the room was made (see the end).
        let start: Vec<(f32, f32)> = out.iter().map(|f| (f.x, f.y)).collect();
        let map = &self.map;
        let motor = self.motor_traffic();
        let w = crate::people::World { map, lots: &self.lots, fields: &self.fields, seed: self.seed, motor };
        let ok = |x: f32, y: f32| {
            crate::people::clear_ground(&w, x, y) && !w.in_park_water(x, y) && !(motor && crate::sidewalks::jaywalking(map, x, y))
        };
        let free = |f: &Figure| f.lift == 0 && f.gait.door.is_none() && figure_half(f) > 0.0;
        let walking = |f: &Figure| matches!(f.pose, Pose::Walk | Pose::Run | Pose::Play);
        // A walker on its own route keeps its line: its legs are matched to
        // the ground of that line (B158b/B179), and a push that turns with it
        // at a corner would jolt it. Everyone else makes room round it.
        let routed = |f: &Figure| f.gait.dist >= 0.0;
        let mut disp = vec![(0.0f32, 0.0f32); out.len()];
        // 1. People and people.
        let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, f) in out.iter().enumerate() {
            if free(f) {
                cells.entry((f.x.floor() as i32, f.y.floor() as i32)).or_default().push(i);
            }
        }
        for (&(cx, cy), list) in &cells {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let Some(other) = cells.get(&(cx + dx, cy + dy)) else { continue };
                    for &i in list {
                        for &j in other {
                            if j <= i {
                                continue;
                            }
                            let (a, b) = (&out[i], &out[j]);
                            if !walking(a) && !walking(b) {
                                continue;
                            }
                            let need = figure_half(a) + figure_half(b) + 0.005;
                            let mover = if walking(a) { a } else { b };
                            let across_y = mover.dir % 2 == 0;
                            let (al, ac) = if across_y { (b.x - a.x, b.y - a.y) } else { (b.y - a.y, b.x - a.x) };
                            // B247: faded out at a walker's turn (its facing,
                            // and so the way they part, flips there).
                            let fade = if walking(a) && walking(b) { turn_fade(a).min(turn_fade(b)) } else { turn_fade(mover) };
                            let k = ease(need, al) * fade;
                            if k <= 0.0 {
                                continue;
                            }
                            // `b` is at `ac` across from `a`: they part along it.
                            let side = pass_side(ac, mover.dir);
                            if side * ac >= need {
                                continue;
                            }
                            // A walker on its own route keeps its line (its
                            // legs are matched to it); the other body makes
                            // room. B247: two route walkers both keep their
                            // lines. They shared the step, but which side two
                            // lines pass on flips when they cross, and a line
                            // leaving a door or stepping at a tile edge crosses
                            // another by 0.04 tiles a quarter second: both
                            // bodies jumped a body width in one frame, faster
                            // than any fade could hide.
                            let (ra, rb) = (routed(a) && walking(a), routed(b) && walking(b));
                            let (sa, sb) = match (ra, rb) {
                                (true, true) => continue,
                                (true, false) => (0.0, 1.0),
                                (false, true) => (1.0, 0.0),
                                _ => (0.5, 0.5),
                            };
                            let deep = need - side * ac;
                            let d = k * (side * (need + 0.3 * deep) - ac);
                            if across_y {
                                disp[i].1 -= d * sa;
                                disp[j].1 += d * sb;
                            } else {
                                disp[i].0 -= d * sa;
                                disp[j].0 += d * sb;
                            }
                        }
                    }
                }
            }
        }
        // 2. Posts and trunks.
        let sw = &self.streetworks;
        let signs: HashMap<(i32, i32), u8> = sw.signs.iter().map(|&(x, y, k)| ((x, y), k)).collect();
        let mut posts: Vec<(f32, f32, f32)> = Vec::with_capacity(8);
        for (i, f) in out.iter().enumerate() {
            if !free(f) {
                continue;
            }
            let half = figure_half(f);
            posts_near(self, &signs, f.x, f.y, half, &mut posts);
            let across_y = f.dir % 2 == 0;
            // B247: a walker on its own route keeps its line past a post too
            // (as it does past people, step 1). A pavement band is 0.16 of a
            // tile, a lamp foot 0.07 and a body 0.14, so a walker cannot pass a
            // post inside the band: it had to be pushed across its way, and
            // that push turns with its facing, so a signal post on a corner
            // threw the walker 0.13 tiles in the frame it turned (its legs and
            // facing then no longer matched its path). It brushes the post
            // instead (under a pixel at phone size; the audit counts it).
            if routed(f) && walking(f) {
                continue;
            }
            for &(px, py, r) in &posts {
                let need = r + half + 0.01;
                // The post's offset from the body.
                let (al, ac) = if across_y { (px - f.x, py - f.y) } else { (py - f.y, px - f.x) };
                let k = ease(need, al);
                if k <= 0.0 {
                    continue;
                }
                let mut side = pass_side(ac, f.dir);
                if side * ac >= need {
                    continue;
                }
                // Out to the clearance plus a third of how deep it started, so
                // two different spots do not end on one line (zero at the edge
                // of the disc: still smooth).
                let full = |side: f32| {
                    let deep = need - side * ac;
                    side * (need + 0.3 * deep) - ac
                };
                // The side the body is on, unless there is no room there (the
                // carriageway past a lamp on the kerb): then the other. The
                // choice rests on where the body's own way runs, which does
                // not change as it closes, so it never flips mid-pass.
                // (Tried level with the post: where the body will pass it.)
                let lands = |d: f32| if across_y { ok(px, f.y - d) } else { ok(f.x - d, py) };
                if !lands(full(side)) && lands(full(-side)) {
                    side = -side;
                }
                let d = k * full(side);
                if across_y {
                    disp[i].1 -= d;
                } else {
                    disp[i].0 -= d;
                }
            }
        }
        // 3. Take the steps (as much of each as there is room for), then keep
        //    a standing body on its own side of a retaining wall.
        for (i, f) in out.iter_mut().enumerate() {
            if !free(f) {
                continue;
            }
            let (ddx, ddy) = disp[i];
            if ddx != 0.0 || ddy != 0.0 {
                let (fx, fy) = (f.x, f.y);
                // A body already inside a plot (a school yard, a crew on its
                // site: the layers put it there on purpose) moves about it.
                let inside = !ok(fx, fy);
                // B247: a body that stands still is not stepped onto a crossing
                // either (a crossing is only carriageway that walkers may cross:
                // a dog walker at the kerb was put 0.1 tiles out on the zebra).
                let still_on_road = |x: f32, y: f32| motor && !walking(f) && crate::sidewalks::on_carriageway(map, x, y);
                let fits = |x: f32, y: f32| !still_on_road(x, y) && if inside { !w.in_park_water(x, y) && !(motor && crate::sidewalks::jaywalking(map, x, y)) } else { ok(x, y) };
                let (mut ddx, mut ddy) = (ddx, ddy);
                let mut k = room(&|k: f32| fits(fx + ddx * k, fy + ddy * k));
                // A body standing still (a chat, a child at play on the spot)
                // that has no room that way makes it along the wall or the
                // kerb instead: it does not move with the clock, so nothing
                // jumps.
                if k < 0.99 && !matches!(f.pose, Pose::Walk | Pose::Run) {
                    for (ax, ay) in [(-ddy, ddx), (ddy, -ddx)] {
                        let k2 = room(&|k: f32| fits(fx + ax * k, fy + ay * k));
                        if k2 > k + 0.05 {
                            (ddx, ddy, k) = (ax, ay, k2);
                        }
                    }
                }
                f.x = fx + ddx * k;
                f.y = fy + ddy * k;
            }
        }
        // 4. A crowd standing still (a park at teatime, a school yard) is
        //    settled a few rounds more: the single pass above parts pairs, not
        //    a ring of ten. Only bodies that keep their place (a child at play
        //    on the spot, someone sitting or chatting next to them) move here,
        //    straight apart, so the walkers' smooth paths are untouched.
        let still = |f: &Figure| free(f) && !matches!(f.pose, Pose::Walk | Pose::Run);
        for _round in 0..4 {
            let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
            for (i, f) in out.iter().enumerate() {
                if still(f) {
                    cells.entry((f.x.floor() as i32, f.y.floor() as i32)).or_default().push(i);
                }
            }
            let mut push = vec![(0.0f32, 0.0f32); out.len()];
            let mut any = false;
            for (&(cx, cy), list) in &cells {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let Some(other) = cells.get(&(cx + dx, cy + dy)) else { continue };
                        for &i in list {
                            for &j in other {
                                if j <= i {
                                    continue;
                                }
                                let (a, b) = (&out[i], &out[j]);
                                // Feet together in a chat is a group, not a collision.
                                if a.pose != Pose::Play && b.pose != Pose::Play {
                                    continue;
                                }
                                let need = figure_half(a) + figure_half(b) + 0.005;
                                let (vx, vy) = (b.x - a.x, b.y - a.y);
                                if vx.abs() >= need || vy.abs() >= need {
                                    continue;
                                }
                                // Apart along the axis they are already furthest
                                // apart on (the bodies are boxes), half each.
                                let (gx, gy) = (need - vx.abs(), need - vy.abs());
                                let tie = if (i + j) % 2 == 0 { 1.0 } else { -1.0 };
                                let sx = if vx != 0.0 { vx.signum() } else { tie };
                                let sy = if vy != 0.0 { vy.signum() } else { -tie };
                                let d = if gx <= gy { (sx * gx * 0.5, 0.0) } else { (0.0, sy * gy * 0.5) };
                                push[i].0 -= d.0;
                                push[i].1 -= d.1;
                                push[j].0 += d.0;
                                push[j].1 += d.1;
                                any = true;
                            }
                        }
                    }
                }
            }
            if !any {
                break;
            }
            for (i, f) in out.iter_mut().enumerate() {
                let (ddx, ddy) = push[i];
                if ddx == 0.0 && ddy == 0.0 {
                    continue;
                }
                let (fx, fy) = (f.x, f.y);
                let inside = !ok(fx, fy);
                let half = figure_half(f);
                posts_near(self, &signs, fx, fy, half, &mut posts);
                // Nor into a trunk or a post it was clear of.
                let clear = |x: f32, y: f32| posts.iter().all(|&(px, py, r)| (px - x).abs().max((py - y).abs()) >= r + half || (px - fx).abs().max((py - fy).abs()) < r + half);
                let fits = |x: f32, y: f32| clear(x, y) && !(motor && crate::sidewalks::on_carriageway(map, x, y)) && if inside { !w.in_park_water(x, y) && !(motor && crate::sidewalks::jaywalking(map, x, y)) } else { ok(x, y) };
                // A little over the gap, so a pair does not end exactly touching.
                let (ddx, ddy) = (ddx * 1.1, ddy * 1.1);
                let k = room(&|k: f32| fits(fx + ddx * k, fy + ddy * k));
                f.x = fx + ddx * k;
                f.y = fy + ddy * k;
            }
        }
        // 5. Solids, the last word: a body still overlapping a built plot, a
        //    trunk, a boulder or a street post (a walker whose line grazes a
        //    facade, a lamp set down where someone stands) is stepped to the
        //    nearest clear spot beside it. Nothing legitimately stands in a
        //    wall, so this is a correction, not a step: it takes the shortest
        //    way out, and only where there is room (never onto a carriageway).
        //
        //    The plots are read once into a tile map, so the test for a body is
        //    a lookup rather than a walk over eight hundred plots (the view is
        //    drawn thirty times a second).
        let (mw, mh) = (map.w as usize, map.h as usize);
        let mut built = vec![false; mw * mh];
        for l in self.lots.iter().filter(|l| builds_on_plot(l.kind)) {
            for ty in l.y.max(0)..(l.y + l.h).min(map.h) {
                for tx in l.x.max(0)..(l.x + l.w).min(map.w) {
                    built[ty as usize * mw + tx as usize] = true;
                }
            }
        }
        let built_at = |tx: i32, ty: i32| {
            tx >= 0 && ty >= 0 && (tx as usize) < mw && (ty as usize) < mh && built[ty as usize * mw + tx as usize]
        };
        let mut ways: Vec<(f32, f32)> = Vec::with_capacity(12);
        for f in out.iter_mut() {
            if !free(f) {
                continue;
            }
            let half = figure_half(f);
            let (fx, fy) = (f.x, f.y);
            let (tx, ty) = (fx.floor() as i32, fy.floor() as i32);
            if !map.in_bounds(tx, ty) {
                continue;
            }
            posts_near(self, &signs, fx, fy, half, &mut posts);
            // The solids it overlaps: an AABB its box has to leave, and how far
            // out of it along each axis.
            ways.clear();
            let mut out_of = |x0: f32, y0: f32, x1: f32, y1: f32| {
                if fx + half <= x0 || fx - half >= x1 || fy + half <= y0 || fy - half >= y1 {
                    return;
                }
                let (l, r) = (x0 - half - 0.011 - fx, x1 + half + 0.011 - fx);
                let (u, d) = (y0 - half - 0.011 - fy, y1 + half + 0.011 - fy);
                ways.push((l, 0.0));
                ways.push((r, 0.0));
                ways.push((0.0, u));
                ways.push((0.0, d));
            };
            // A plot only matters where one stands in the tiles the body
            // reaches (its own, and any its box straddles). A pavement and a
            // carriageway are never under one, so the lookup answers for them.
            let straddles = built_at(tx, ty)
                || built_at((fx - half).floor() as i32, ty)
                || built_at((fx + half).floor() as i32, ty)
                || built_at(tx, (fy - half).floor() as i32)
                || built_at(tx, (fy + half).floor() as i32);
            if straddles {
                for l in self.lots.iter().filter(|l| crate::physics::builds_on_plot(l.kind)) {
                    let (x0, y0) = (l.x as f32 + BUILT_INSET, l.y as f32 + BUILT_INSET);
                    let (x1, y1) = ((l.x + l.w) as f32 - BUILT_INSET, (l.y + l.h) as f32 - BUILT_INSET);
                    out_of(x0, y0, x1, y1);
                }
            }
            if !(routed(f) && walking(f)) {
                for &(px, py, r) in &posts {
                    out_of(px - r, py - r, px + r, py + r);
                }
            }
            // B247: a walker on its own route is only stepped across its line,
            // never along it. Along the line the shortest way out flips from
            // behind the solid to in front of it as the walker passes its
            // middle, so the body was held back and then thrown a fifth of a
            // tile forward in one frame (a lamp foot in a pavement band too
            // narrow to pass it): its legs and facing no longer matched its
            // path. With no room across, it brushes the solid (the audit
            // counts it) rather than jumping.
            if routed(f) && walking(f) {
                let across_y = f.dir % 2 == 0;
                ways.retain(|&(dx, dy)| if across_y { dx == 0.0 } else { dy == 0.0 });
            }
            if ways.is_empty() {
                continue;
            }
            // The shortest way out that lands on open ground (and clear of the
            // other solids); if none does, the shortest that lands on open
            // ground at all (a lamp beside the door is the lesser fault).
            // B247: never onto the carriageway for a body standing still.
            let still_walking = walking(f);
            let open = |x: f32, y: f32, posts_matter: bool| {
                let (cx, cy) = (x.floor() as i32, y.floor() as i32);
                if !map.in_bounds(cx, cy) {
                    return false;
                }
                let tt = map.at(cx, cy);
                if tt.is_water() && tt.aux & map::AUX_BRIDGE == 0 {
                    return false;
                }
                if motor && crate::sidewalks::jaywalking(map, x, y) {
                    return false;
                }
                if motor && !still_walking && crate::sidewalks::on_carriageway(map, x, y) {
                    return false;
                }
                // The grid answers for a whole tile and a plot is inset from
                // it, so a point just inside the tile's edge may still be
                // clear: ask the plots themselves there.
                if built_at(cx, cy) && !crate::people::clear_ground(&w, x, y) {
                    return false;
                }
                !posts_matter || posts.iter().all(|&(qx, qy, r)| (qx - x).abs() >= r + half || (qy - y).abs() >= r + half)
            };
            let mut best: Option<(f32, f32)> = None;
            for posts_matter in [true, false] {
                for &(dx, dy) in &ways {
                    let len = dx.abs() + dy.abs();
                    if best.is_some_and(|(bx, by)| len >= bx.abs() + by.abs()) {
                        continue;
                    }
                    if open(fx + dx, fy + dy, posts_matter) {
                        best = Some((dx, dy));
                    }
                }
                if best.is_some() {
                    break;
                }
            }
            if let Some((dx, dy)) = best {
                f.x = fx + dx;
                f.y = fy + dy;
            }
        }
        // 7. Vehicles: no body on foot stands inside a car, a bus or a train.
        //    A person on a crossing, a passenger at the stop, a walker at a
        //    level crossing: when a vehicle's body reaches them they step
        //    aside, across the way it is going, as far as the ground allows
        //    (the same courtesy a body pays a lamp post). The traffic's tiles
        //    are read into a bit per tile once, so the common case (no vehicle
        //    near) costs nine lookups; only a body beside one is measured
        //    against the vehicles themselves.
        let n_cars = self.traffic.vehicles.len() + self.rail.movers.iter().filter(|m| matches!(m.kind, crate::rail::MoverKind::Train | crate::rail::MoverKind::Tram)).count();
        if n_cars > 0 {
            // Every vehicle's ground box at this instant (a bus, a train's
            // carriages, a tram's bodies), for the test below.
            let mut boxes: Vec<Aabb> = Vec::with_capacity(n_cars * 2);
            let mut occ = vec![0u64; (mw * mh + 63) / 64];
            let mut mark = |b: &Aabb, occ: &mut Vec<u64>| {
                for ty in b.y0.floor() as i32..=b.y1.floor() as i32 {
                    for tx in b.x0.floor() as i32..=b.x1.floor() as i32 {
                        if tx < 0 || ty < 0 || (tx as usize) >= mw || (ty as usize) >= mh {
                            continue;
                        }
                        let i = ty as usize * mw + tx as usize;
                        occ[i / 64] |= 1 << (i % 64);
                    }
                }
            };
            for v in self.traffic.vehicles.iter() {
                let b = v.footprint();
                mark(&b, &mut occ);
                boxes.push(b);
            }
            // B202: the trains and trams are bodies too (the same boxes the
            // audit draws): a passenger at the stop, a walker at the crossing.
            for m in self.rail.movers.iter() {
                if !matches!(m.kind, crate::rail::MoverKind::Train | crate::rail::MoverKind::Tram) {
                    continue;
                }
                let units = m.cars as usize + 1;
                let pitch = if m.kind == crate::rail::MoverKind::Train { crate::rail::UNIT_BACK } else { 0.62 };
                let half = if m.kind == crate::rail::MoverKind::Train { crate::rail::UNIT_HALF * 0.9 } else { 0.3 };
                let hidden = m.hidden_units(&self.rail.portals);
                for u in 0..units.min(9) {
                    let bit = if u == 0 { 1u16 << 8 } else { 1u16 << (u - 1) };
                    if hidden & bit != 0 {
                        continue;
                    }
                    let back = u as f32 * pitch;
                    let ((x, y), d) = m.tram_pose_at((m.travelled - back).max(0.0));
                    let along_x = d.0.abs() >= d.1.abs();
                    let (hx, hy) = if along_x { (half, 0.15) } else { (0.15, half) };
                    let b = Aabb::around(x, y, hx, hy);
                    mark(&b, &mut occ);
                    boxes.push(b);
                }
            }
            let occupied = |tx: i32, ty: i32| {
                tx < 0 || ty < 0 || (tx as usize) >= mw || (ty as usize) >= mh
                    || occ[(ty as usize * mw + tx as usize) / 64] & (1 << ((ty as usize * mw + tx as usize) % 64)) != 0
            };
            for f in out.iter_mut() {
                let half = figure_half(f);
                if !free(f) || half <= 0.0 {
                    continue;
                }
                let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
                let mut near = false;
                'ring: for dy in -1..=1 {
                    for dx in -1..=1 {
                        if occupied(tx + dx, ty + dy) {
                            near = true;
                            break 'ring;
                        }
                    }
                }
                if !near {
                    continue;
                }
                let (fx, fy) = (f.x, f.y);
                let mut hit: Option<Aabb> = None;
                for &b in &boxes {
                    if fx + half > b.x0 && fx - half < b.x1 && fy + half > b.y0 && fy - half < b.y1 {
                        hit = Some(b);
                        break;
                    }
                }
                let Some(b) = hit else { continue };
                // The shortest way out that lands on open ground.
                let ways = [
                    (b.x0 - half - 0.011 - fx, 0.0),
                    (b.x1 + half + 0.011 - fx, 0.0),
                    (0.0, b.y0 - half - 0.011 - fy),
                    (0.0, b.y1 + half + 0.011 - fy),
                ];
                let mut best: Option<(f32, f32)> = None;
                for &(dx, dy) in &ways {
                    let len = dx.abs() + dy.abs();
                    if best.is_some_and(|(bx, by)| len >= bx.abs() + by.abs()) {
                        continue;
                    }
                    let (x, y) = (fx + dx, fy + dy);
                    let (cx, cy) = (x.floor() as i32, y.floor() as i32);
                    if !map.in_bounds(cx, cy) {
                        continue;
                    }
                    let tt = map.at(cx, cy);
                    if tt.is_water() && tt.aux & map::AUX_BRIDGE == 0 {
                        continue;
                    }
                    if built_at(cx, cy) && !crate::people::clear_ground(&w, x, y) {
                        continue;
                    }
                    best = Some((dx, dy));
                }
                if let Some((dx, dy)) = best {
                    f.x = fx + dx;
                    f.y = fy + dy;
                }
            }
        }
        // 6. Every body keeps to its own side of a retaining wall (a walker
        //    whose pavement line runs along the foot of one included: the
        //    clamp is continuous along the wall). A body straddling a tile edge
        //    looks at every tile its box covers, not just its own: the wall it
        //    straddles is the one it would step over. It comes last, after the
        //    pushes, so no push can leave a body over the line.
        //    B247: each wall is a segment along one tile edge, and the body is
        //    kept on the side of it that its centre is on (the clamp used to
        //    push it to the far side of whichever tile's wall it touched, so
        //    two walls meeting at a corner threw a walker 0.2 tiles across the
        //    line in one frame). Past the end of a wall its push fades out over
        //    the body's half width (a walker whose line runs along the foot of
        //    a wall that stops, or turns a corner, eases round the end instead
        //    of being snapped off it), and the pushes across x and across y are
        //    taken together, so the result moves smoothly with the body.
        for f in out.iter_mut() {
            if !free(f) {
                continue;
            }
            let half = figure_half(f);
            let lim = half + 0.03;
            let (x0, x1) = ((f.x - lim).floor() as i32, (f.x + lim).floor() as i32);
            let (y0, y1) = ((f.y - lim).floor() as i32, (f.y + lim).floor() as i32);
            let (mut px, mut py) = (0.0f32, 0.0f32);
            for ty in y0..=y1 {
                for tx in x0..=x1 {
                    if !map.in_bounds(tx, ty) {
                        continue;
                    }
                    for e in 0..4usize {
                        if wall_step(map, tx, ty, e) == 0 {
                            continue;
                        }
                        // The wall line, the span it runs along, and the body's
                        // centre across and along it.
                        let (line, a0, c, a) = match e {
                            0 => (tx as f32 + 1.0, ty as f32, f.x, f.y),
                            1 => (ty as f32 + 1.0, tx as f32, f.y, f.x),
                            2 => (tx as f32, ty as f32, f.x, f.y),
                            _ => (ty as f32, tx as f32, f.y, f.x),
                        };
                        let past = (a0 - a).max(a - (a0 + 1.0)).max(0.0);
                        if past >= half || (c - line).abs() >= lim {
                            continue;
                        }
                        let t = past / half;
                        let wt = 1.0 - t * t * (3.0 - 2.0 * t);
                        let (fx, fy) = (f.x, f.y);
                        let lands = |d: f32| {
                            let (x, y) = if e % 2 == 0 { (fx + wt * d, fy) } else { (fx, fy + wt * d) };
                            crate::people::clear_ground(&w, x, y)
                        };
                        let push = wt * wall_push(c, line, lim, &lands);
                        let slot = if e % 2 == 0 { &mut px } else { &mut py };
                        if push.abs() > slot.abs() {
                            *slot = push;
                        }
                    }
                }
            }
            f.x += px;
            f.y += py;
        }
        // B307: a walker the room-making held back along the way it faces (a
        // kerb, a wall, a post across its line) slides on the way its leg also
        // runs: drawn facing that way, not walking backwards into the wall.
        for (f, &(sx, sy)) in out.iter_mut().zip(&start) {
            if !matches!(f.pose, Pose::Walk | Pose::Run) || f.gait.minor > 3 {
                continue;
            }
            let back = match f.dir {
                0 => sx - f.x,
                1 => sy - f.y,
                2 => f.x - sx,
                _ => f.y - sy,
            };
            if back > 0.005 {
                f.dir = f.gait.minor;
            }
        }
    }
}

#[cfg(test)]
mod b309_wall_tests {
    use super::wall_push;

    #[test]
    fn a_body_on_a_retaining_wall_line_steps_out_of_the_building() {
        // the wall on x = 53, the tower beyond it (x > 53.08 is inside)
        let lands = |d: f32| 53.0 + d <= 53.08;
        let push = wall_push(53.0, 53.0, 0.1, &lands);
        assert!((push + 0.1).abs() < 1e-4, "stepped back out, not in: {push}");
        // open ground on both sides: the side the centre is on, as before
        assert!((wall_push(53.02, 53.0, 0.1, &|_| true) - 0.08).abs() < 1e-4);
        assert!((wall_push(52.98, 53.0, 0.1, &|_| true) + 0.08).abs() < 1e-4);
        // walls on both sides: as before
        assert!((wall_push(53.0, 53.0, 0.1, &|_| false) - 0.1).abs() < 1e-4);
    }
}
