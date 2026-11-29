//! B243 round 2 (D212): the ground a themed world reserves for its set pieces.
//!
//! Stage 1 put the keep, the market and the plazas on whatever open ground was
//! left on screen, so the dense town never held them and a piece jumped when
//! the town grew over its spot. Now the sim reserves the ground itself, as
//! lots of kind [`LotKind::ThemeSite`]:
//!
//! * **In town** (the kingdom's keep and market square, the megacity's plazas,
//!   night market and sky pad): reserved by the village's middle as soon as the
//!   village has a few homes, at their full size, so the town grows round them
//!   and they end up in its middle. Their `storeys` is the growth stage (0
//!   village, 1 town, 2 city), which the art reads: a palisade and a timber
//!   tower become a stone keep and then a castle; two stalls become a full
//!   market.
//! * **In the country** (the great tree, the windmills, the ruins, the stone
//!   ring): reserved at the same moment on open ground in the frame, on the
//!   camera's side of the town.
//! * **The town wall** (kingdom): when the village becomes a town, a wall is
//!   built round it (a rectangle of one-tile wall lots a few tiles outside the
//!   built-up area); when the city outgrows it, a bigger ring follows and the
//!   old one stays inside the town. A lane may cross a wall (that is a gate):
//!   the lane writer clears the wall tile, as it does any lot, and the art puts
//!   gate towers either side.
//!
//! Being lots, nothing else is ever staked on them. The lane writer refuses to
//! run a lane through any site but a wall, and the city's teardown never picks
//! them (they hold nobody).

use map::theme::PropKind;

use crate::{Era, Lot, LotKind, Sim, Stage};

/// Homes the village needs before the town sites are reserved: enough that the
/// village's middle is known, early enough that nothing is built there yet.
const TOWN_SITES_AFTER: usize = 4;
/// At most this many rings of town wall.
const MAX_WALL_RINGS: usize = 3;
/// Stage 3: homes the walled city's village has when its rings are raised.
const RINGS_AFTER: usize = 10;
/// Stage 3: the gap between the walled city's rings, in tiles (inner to
/// middle, middle to outer). The fields lie in the outer band.
const RING_GAPS: [i32; 2] = [8, 10];

impl Lot {
    /// A themed world's set piece on this lot (`None` for every other lot).
    pub fn theme_piece(&self) -> Option<PropKind> {
        if self.kind == LotKind::ThemeSite { PropKind::from_code(self.style) } else { None }
    }

    /// One tile of a town wall or a ring wall (a lane may be laid through
    /// it: a gate).
    pub fn is_wall(&self) -> bool {
        self.theme_piece().is_some_and(|k| k.is_wall())
    }
}

/// A site's growth stage for an era.
fn stage_for(era: Era) -> u8 {
    match era {
        Era::Settlement | Era::Village => 0,
        Era::Town => 1,
        Era::City | Era::Metropolis => 2,
    }
}

/// Stage 4: the resettled ruins' stage follows the days, not the era: the
/// survivors work over the week (shells, then scaffolds and gardens, then
/// patched rooms with lights and rotors).
fn ruin_stage(days: f64) -> u8 {
    (days / 2.5).floor().clamp(0.0, 2.0) as u8
}

/// Stage 4: how far above its ground a piece reaches, in px, where it is
/// taller than the usual check (a 32 m clock tower, a 38 m mast with its
/// airship, a 45 m ruined block).
fn tall_px(kind: PropKind) -> i32 {
    match kind {
        PropKind::ClockTower => 380,
        PropKind::AirshipMast => 470,
        PropKind::RuinTower => 520,
        _ => 0,
    }
}

impl Sim {
    /// A themed world's site stage now (see [`ruin_stage`]).
    fn site_stage(&self) -> u8 {
        if self.theme == map::Theme::Overgrown { ruin_stage(self.days()) } else { stage_for(self.era()) }
    }

    /// Is `(x, y)` inside a reserved set piece a lane may not cross (any site
    /// but a wall)?
    pub(crate) fn on_theme_site(&self, x: i32, y: i32) -> bool {
        self.lots.iter().any(|l| l.kind == LotKind::ThemeSite && !l.is_wall() && l.covers(x, y))
    }

