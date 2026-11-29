//! B207 stage 2: the snow city's people — children sledging down the real
//! slopes and snowmen in the gardens the day after a snowfall.
//!
//! Both are figures in the people layer (like the bins and stalls of B77), so
//! they ride its depth test, its damage rects and its lighting. They are
//! derived from the map, the lots and the weather, never stored in the sim:
//! a save cannot see them and the same frame always draws the same ones.
//!
//! Physics (D182): a sledge run is only ever laid on open soft ground (grass,
//! meadow) that falls the whole way, with no tree, wall, lot, road, rail or
//! water on it, so a sledger can never cross a building, a snowbank (the
//! banks are on the lanes) or a street. A snowman stands on a garden or park
//! lawn tile, never on hard ground or under a tree.

use map::{Kind, Prop, TileMap};

use crate::city::{CityObj, ObjKind, Stage};
use crate::people::{Figure, Gait, POSE_OBJECT, POSE_SIT, POSE_WALK, PROP_SLEDGE, PROP_SLEDGE_TOW, PROP_SNOWMAN};
use crate::planting::{C_HARD, C_LOT, C_WATER};

/// Snow deep enough to sledge on and to roll a snowman from (cm).
pub const SLEDGE_CM: f32 = 5.0;
pub const SNOWMAN_CM: f32 = 4.0;
/// A snowman goes up the day after the snow: this many hours after it stopped.
pub const SNOWMAN_AGE_H: f32 = 12.0;
/// The most runs and snowmen one frame carries (cost is a few figures).
const MAX_RUNS: usize = 14;
const MAX_SNOWMEN: usize = 40;

/// One sledge run: from the top tile centre to the bottom, straight down a
/// slope along one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// 0 = +x, 1 = +y, 2 = -x, 3 = -y (the people layer's directions).
    pub dir: u8,
    /// Levels fallen top to bottom.
    pub drop: f32,
}

/// What the scene keeps between frames: the runs and the garden spots, found
/// once per map/city (they only change when the town does).
#[derive(Default)]
pub struct Winter {
    key: Option<(u64, usize, i32, i32)>,
    pub runs: Vec<Run>,
    pub snowmen: Vec<(f32, f32, bool)>,
}

fn soft(k: Kind) -> bool {
    matches!(k, Kind::Grass | Kind::Meadow)
}

/// Is this tile open ground a child may slide over (no tree, wall, road...)?
fn free(map: &TileMap, claims: &[u8], derived: &[Option<Prop>], x: i32, y: i32) -> bool {
    if !map.in_bounds(x, y) {
        return false;
    }
    let i = (y * map.w + x) as usize;
    let t = map.at(x, y);
    if !soft(t.kind) || t.prop.is_tree() || matches!(t.prop, Prop::Boulder(_) | Prop::Bush(_) | Prop::Log(_)) {
        return false;
    }
    if claims.get(i).is_some_and(|c| c & (C_HARD | C_LOT | C_WATER) != 0) {
        return false;
    }
    !matches!(derived.get(i).copied().flatten(), Some(Prop::Tree { .. }))
}

fn level(map: &TileMap, x: i32, y: i32) -> f32 {
    map.surface_level_at(x as f32 + 0.5, y as f32 + 0.5)
}