    /// Every tile of the sites a lane may not cross (for the routers' blocked
    /// sets).
    pub(crate) fn theme_site_tiles(&self) -> std::collections::BTreeSet<(i32, i32)> {
        let mut out = std::collections::BTreeSet::new();
        for l in self.lots.iter().filter(|l| l.kind == LotKind::ThemeSite && !l.is_wall()) {
            for y in l.y..l.y + l.h {
                for x in l.x..l.x + l.w {
                    out.insert((x, y));
                }
            }
        }
        out
    }

    /// The themed world's sites, one decision at a time. Returns true when it
    /// reserved something (the decision is spent).
    pub(crate) fn theme_sites_step(&mut self) -> bool {
        if !self.theme.is_themed() {
            return false;
        }
        // The stage follows the era, for every site.
        let stage = self.site_stage();
        let mut grew = Vec::new();
        for l in self.lots.iter_mut() {
            if l.kind == LotKind::ThemeSite && l.storeys < stage {
                l.storeys = stage;
                grew.push((l.x, l.y, l.w, l.h));
            }
        }
        for (x, y, w, h) in grew {
            for ty in y..y + h {
                for tx in x..x + w {
                    self.mark_changed(tx, ty);
                }
            }
        }
        let homes = self
            .lots
            .iter()
            .filter(|l| matches!(l.kind, LotKind::House | LotKind::LogCabin | LotKind::Townhouse | LotKind::Apartment))
            .count();
        if homes >= TOWN_SITES_AFTER && !self.lots.iter().any(|l| l.kind == LotKind::ThemeSite && !l.is_wall()) {
            self.reserve_theme_sites();
            return true;
        }
        if self.theme == map::Theme::FantasyKingdom && self.era() >= Era::Town {
            return self.raise_wall();
        }
        // Stage 3: the walled city raises its three rings early, round the
        // village and well past it, and the town grows inside them.
        if self.theme == map::Theme::WalledCity && homes >= RINGS_AFTER && self.wall_rings().is_empty() {
            return self.raise_rings();
        }
        false
    }

    /// The middle of the town: the homes' and shops' centroid (the founding
    /// spot before there are any).
    fn town_middle(&self) -> (f32, f32) {
        let mut n = 0.0f32;
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        for l in &self.lots {
            if matches!(l.kind, LotKind::Barn | LotKind::Farmhouse | LotKind::ThemeSite) {
                continue;
            }
            sx += l.x as f32 + l.w as f32 * 0.5;
            sy += l.y as f32 + l.h as f32 * 0.5;
            n += 1.0;
        }
        if n == 0.0 {
            (self.founding.0 as f32, self.founding.1 as f32)
        } else {
            (sx / n, sy / n)
        }
    }

    /// Can a site of `size` tiles stand at `(x, y)`? Dry, near level, no lane,
    /// no lot within `ring` tiles, not on the railway or the airfield, under
    /// the land line, and wholly in the frame. Returns the ground level.
    fn site_fits(&self, x: i32, y: i32, size: i32, ring: i32) -> Option<u8> {
        let (w, h) = (self.map.w, self.map.h);
        if x < 3 || y < 3 || x + size > w - 3 || y + size > h - 3 {
            return None;
        }
        // Inside a cell of the town's block grid: never on a street line the
        // planner will lay (two tiles for an avenue), so the grid and its
        // avenues stay whole round the piece.
        let (gx, gy) = if self.blocks.is_ready() {
            (self.blocks.ox, self.blocks.oy)
        } else {
            (self.founding.0, self.founding.1 - crate::blocks::PITCH / 2)
        };
        let pitch = crate::blocks::PITCH;
        let on_line = |v: i32, o: i32| (v - o).rem_euclid(pitch) <= 1;
        if (x..x + size).any(|tx| on_line(tx, gx)) || (y..y + size).any(|ty| on_line(ty, gy)) {
            return None;
        }
        let (mut lo, mut hi) = (u8::MAX, 0u8);
        for ty in y..y + size {
            for tx in x..x + size {
                let t = self.map.at(tx, ty);
                if t.is_water() || t.kind.is_lane() || t.kind == map::Kind::Sidewalk || t.kind.is_rocky() {
                    return None;
                }
                if t.kind == map::Kind::Bridge || t.relief() > 1 || t.aux & map::AUX_TECH != 0 {
                    return None;
                }
                if self.on_rail_ground(tx, ty) || self.on_airfield(tx, ty) || self.behind_horizon(tx, ty) {
                    return None;
                }
                lo = lo.min(t.min_level());
                hi = hi.max(t.min_level());
            }
        }
        if hi > lo + 1 {
            return None;
        }
        let clash = self.lots.iter().any(|l| {
            l.x < x + size + ring && l.x + l.w > x - ring && l.y < y + size + ring && l.y + l.h > y - ring
        });
        if clash {
            return None;
        }
        // Wholly in the picture, its top included (a keep stands ~25 m).
        let z = lo as i32 * map::iso_consts::height_unit();
        let m = 24;
        let tall = 260;
        if self.frame_known()
            && !(self.in_frame(x, y, z, m)
            && self.in_frame(x + size, y, z, m)
            && self.in_frame(x, y + size, z, m)
            && self.in_frame(x + size, y + size, z + tall, m))
        {
            return None;
        }
        Some(lo)
    }