/// Every run on the map, best first: at least one level of fall over two to
/// five free tiles, falling all the way, near the houses (children sledge on
/// the hill behind the town, not on a mountain an hour away).
pub fn find_runs(map: &TileMap, city: &[CityObj], claims: &[u8], derived: &[Option<Prop>]) -> Vec<Run> {
    let homes: Vec<(i32, i32)> = city
        .iter()
        .filter(|o| matches!(o.kind, ObjKind::House | ObjKind::Townhouse | ObjKind::Apartment) && o.stage == Stage::Finished)
        .map(|o| (o.x + o.w / 2, o.y + o.h / 2))
        .collect();
    let near_home = |x: i32, y: i32| homes.iter().any(|&(hx, hy)| (hx - x).abs() + (hy - y).abs() <= 14);
    let mut all: Vec<(f32, Run)> = Vec::new();
    const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    for y in 0..map.h {
        for x in 0..map.w {
            if !free(map, claims, derived, x, y) || !near_home(x, y) {
                continue;
            }
            let top = level(map, x, y);
            for (d, &(dx, dy)) in DIRS.iter().enumerate() {
                let mut prev = top;
                let mut best: Option<(i32, f32)> = None;
                for k in 1..=5 {
                    let (nx, ny) = (x + dx * k, y + dy * k);
                    if !free(map, claims, derived, nx, ny) {
                        break;
                    }
                    let l = level(map, nx, ny);
                    if l > prev + 0.01 {
                        break; // it rises again: the run ends at the dip
                    }
                    prev = l;
                    if k >= 2 && top - l >= 1.0 {
                        best = Some((k, top - l));
                    }
                }
                if let Some((k, drop)) = best {
                    let run = Run {
                        x0: x as f32 + 0.5,
                        y0: y as f32 + 0.5,
                        x1: (x + dx * k) as f32 + 0.5,
                        y1: (y + dy * k) as f32 + 0.5,
                        dir: d as u8,
                        drop,
                    };
                    all.push((drop / k as f32 + 0.15 * k as f32, run));
                }
            }
        }
    }
    all.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<Run> = Vec::new();
    for (_, r) in all {
        if out.iter().any(|o| (o.x0 - r.x0).abs() + (o.y0 - r.y0).abs() < 6.0) {
            continue;
        }
        out.push(r);
        if out.len() >= MAX_RUNS {
            break;
        }
    }
    out
}