    /// Put one site lot down (graded flat, finished at once).
    fn put_site(&mut self, kind: PropKind, x: i32, y: i32, level: u8, grade: bool) {
        let size = kind.size();
        if grade {
            self.grade_lot(x, y, size, size, level);
        }
        // The ground is cleared: no tree stands through a keep, and (stage 4)
        // no field runs under a country piece: it is ploughed back to grass
        // as under any building (a ruins world's wrecks on seed 21's farm).
        for ty in y..y + size {
            for tx in x..x + size {
                let mut t = self.map.at(tx, ty);
                if t.prop != map::Prop::None || t.kind == map::Kind::Field {
                    t.prop = map::Prop::None;
                    if t.kind == map::Kind::Field {
                        t.kind = map::Kind::Grass;
                        t.aux &= !map::AUX_CROP_MASK;
                        self.drop_field(tx, ty);
                    }
                    self.map.set(tx, ty, t);
                    self.overrides.insert((tx, ty), t);
                }
                self.mark_changed(tx, ty);
            }
        }
        let seed = self.rng(0x7E5E + (x as u64) * 977 + y as u64).next_u32();
        // Face the nearest lane (the market's stalls and the keep's gate).
        let mut front = 1u8;
        let mut best = i32::MAX;
        for r in 1..6 {
            for (d, (dx, dy)) in [(size, 0), (0, size), (-1, 0), (0, -1)].iter().enumerate() {
                let (tx, ty) = (x + dx + if d % 2 == 1 { size / 2 } else { 0 }, y + dy + if d % 2 == 0 { size / 2 } else { 0 });
                let (tx, ty) = (tx + [r - 1, 0, 1 - r, 0][d], ty + [0, r - 1, 0, 1 - r][d]);
                if self.map.in_bounds(tx, ty) && self.map.at(tx, ty).kind.is_lane() && r < best {
                    best = r;
                    front = d as u8;
                }
            }
        }
        if std::env::var("THEME_DEBUG").is_ok() {
            eprintln!("theme site {kind:?} at {x},{y} level {level} t {:.0}", self.time);
        }
        self.lots.push(Lot {
            x,
            y,
            w: size,
            h: size,
            level,
            kind: LotKind::ThemeSite,
            storeys: self.site_stage(),
            style: kind.code(),
            seed,
            front,
            stage: Stage::Finished,
            stage_end: self.time,
            started: self.time,
        });
    }

    /// Reserve every site of the theme (town and country) in one go.
    fn reserve_theme_sites(&mut self) {
        let (cx, cy) = self.town_middle();
        let props = self.theme.kit().props;
        for (pi, &(kind, count)) in props.iter().enumerate() {
            let size = kind.size();
            let town = kind.in_town();
            // Search a ring of distances round the middle; score each spot.
            let (r0, r1) = if town {
                (1, 16)
            } else {
                match kind {
                    PropKind::GreatTree => (8, 22),
                    PropKind::TrainingField => (6, 24),
                    PropKind::Mine => (10, 44),
                    PropKind::Jetty => (3, 44),
                    // Stage 4: the old city's shells stand among and round
                    // the new town; the wrecks by the old roads; the gardens
                    // close in; the gasworks out on the edge.
                    PropKind::RuinTower => (5, 26),
                    PropKind::Wrecks => (4, 30),
                    PropKind::Gardens => (6, 20),
                    PropKind::Gasometer => (10, 30),
                    _ => (12, 34),
                }
            };
            let mut cands: Vec<(i64, i32, i32, u8)> = Vec::new();
            for y in (cy as i32 - r1)..=(cy as i32 + r1) {
                for x in (cx as i32 - r1)..=(cx as i32 + r1) {
                    let (mx, my) = (x as f32 + size as f32 * 0.5, y as f32 + size as f32 * 0.5);
                    let d = ((mx - cx).powi(2) + (my - cy).powi(2)).sqrt();
                    if d < r0 as f32 || d > r1 as f32 {
                        continue;
                    }
                    let ring = if town { 1 } else { 2 };
                    let Some(level) = self.site_fits(x, y, size, ring) else { continue };
                    // Stage 4: a tall piece's top in the picture too.
                    let tall = tall_px(kind);
                    if tall > 0 && self.frame_known() {
                        let z = level as i32 * map::iso_consts::height_unit();
                        if !self.in_frame(x + size, y + size, z + tall, 24) || !self.in_frame(x, y, z + tall, 24) {
                            continue;
                        }
                    }
                    // Stage 3: a fishing jetty stands on the bank, the water
                    // beside it; a mine mouth wants rock or high ground near.
                    let water_by = self.water_side(x, y).is_some();
                    if kind == PropKind::Jetty && !water_by {
                        continue;
                    }
                    let rock = if kind == PropKind::Mine { self.rock_near(x, y, size) } else { 0 };
                    if kind == PropKind::Mine && rock == 0 && level < 3 {
                        continue;
                    }
                    // The camera's side (larger x + y) so the town does not
                    // hide it; a lane beside a market; high ground for a keep.
                    let front = ((mx + my) - (cx + cy)).clamp(-12.0, 12.0);
                    let lane_by = (y - 1..y + size + 1)
                        .any(|ty| (x - 1..x + size + 1).any(|tx| self.map.in_bounds(tx, ty) && self.map.at(tx, ty).kind.is_lane()));
                    let jitter = self.map.tile_hash(x, y).fract();
                    let score = match kind {
                        PropKind::Keep => -d * 1.0 + level as f32 * 3.0 + front * 0.3 + jitter * 2.0,
                        PropKind::MarketStalls | PropKind::NightMarket => {
                            -d * 1.2 + if lane_by { 6.0 } else { 0.0 } + front * 0.4 + jitter * 2.0
                        }
                        PropKind::NeonPlaza | PropKind::SkyPad => -d * 0.8 + front * 0.6 + jitter * 3.0,
                        PropKind::BankHall | PropKind::Smithy => {
                            -d * 1.1 + if lane_by { 5.0 } else { 0.0 } + front * 0.4 + jitter * 2.0
                        }
                        PropKind::ClockTower => -d * 1.0 + front * 0.4 + jitter * 2.0,
                        PropKind::AirshipMast => -d * 0.5 + level as f32 * 1.5 + front * 0.6 + jitter * 3.0,
                        PropKind::SalvageMarket => -d * 1.2 + if lane_by { 6.0 } else { 0.0 } + front * 0.4 + jitter * 2.0,
                        PropKind::Wrecks => front * 0.6 + if lane_by { 5.0 } else { 0.0 } - d * 0.1 + jitter * 6.0,
                        PropKind::RuinTower => front * 0.5 - (d - 14.0).abs() * 0.3 + jitter * 6.0,
                        PropKind::Gardens => front * 0.7 - d * 0.2 + jitter * 4.0,
                        PropKind::WizardTower => -d * 0.5 + level as f32 * 2.0 + front * 0.5 + jitter * 4.0,
                        PropKind::TrainingField => front * 0.9 - (d - 10.0).abs() * 0.5 + jitter * 4.0,
                        PropKind::Mine => rock as f32 * 0.6 + level as f32 * 1.5 + front * 0.4 - d * 0.05 + jitter * 3.0,
                        PropKind::Jetty => front * 0.8 - d * 0.15 + jitter * 6.0,
                        _ => front * 0.8 - (d - (r0 + r1) as f32 * 0.5).abs() * 0.3 + jitter * 8.0,
                    };
                    cands.push(((score * 1000.0) as i64, x, y, level));
                }
            }
            if std::env::var("THEME_DEBUG").is_ok() {
                eprintln!("theme sites: {kind:?} {} candidates round ({cx:.0},{cy:.0}) r {r0}..{r1}", cands.len());
            }
            cands.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            let mut placed = 0;
            for (_, x, y, level) in cands {
                if placed >= count {
                    break;
                }
                let ring = if town { 1 } else { 2 };
                if self.site_fits(x, y, size, ring).is_none() {
                    continue; // taken by a piece placed this pass
                }
                // Pieces of one kind stand apart (three mills are not a row).
                let spread = if town { 5 } else if kind == PropKind::RuinTower { 7 } else { 9 };
                if self
                    .lots
                    .iter()
                    .any(|l| l.theme_piece() == Some(kind) && (l.x - x).abs() + (l.y - y).abs() < spread)
                {
                    continue;
                }
                // Stage 4: the airship mast wants open sky: its moored ship
                // lies some 25 m off the head, so no other tall piece stands
                // within 7 tiles of it.
                let tall = |k: PropKind| matches!(k, PropKind::AirshipMast | PropKind::ClockTower | PropKind::Gasometer);
                if tall(kind)
                    && self.lots.iter().any(|l| {
                        l.theme_piece().is_some_and(|k| tall(k) && (k == PropKind::AirshipMast || kind == PropKind::AirshipMast))
                            && (l.x - x).abs() + (l.y - y).abs() < 7
                    })
                {
                    continue;
                }
                self.put_site(kind, x, y, level, town);
                // A jetty faces its water (the fisher looks out along it).
                if kind == PropKind::Jetty {
                    if let (Some(d), Some(l)) = (self.water_side(x, y), self.lots.last_mut()) {
                        l.front = d;
                    }
                }
                placed += 1;
            }
            let _ = pi;
        }
        self.story_line_theme_sites();
    }