/// A snowman spot in front of (some of) the town's houses, and a few on the
/// park lawns. `bool` = on an open lot (a park), for the people layer's key.
pub fn find_snowmen(map: &TileMap, city: &[CityObj], claims: &[u8], derived: &[Option<Prop>]) -> Vec<(f32, f32, bool)> {
    let mut out = Vec::new();
    for o in city.iter().filter(|o| o.stage == Stage::Finished) {
        let h = (o.seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
        match o.kind {
            ObjKind::House | ObjKind::Townhouse | ObjKind::LogCabin => {
                // About two houses in five have children who build one.
                if h % 5 >= 2 {
                    continue;
                }
                let ring: Vec<(i32, i32)> = (0..o.w)
                    .flat_map(|a| [(o.x + a, o.y - 1), (o.x + a, o.y + o.h)])
                    .chain((0..o.h).flat_map(|a| [(o.x - 1, o.y + a), (o.x + o.w, o.y + a)]))
                    .collect();
                if let Some(&(x, y)) = ring
                    .iter()
                    .cycle()
                    .skip((h as usize) % ring.len().max(1))
                    .take(ring.len())
                    .find(|&&(x, y)| free(map, claims, derived, x, y))
                {
                    let jx = ((h >> 4) % 5) as f32 * 0.1 - 0.2;
                    let jy = ((h >> 8) % 5) as f32 * 0.1 - 0.2;
                    out.push((x as f32 + 0.5 + jx, y as f32 + 0.5 + jy, false));
                }
            }
            ObjKind::Park if o.w * o.h >= 4 => {
                // One or two on a park lawn, inside the lot.
                for k in 0..(1 + (h % 2) as i32) {
                    let x = o.x as f32 + 0.5 + ((h >> (3 + k * 5)) % o.w.max(1) as u64) as f32;
                    let y = o.y as f32 + 0.5 + ((h >> (6 + k * 5)) % o.h.max(1) as u64) as f32;
                    let t = map.at(x as i32, y as i32);
                    if !t.kind.is_water() && !t.kind.is_lane() {
                        out.push((x, y, true));
                    }
                }
            }
            _ => {}
        }
        if out.len() >= MAX_SNOWMEN {
            break;
        }
    }
    out
}

impl Winter {
    /// Find the runs and spots again when the map or the town changed.
    pub fn refresh(&mut self, map: &TileMap, city: &[CityObj], claims: &[u8], derived: &[Option<Prop>]) {
        let finished = city.iter().filter(|o| o.stage == Stage::Finished).count();
        let key = (map.seed, finished, map.w, map.h);
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.runs = find_runs(map, city, claims, derived);
        self.snowmen = find_snowmen(map, city, claims, derived);
    }

    /// The winter figures at time `t` (s) for this weather. `hour` is local;
    /// children sledge in daylight, not in a storm or a blizzard. `melt` 0..1
    /// slumps the snowmen (slush, a thin pack).
    pub fn figures(&self, t: f32, depth_cm: f32, age_h: f32, hour: f32, snowing: f32, melt: f32, out: &mut Vec<Figure>) {
        let gait = Gait { dist: -1.0, door: None };
        if depth_cm >= SLEDGE_CM && (9.0..16.5).contains(&hour) && snowing < 0.6 {
            for (i, r) in self.runs.iter().enumerate() {
                let kids = 1 + (i % 3 == 0) as usize + (i % 4 == 1) as usize;
                let len = (r.x1 - r.x0).abs() + (r.y1 - r.y0).abs();
                let down = 1.6 + 0.55 * len;
                let up = 2.6 * len + 2.5;
                let period = down + up + 1.2;
                for k in 0..kids {
                    let seed = (i * 7 + k * 3) as f32;
                    let ph = (t + seed * 2.37).rem_euclid(period);
                    // Side by side across the slope.
                    let side = (k as f32 - (kids - 1) as f32 * 0.5) * 0.28;
                    let (px, py) = if r.dir % 2 == 0 { (0.0, side) } else { (side, 0.0) };
                    let (s, pose, prop, dir) = if ph < down {
                        // Accelerating down the slope.
                        let u = ph / down;
                        (u * u, POSE_SIT, PROP_SLEDGE, r.dir)
                    } else if ph < down + 1.2 {
                        (1.0, crate::people::POSE_STAND, PROP_SLEDGE_TOW, (r.dir + 2) % 4)
                    } else {
                        let u = (ph - down - 1.2) / up;
                        (1.0 - u, POSE_WALK, PROP_SLEDGE_TOW, (r.dir + 2) % 4)
                    };
                    out.push(Figure {
                        x: r.x0 + (r.x1 - r.x0) * s + px,
                        y: r.y0 + (r.y1 - r.y0) * s + py,
                        pose,
                        tone: ((i * 5 + k * 3) % 8) as u8,
                        child: true,
                        prop,
                        dir,
                        open: false,
                        lift: 0,
                        frame: 0,
                        gait,
                    });
                }
            }
        }
        if depth_cm >= SNOWMAN_CM.min(2.0 + 2.0 * (1.0 - melt)) && age_h >= SNOWMAN_AGE_H {
            for &(x, y, open) in &self.snowmen {
                out.push(Figure {
                    x,
                    y,
                    pose: POSE_OBJECT,
                    tone: if melt > 0.35 || depth_cm < 6.0 { 1 } else { 0 },
                    child: false,
                    prop: PROP_SNOWMAN,
                    dir: ((x * 3.1 + y) as i32).rem_euclid(4) as u8,
                    open,
                    lift: 0,
                    frame: 0,
                    gait,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use map::Tile;

    /// A 30x20 lawn with a hill rising to the west and a house at its foot.
    fn hill() -> (TileMap, Vec<CityObj>) {
        let base = Tile { corner: [0; 4], kind: Kind::Grass, prop: Prop::None, aux: 0 };
        let mut m = TileMap::fill(30, 20, base, 7);
        for y in 0..20 {
            for x in 0..30 {
                let l = |xx: i32| (6 - xx).clamp(0, 6) as u8;
                let mut t = m.at(x, y);
                t.corner = [l(x), l(x + 1), l(x + 1), l(x)];
                m.set(x, y, t);
            }
        }
        // A road across the slope at y = 10, and a tree at (2, 4).
        for x in 0..30 {
            let mut t = m.at(x, 10);
            t.kind = Kind::Road;
            m.set(x, 10, t);
        }
        let mut t = m.at(2, 4);
        t.prop = Prop::Tree { species: map::TreeSpecies::Oak, size: 0, variant: 0 };
        m.set(2, 4, t);
        let house = CityObj {
            x: 9,
            y: 3,
            w: 2,
            h: 2,
            level: 0,
            kind: ObjKind::House,
            storeys: 2,
            style: 0,
            stage: Stage::Finished,
            seed: 3,
            front: 0,
            t: 0.0,
            kit: 0,
            wear: Default::default(),
            driveway: 0,
            arch: 0,
        };
        (m, vec![house])
    }

    #[test]
    fn runs_fall_all_the_way_over_free_soft_ground() {
        let (m, city) = hill();
        let claims = crate::planting::build_claims(&m, &city, &crate::rail::Fixtures::default());
        let derived: Vec<Option<Prop>> = vec![None; (m.w * m.h) as usize];
        let runs = find_runs(&m, &city, &claims, &derived);
        assert!(!runs.is_empty(), "a six-level hill beside a house has a run");
        for r in &runs {
            assert!(r.drop >= 1.0);
            // Every tile on the run is free and the level never rises.
            let n = ((r.x1 - r.x0).abs() + (r.y1 - r.y0).abs()) as i32;
            let (dx, dy) = (((r.x1 - r.x0) as i32).signum(), ((r.y1 - r.y0) as i32).signum());
            let mut prev = f32::MAX;
            for k in 0..=n {
                let (x, y) = (r.x0 as i32 + dx * k, r.y0 as i32 + dy * k);
                assert!(free(&m, &claims, &derived, x, y), "run over a blocked tile at {x},{y}");
                assert_ne!(m.at(x, y).kind, Kind::Road);
                assert!(!m.at(x, y).prop.is_tree());
                let l = level(&m, x, y);
                assert!(l <= prev + 0.01, "the run climbs at {x},{y}");
                prev = l;
            }
        }
    }

    #[test]
    fn sledgers_stay_on_their_runs_and_only_in_daylight_snow() {
        let (m, city) = hill();
        let claims = crate::planting::build_claims(&m, &city, &crate::rail::Fixtures::default());
        let derived: Vec<Option<Prop>> = vec![None; (m.w * m.h) as usize];
        let mut w = Winter::default();
        w.refresh(&m, &city, &claims, &derived);
        let mut figs = Vec::new();
        for step in 0..400 {
            figs.clear();
            w.figures(step as f32 * 0.25, 15.0, 2.0, 11.0, 0.0, 0.0, &mut figs);
            for f in figs.iter().filter(|f| f.child) {
                let (x, y) = (f.x.floor() as i32, f.y.floor() as i32);
                assert!(free(&m, &claims, &derived, x, y), "sledger off the run at {:.2},{:.2}", f.x, f.y);
            }
        }
        figs.clear();
        w.figures(10.0, 15.0, 2.0, 21.0, 0.0, 0.0, &mut figs);
        assert!(figs.iter().all(|f| !f.child), "no sledging at night");
        figs.clear();
        w.figures(10.0, 2.0, 2.0, 11.0, 0.0, 0.0, &mut figs);
        assert!(figs.is_empty(), "no sledging on 2 cm");
    }

    #[test]
    fn snowmen_go_up_the_day_after_and_slump_in_the_thaw() {
        let (m, city) = hill();
        let claims = crate::planting::build_claims(&m, &city, &crate::rail::Fixtures::default());
        let derived: Vec<Option<Prop>> = vec![None; (m.w * m.h) as usize];
        let mut w = Winter::default();
        w.snowmen = vec![(5.5, 5.5, false)];
        w.key = Some((m.seed, 1, m.w, m.h));
        let _ = (&claims, &derived);
        let count = |depth: f32, age: f32, melt: f32| {
            let mut f = Vec::new();
            w.figures(0.0, depth, age, 21.0, 0.0, melt, &mut f);
            f.into_iter().filter(|f| f.prop == PROP_SNOWMAN).collect::<Vec<_>>()
        };
        assert!(count(15.0, 2.0, 0.0).is_empty(), "not while the snow is fresh");
        let s = count(15.0, 20.0, 0.0);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].tone, 0);
        assert_eq!(count(5.0, 60.0, 0.6)[0].tone, 1, "slumped in the thaw");
        assert!(count(1.0, 80.0, 0.9).is_empty(), "gone with the snow");
    }
}

#[cfg(test)]
mod art_dump {
    #[test]
    #[ignore]
    fn dump_sledger() {
        use crate::people::*;
        let show = |s: &crate::framebuffer::Sprite, name: &str| {
            println!("{name} {}x{} anchor ({},{})", s.w, s.h, s.ax, s.ay);
            for y in 0..s.h {
                let row: String = (0..s.w)
                    .map(|x| {
                        let c = s.px[y * s.w + x];
                        if x as i32 == s.ax && y as i32 == s.ay { '+' } else if c >> 24 == 0 { '.' } else { '#' }
                    })
                    .collect();
                println!("{row}");
            }
        };
        show(&crate::people_art::figure_sprite(POSE_SIT, 2, 0, true, false), "sit child");
        show(&crate::little_art::prop(PROP_SLEDGE, 0, 0, false).unwrap(), "sledge");
    }
}