    /// The feed's line for the reserved ground (one, when it happens).
    fn story_line_theme_sites(&mut self) {
        let line = match self.theme {
            map::Theme::FantasyKingdom => "Ground is marked out by the village green for a keep and a market square.",
            map::Theme::NeonMegacity => "Plazas are marked out in the middle of town for the signs and the night market.",
            map::Theme::WalledCity => "A keep and a market square are marked out at the heart of the stakes.",
            map::Theme::AdventureRealm => {
                "Plots are pegged out for a bank hall, a smithy and a tower; prospectors head for the hills."
            }
            map::Theme::Steampunk => {
                "Ground is staked for a clock tower and an airship mast; the gas company buys a field by the river."
            }
            map::Theme::Overgrown => {
                "The survivors mark the old towers and the car heaps they will salvage, and dig the first garden beds."
            }
            _ => return,
        };
        self.story.push_kept(self.time, line);
    }

    /// The kingdom's town wall: a ring round the built-up town once it is a
    /// town; a bigger ring when the city has spread three tiles past the last.
    fn raise_wall(&mut self) -> bool {
        let rings = self.wall_rings();
        if rings.len() >= MAX_WALL_RINGS {
            return false;
        }
        // The built-up area: homes, shops and civic lots (not farms, not the
        // country pieces, not the walls).
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        let mut n = 0;
        for l in &self.lots {
            if matches!(l.kind, LotKind::Barn | LotKind::Farmhouse | LotKind::Cemetery) {
                continue;
            }
            if let Some(k) = l.theme_piece() {
                if !k.in_town() {
                    continue;
                }
            }
            x0 = x0.min(l.x);
            y0 = y0.min(l.y);
            x1 = x1.max(l.x + l.w);
            y1 = y1.max(l.y + l.h);
            n += 1;
        }
        if n < 8 {
            return false;
        }
        if let Some(&(rx0, ry0, rx1, ry1)) = rings.last() {
            // The city has to have spread well past the last ring first.
            let past = (rx0 - x0).max(ry0 - y0).max(x1 - rx1).max(y1 - ry1);
            if past < 3 || self.era() < Era::City {
                return false;
            }
        }
        // Two tiles out from the houses, and never in the frame-edge country
        // (the highway and the farms' corridor run there).
        let pad = 2;
        let edge = 7;
        let (x0, y0, x1, y1) = (
            (x0 - pad).max(edge),
            (y0 - pad).max(edge),
            (x1 + pad).min(self.map.w - 1 - edge),
            (y1 + pad).min(self.map.h - 1 - edge),
        );
        if x1 - x0 < 8 || y1 - y0 < 8 {
            return false;
        }
        let mut ring: Vec<(i32, i32)> = Vec::new();
        for x in x0..=x1 {
            ring.push((x, y0));
            ring.push((x, y1));
        }
        for y in y0 + 1..y1 {
            ring.push((x0, y));
            ring.push((x1, y));
        }
        let mut built = 0;
        for (x, y) in ring {
            let t = self.map.at(x, y);
            if t.is_water() || t.kind.is_lane() || t.kind == map::Kind::Bridge || t.relief() > 2 {
                continue; // a gap, or a gate where a lane crosses
            }
            if self.lots.iter().any(|l| l.covers(x, y)) || self.on_rail_ground(x, y) || self.on_airfield(x, y) {
                continue;
            }
            if self.behind_horizon(x, y) {
                continue;
            }
            self.put_site(PropKind::Wall, x, y, t.min_level(), false);
            built += 1;
        }
        if built > 0 {
            let line = if rings.is_empty() {
                "Masons raise a stone wall round the town, with gates where the roads run out."
            } else {
                "The town has outgrown its wall: a new ring is raised round the new streets."
            };
            self.story.push_kept(self.time, line);
        }
        built > 0
    }

    /// Stage 3: the side of `(x, y)` the water lies on (0 +x, 1 +y, 2 -x,
    /// 3 -y), for a jetty on the bank.
    pub(crate) fn water_side(&self, x: i32, y: i32) -> Option<u8> {
        // The camera's sides first, so the jetty runs out towards the viewer.
        for (d, (dx, dy)) in [(0u8, (1, 0)), (1, (0, 1)), (2, (-1, 0)), (3, (0, -1))] {
            let (tx, ty) = (x + dx, y + dy);
            let (fx, fy) = (x + dx * 2, y + dy * 2);
            if self.map.in_bounds(fx, fy) && self.map.at(tx, ty).is_water() && self.map.at(fx, fy).is_water() {
                return Some(d);
            }
        }
        None
    }

    /// Stage 3: rocky or steep tiles within three tiles of a footprint (a
    /// mine mouth wants a hillside).
    fn rock_near(&self, x: i32, y: i32, size: i32) -> u32 {
        let mut n = 0;
        for ty in y - 3..y + size + 3 {
            for tx in x - 3..x + size + 3 {
                if self.map.in_bounds(tx, ty) {
                    let t = self.map.at(tx, ty);
                    if t.kind.is_rocky() || t.relief() > 1 {
                        n += 1;
                    }
                }
            }
        }
        n
    }

    /// Stage 3 (walled city): three concentric rings round the village's
    /// middle, raised at once (the founders build the walls first), inner,
    /// middle and outer, with walled fields in the outer band. A lane through
    /// a ring is a gate; the planner's streets later cut more gates, which
    /// become the gate districts. Each ring's tiles are put down in the order
    /// of the angle round the middle, so a run of ring lots is a run of wall
    /// (the garrison patrols walk it). Their stage grows with the era: low
    /// in the village, full height in the town, cannons on the walk in the
    /// city.
    fn raise_rings(&mut self) -> bool {
        let (cx, cy) = self.town_middle();
        // The inner ring clears the village by two tiles.
        let mut reach = 0.0f32;
        for l in &self.lots {
            if matches!(l.kind, LotKind::Barn | LotKind::Farmhouse | LotKind::Cemetery) || l.theme_piece().is_some_and(|k| !k.in_town()) {
                continue;
            }
            for (px, py) in [(l.x, l.y), (l.x + l.w, l.y), (l.x, l.y + l.h), (l.x + l.w, l.y + l.h)] {
                reach = reach.max(((px as f32 - cx).powi(2) + (py as f32 - cy).powi(2)).sqrt());
            }
        }
        let r0 = (reach + 2.0).clamp(8.0, 14.0);
        let radii = [r0, r0 + RING_GAPS[0] as f32, r0 + (RING_GAPS[0] + RING_GAPS[1]) as f32];
        let mut built = 0;
        for (ri, &r) in radii.iter().enumerate() {
            let inside = |x: i32, y: i32| ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt() <= r;
            let mut ring: Vec<(f32, i32, i32)> = Vec::new();
            let n = r.ceil() as i32 + 1;
            for y in cy as i32 - n..=cy as i32 + n {
                for x in cx as i32 - n..=cx as i32 + n {
                    if !inside(x, y) {
                        continue;
                    }
                    // On the rim: an 8-neighbour outside (a 4-connected ring,
                    // so every wall tile meets the next along a side).
                    let rim = (-1..=1).any(|dy| (-1..=1).any(|dx| !inside(x + dx, y + dy)));
                    if rim {
                        let a = (y as f32 + 0.5 - cy).atan2(x as f32 + 0.5 - cx);
                        ring.push((a, x, y));
                    }
                }
            }
            ring.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            for (_, x, y) in ring {
                if x < 3 || y < 3 || x >= self.map.w - 3 || y >= self.map.h - 3 {
                    continue;
                }
                let t = self.map.at(x, y);
                if t.is_water() || t.kind.is_lane() || t.kind == map::Kind::Bridge || t.relief() > 2 {
                    continue; // a gap, or a gate where a lane crosses
                }
                if self.lots.iter().any(|l| l.covers(x, y)) || self.on_rail_ground(x, y) || self.on_airfield(x, y) {
                    continue;
                }
                if self.behind_horizon(x, y) {
                    continue;
                }
                self.put_site(PropKind::RingWall, x, y, t.min_level(), false);
                // Rings are told apart by their build time (`wall_rings`).
                if let Some(l) = self.lots.last_mut() {
                    l.started = self.time + ri as f64 * 10.0;
                }
                built += 1;
            }
        }
        if built == 0 {
            return false;
        }
        // The fields: walled plots in the outer band, spread round it.
        let band = (radii[1] + radii[2]) * 0.5;
        let mut fields = 0;
        for k in 0..12 {
            if fields >= 6 {
                break;
            }
            let a = k as f32 / 12.0 * std::f32::consts::TAU + 0.3;
            let (fx, fy) = (cx + band * a.cos() - 1.5, cy + band * a.sin() - 1.5);
            'spot: for (ox, oy) in [(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, -1), (2, 0), (0, 2)] {
                let (x, y) = (fx.round() as i32 + ox, fy.round() as i32 + oy);
                if let Some(level) = self.site_fits(x, y, 3, 1) {
                    self.put_site(PropKind::Fields, x, y, level, true);
                    fields += 1;
                    break 'spot;
                }
            }
        }
        self.story.push_kept(
            self.time,
            "Three rings of wall are raised round the village, with fields between the outer two and gates where the roads pass.",
        );
        true
    }

    /// The wall rings standing, as rectangles (x0, y0, x1, y1), oldest first.
    /// A ring is found from its own tiles: wall lots of one build time.
    pub fn wall_rings(&self) -> Vec<(i32, i32, i32, i32)> {
        let mut rings: Vec<(f64, (i32, i32, i32, i32))> = Vec::new();
        for l in self.lots.iter().filter(|l| l.is_wall()) {
            match rings.iter_mut().find(|r| (r.0 - l.started).abs() < 1.0) {
                Some(r) => {
                    let b = &mut r.1;
                    b.0 = b.0.min(l.x);
                    b.1 = b.1.min(l.y);
                    b.2 = b.2.max(l.x);
                    b.3 = b.3.max(l.y);
                }
                None => rings.push((l.started, (l.x, l.y, l.x, l.y))),
            }
        }
        rings.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        rings.into_iter().map(|r| r.1).collect()
    }
}
