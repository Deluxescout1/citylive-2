//! B126: the flying club, the timetable and the field work.
//!
//! Three things fly in this city and each is drawn from the world it is in:
//!
//! * **The timetable.** Flights per day by tier ([`AirportStage::flights_per_day`]):
//!   a grass strip sees two, a regional airport seven, an international sixteen.
//!   Every flight is seeded from (world seed, day, n) — its kind, its livery and
//!   whether it arrives or departs — so the same world flies the same timetable
//!   for ever, and a save/reload replays it. Kinds follow the tier: light
//!   singles and a turboprop at a strip, regional jets and the first narrow-bodies
//!   at a regional field, wide-bodies at an international one.
//! * **Circuit traffic.** A flying club's light aircraft do touch-and-gos while
//!   the field is quiet. Without them a month-paced world would show one
//!   aeroplane every ninety minutes and the variety this brief is about would
//!   never be seen.
//! * **The work the city does from the air.** Crop dusters over the fields (only
//!   where farms exist), a floatplane off the lake or the bay (only where there
//!   is a stretch of open water), and a banner plane along the shore in the city
//!   era (only where there is a beach).
//!
//! Nothing here is saved: the timetable is a pure function of (seed, day) and the
//! circuits are spawned from the world's own state, exactly as the buses are.

use map::rng::Rng;
use map::{Biome, Kind, WaterKind};

use crate::transit::AirportStage;
use crate::{Field, Sim};

/// What kind of aeroplane a flight is (B126). The code is what a mover's `set`
/// byte carries, and `render::aircraft_art::Kind` has the same order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AircraftKind {
    /// A single-aisle jet.
    Narrow,
    /// A twin-aisle jet.
    Wide,
    /// A regional turboprop.
    Turboprop,
    /// A regional jet.
    RegionalJet,
    /// A high-wing light single.
    Cessna,
    /// An agricultural duster.
    CropDuster,
    /// A floatplane.
    Seaplane,
    /// A light plane towing a banner.
    Banner,
    /// A freighter.
    Cargo,
    /// A business jet.
    Private,
    /// B126 r2: a light twin-engine helicopter (liveries: news, medical,
    /// police).
    Helicopter,
    /// B126 r2: a rigid airship (early air eras).
    Airship,
    /// B126 r2: a tandem-rotor military transport helicopter, only ever sent to
    /// an emergency (D184).
    Military,
    /// B126 r2: a four-engined piston airliner, the airport's airliner before
    /// the jets (early air eras).
    Propliner,
}

impl AircraftKind {
    pub fn code(self) -> u8 {
        match self {
            AircraftKind::Narrow => 0,
            AircraftKind::Wide => 1,
            AircraftKind::Turboprop => 2,
            AircraftKind::RegionalJet => 3,
            AircraftKind::Cessna => 4,
            AircraftKind::CropDuster => 5,
            AircraftKind::Seaplane => 6,
            AircraftKind::Banner => 7,
            AircraftKind::Cargo => 8,
            AircraftKind::Private => 9,
            AircraftKind::Helicopter => 10,
            AircraftKind::Airship => 11,
            AircraftKind::Military => 12,
            AircraftKind::Propliner => 13,
        }
    }

    pub fn from_code(c: u8) -> Self {
        match c & 0x0f {
            1 => AircraftKind::Wide,
            2 => AircraftKind::Turboprop,
            3 => AircraftKind::RegionalJet,
            4 => AircraftKind::Cessna,
            5 => AircraftKind::CropDuster,
            6 => AircraftKind::Seaplane,
            7 => AircraftKind::Banner,
            8 => AircraftKind::Cargo,
            9 => AircraftKind::Private,
            10 => AircraftKind::Helicopter,
            11 => AircraftKind::Airship,
            12 => AircraftKind::Military,
            13 => AircraftKind::Propliner,
            _ => AircraftKind::Narrow,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            AircraftKind::Narrow => "narrow-body",
            AircraftKind::Wide => "wide-body",
            AircraftKind::Turboprop => "turboprop",
            AircraftKind::RegionalJet => "regional jet",
            AircraftKind::Cessna => "light single",
            AircraftKind::CropDuster => "crop duster",
            AircraftKind::Seaplane => "seaplane",
            AircraftKind::Banner => "banner plane",
            AircraftKind::Cargo => "freighter",
            AircraftKind::Private => "business jet",
            AircraftKind::Helicopter => "helicopter",
            AircraftKind::Airship => "airship",
            AircraftKind::Military => "military helicopter",
            AircraftKind::Propliner => "propliner",
        }
    }

    /// The airline's name for the chronicle (an invented one, from the livery).
    pub fn livery_count(self) -> u8 {
        match self {
            AircraftKind::Narrow | AircraftKind::Wide => 4,
            AircraftKind::Turboprop | AircraftKind::RegionalJet | AircraftKind::Cargo => 3,
            AircraftKind::Banner | AircraftKind::Helicopter | AircraftKind::Propliner => 3,
            _ => 2,
        }
    }

    /// Tiles per second along its route: a jumbo taxies and rolls slowly, a
    /// duster is quick and nimble.
    pub fn speed(self) -> f32 {
        match self {
            AircraftKind::Wide | AircraftKind::Cargo => 3.6,
            AircraftKind::Narrow => 4.2,
            AircraftKind::Turboprop | AircraftKind::RegionalJet => 4.4,
            AircraftKind::Private => 5.0,
            AircraftKind::Cessna | AircraftKind::Seaplane => 4.6,
            AircraftKind::CropDuster | AircraftKind::Banner => 5.2,
            AircraftKind::Helicopter => 3.4,
            AircraftKind::Military => 3.0,
            AircraftKind::Airship => 0.9,
            AircraftKind::Propliner => 3.8,
        }
    }

    /// Is this one of the aircraft that work the runway?
    pub fn is_airliner(self) -> bool {
        matches!(
            self,
            AircraftKind::Narrow | AircraftKind::Wide | AircraftKind::Turboprop | AircraftKind::RegionalJet | AircraftKind::Propliner
        )
    }
}

/// An aircraft's height above the ground, in pixels, at `travelled` along a
/// route of `len` tiles. The route itself says where the aeroplane is: an
/// airfield route puts the last eight tiles past the threshold in the air (a
/// take-off climbs out over them, a landing comes down them), a duster dips
/// over its field, a floatplane leaves the water.
pub fn lift(mode: u8, code: u8, travelled: f32, len: f32) -> i32 {
    let len = len.max(0.1);
    let f = (travelled / len).clamp(0.0, 1.0);
    match mode {
        // Departing (or a circuit going out): on the ground until the last
        // twelve tiles, then away.
        0 | 2 => {
            let climb = 12.0 / len;
            let start = 1.0 - 20.0 / len;
            if f <= start {
                0
            } else {
                // Up over twelve tiles, then level off and drone away.
                let t = ((f - start) / climb.max(0.001)).min(1.0);
                (t * t * 150.0) as i32
            }
        }
        // Arriving: down the twelve-tile approach to the threshold.
        1 => {
            let glide = 12.0 / len;
            let end = 20.0 / len;
            if f >= end {
                0
            } else {
                let t = (1.0 - f / end).min(1.0);
                let t = (t - (end - glide).max(0.0) / end).max(0.0) / (glide / end).max(0.001);
                (t.min(1.0) * t.min(1.0) * 150.0) as i32
            }
        }
        // Open-air work: no runway involved.
        _ => match code {
            // A floatplane runs on the water and lifts off halfway down.
            6 => {
                if f < 0.55 {
                    0
                } else {
                    let t = (f - 0.55) / 0.45;
                    (t * t * 100.0) as i32
                }
            }
            // The duster comes down over the crop and pulls up at the headland.
            5 => {
                let m = ((f - 0.15) / 0.7).clamp(0.0, 1.0);
                (34.0 - 16.0 * (m * std::f32::consts::PI).sin()) as i32
            }
            // The banner plane drones along at a steady height.
            _ => (58.0 + 3.0 * (f * 12.0).sin()) as i32,
        },
    }
}

/// One flight on a day's timetable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Flight {
    /// Minutes after midnight the flight is due (the sim's own clock).
    pub at: u32,
    pub kind: AircraftKind,
    pub livery: u8,
    /// Arriving (lands) rather than departing.
    pub arrival: bool,
}

/// What the world offers the air: open water for a floatplane, farms for a
/// duster, a shore for a banner. The timetable's mix depends on these, so a
/// landlocked world never books a seaplane.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Facts {
    pub water: bool,
    pub farms: bool,
    pub shore: bool,
}

/// The kinds a tier flies, with their weights. None of the field or shoreline
/// work is here: a duster belongs to the fields and a banner plane to the beach.
pub fn flight_mix(stage: AirportStage, facts: Facts) -> Vec<(AircraftKind, u32)> {
    use AircraftKind::*;
    let mut m: Vec<(AircraftKind, u32)> = match stage {
        AirportStage::Strip => vec![(Cessna, 3), (Turboprop, 2), (Private, 2)],
        AirportStage::Regional => vec![
            (Turboprop, 4),
            (RegionalJet, 4),
            (Narrow, 3),
            (Cessna, 2),
            (Private, 2),
            (Cargo, 1),
        ],
        AirportStage::International => vec![
            (Narrow, 5),
            (Wide, 4),
            (RegionalJet, 3),
            (Turboprop, 2),
            (Cargo, 2),
            (Private, 1),
        ],
    };
    if facts.water {
        // A floatplane can use the water beside the field instead of a runway.
        let w = if stage == AirportStage::Strip { 2 } else { 1 };
        m.push((Seaplane, w));
    }
    m
}

impl AirportStage {
    /// Flights a day at this tier (B126): the timetable's size, and the number
    /// the stats and the chronicle quote.
    pub fn flights_per_day(self) -> usize {
        match self {
            AirportStage::Strip => 2,
            AirportStage::Regional => 7,
            AirportStage::International => 16,
        }
    }
}

/// The day's timetable: a pure function of (seed, day, stage, facts). Two sims
/// from the same seed fly exactly the same flights.
pub fn schedule(seed: u64, day: u32, stage: AirportStage, facts: Facts) -> Vec<Flight> {
    let n = stage.flights_per_day();
    let mix = flight_mix(stage, facts);
    if mix.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut rng = Rng::new(seed ^ 0x0F11_6F15 ^ (day as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let total: u32 = mix.iter().map(|(_, w)| *w).sum();
    // Flights between 06:00 and 22:30, spread over the day and nudged by the
    // seed, so every day's timetable is its own.
    let (from, to) = (6 * 60u32, 22 * 60 + 30);
    let slot = (to - from) / n as u32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut pick = rng.usize(total as usize + 1) as u32;
        let mut kind = mix[0].0;
        for (k, w) in &mix {
            if pick < *w {
                kind = *k;
                break;
            }
            pick -= *w;
        }
        let jitter = rng.usize((slot / 3).max(1) as usize) as u32;
        let at = (from + slot * i as u32 + jitter).min(to);
        let arrival = rng.chance(0.5);
        let livery = rng.usize(kind.livery_count() as usize) as u8;
        out.push(Flight { at, kind, livery, arrival });
    }
    out.sort_by_key(|f| f.at);
    out
}

impl Sim {
    /// What this world offers the air (B126).
    pub fn air_facts(&self) -> Facts {
        Facts {
            water: !self.rail.water_strip.is_empty(),
            farms: !self.fields.is_empty(),
            shore: !self.rail.beach.is_empty(),
        }
    }

    /// Today's timetable. Derived, never saved: the same (seed, day) always
    /// gives the same flights.
    pub fn flight_schedule(&self, day: u32) -> Vec<Flight> {
        let stage = self.rail.airport.as_ref().map(|a| a.stage).unwrap_or(AirportStage::Strip);
        schedule(self.seed, day, stage, self.air_facts())
    }

    /// Plan the water lane a floatplane uses, and the beach a banner plane flies
    /// along. Once per world (retried hourly while it finds nothing), never in
    /// the frame path.
    pub fn plan_air_water(&mut self) {
        if !self.rail.water_strip.is_empty() {
            return;
        }
        let span = self.span();
        let (fx, fy) = self.founding;
        let r = (span * 1.4) as i32;
        let (x0, y0) = ((fx - r).max(1), (fy - r).max(1));
        let (x1, y1) = ((fx + r).min(self.map.w - 2), (fy + r).min(self.map.h - 2));
        // Only water that is actually on screen (P3): a floatplane over a corner
        // of the tile grid nobody can see is a plane that never flies.
        let open = |s: &Sim, x: i32, y: i32| -> bool {
            s.in_view(x, y, 6)
                && matches!(s.map.water_kind(x, y), WaterKind::Lake | WaterKind::Sea | WaterKind::Lagoon)
        };
        let mut best: Option<(Vec<(i32, i32)>, i32)> = None;
        for axis in 0..2 {
            for y in y0..=y1 {
                let mut run: Vec<(i32, i32)> = Vec::new();
                for x in x0..=x1 {
                    let (tx, ty) = if axis == 0 { (x, y) } else { (y, x) };
                    if open(self, tx, ty) && open(self, tx + if axis == 0 { 0 } else { 1 }, ty + if axis == 0 { 1 } else { 0 }) {
                        run.push((tx, ty));
                    } else {
                        if run.len() >= 8 {
                            // Prefer the longest lane nearest the town.
                            let (mx, my) = run[run.len() / 2];
                            let d = (mx - fx).abs() + (my - fy).abs();
                            let score = run.len() as i32 * 4 - d;
                            if best.as_ref().map(|b| score > b.1).unwrap_or(true) {
                                best = Some((run.clone(), score));
                            }
                        }
                        run.clear();
                    }
                }
                if run.len() >= 8 {
                    let (mx, my) = run[run.len() / 2];
                    let d = (mx - fx).abs() + (my - fy).abs();
                    let score = run.len() as i32 * 4 - d;
                    if best.as_ref().map(|b| score > b.1).unwrap_or(true) {
                        best = Some((run, score));
                    }
                }
            }
        }
        let Some((lane, _)) = best else {
            return;
        };
        // The beach: the land beside the lane, if there is any.
        let (ax, ay) = lane[0];
        let (bx, by) = lane[lane.len() - 1];
        let (dx, dy) = ((bx - ax).signum(), (by - ay).signum());
        let perp = if dx != 0 { (0, 1) } else { (1, 0) };
        let mut beach = Vec::new();
        for &(x, y) in &lane {
            for s in [-1, 1] {
                let (bx2, by2) = (x + perp.0 * s, y + perp.1 * s);
                if self.map.in_bounds(bx2, by2) {
                    let t = self.map.at(bx2, by2);
                    if !t.is_water() && !t.kind.is_lane() && t.relief() <= 1 {
                        beach.push((bx2, by2));
                        break;
                    }
                }
            }
        }
        self.rail.water_strip = lane;
        self.rail.beach = beach;
    }

    /// A crop duster's pass over the nearest field big enough to work: three
    /// runs up and down, turning at the headlands. `None` where there are no
    /// farms (a tundra, a desert, a downtown).
    pub fn duster_route(&self) -> Option<Vec<(i32, i32)>> {
        let (fx, fy) = self.founding;
        // The biggest field near the town: a pass over a 3x3 plot is a blink.
        let mut cands: Vec<(&Field, i32)> = Vec::new();
        for f in &self.fields {
            if f.w < 3 || f.h < 3 {
                continue;
            }
            // The pass has to be on screen, or nobody sees the duster work.
            if !self.in_view(f.x + f.w / 2, f.y + f.h / 2, 8) {
                continue;
            }
            let (cx, cy) = (f.x + f.w / 2, f.y + f.h / 2);
            let d = (cx - fx).abs() + (cy - fy).abs();
            cands.push((f, f.w * f.h * 4 - d));
        }
        // Best first (ties keep the list order, as the old single pick did).
        cands.sort_by(|a, b| b.1.cmp(&a.1));
        // B194: a field the town has nibbled (a sliver gone back to grass, a
        // street across it) keeps its rectangle; the duster only works a pass
        // that is crop all the way.
        cands
            .into_iter()
            .filter_map(|(f, _)| Self::duster_pass(f))
            .find(|r| r.iter().all(|&(x, y)| self.map.at(x, y).kind == Kind::Field))
    }

    /// Work the field along its long axis, three swathes, with a turn at each
    /// headland. None for a pass too short to see.
    fn duster_pass(f: &Field) -> Option<Vec<(i32, i32)>> {
        let mut route = Vec::new();
        if f.w >= f.h {
            let (y0, y1) = (f.y + 1, (f.y + f.h - 2).max(f.y + 1));
            let rows = 3.min((y1 - y0).max(1) + 1);
            for r in 0..rows {
                let y = y0 + (y1 - y0) * r / rows.max(1);
                if r % 2 == 0 {
                    for x in (f.x + 1)..(f.x + f.w - 1) {
                        route.push((x, y));
                    }
                } else {
                    for x in ((f.x + 1)..(f.x + f.w - 1)).rev() {
                        route.push((x, y));
                    }
                }
            }
        } else {
            let (x0, x1) = (f.x + 1, (f.x + f.w - 2).max(f.x + 1));
            let cols = 3.min(((x1 - x0).max(1)) + 1);
            for c in 0..cols {
                let x = x0 + (x1 - x0) * c / cols.max(1);
                if c % 2 == 0 {
                    for y in (f.y + 1)..(f.y + f.h - 1) {
                        route.push((x, y));
                    }
                } else {
                    for y in ((f.y + 1)..(f.y + f.h - 1)).rev() {
                        route.push((x, y));
                    }
                }
            }
        }
        if route.len() < 6 {
            return None;
        }
        Some(route)
    }

    /// The crop duster's picture of the world: a route over the field, or none.
    pub fn duster_ready(&self) -> bool {
        !self.fields.is_empty()
    }

    /// Is this a world with fields to dust (the tundra and the dunes grow
    /// nothing to spray)?
    pub fn farms_here(&self) -> bool {
        match self.map.biome() {
            Biome::Tundra | Biome::Desert => false,
            _ => !self.fields.is_empty(),
        }
    }

    /// Which kinds the fields and the water call for, for the report.
    pub fn air_summary(&self) -> String {
        let f = self.air_facts();
        let stage = self.rail.airport.as_ref().map(|a| a.stage).unwrap_or(AirportStage::Strip);
        format!(
            "{}: {} flights/day, water {}, farms {}, shore {}",
            stage.name(),
            stage.flights_per_day(),
            if f.water { "yes" } else { "no" },
            if f.farms { "yes" } else { "no" },
            if f.shore { "yes" } else { "no" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pace;

    fn facts(water: bool, farms: bool, shore: bool) -> Facts {
        Facts { water, farms, shore }
    }

    /// The tier sets the daily flight count (B126 acceptance).
    #[test]
    fn tier_sets_the_daily_flight_count() {
        assert_eq!(AirportStage::Strip.flights_per_day(), 2);
        assert_eq!(AirportStage::Regional.flights_per_day(), 7);
        assert_eq!(AirportStage::International.flights_per_day(), 16);
        let f = facts(true, true, true);
        for (stage, want) in [
            (AirportStage::Strip, 2),
            (AirportStage::Regional, 7),
            (AirportStage::International, 16),
        ] {
            for seed in [1u64, 7, 11, 23] {
                let s = schedule(seed, 3, stage, f);
                assert_eq!(s.len(), want, "{} at {stage:?} (seed {seed})", s.len());
                // In order, inside the flying day, and every flight has a livery
                // its kind is drawn in.
                for w in s.windows(2) {
                    assert!(w[0].at <= w[1].at, "the timetable is not in order");
                }
                for fl in &s {
                    assert!((5 * 60..=23 * 60).contains(&fl.at), "a flight at {}", fl.at);
                    assert!(fl.livery < fl.kind.livery_count(), "livery {} of {:?}", fl.livery, fl.kind);
                    assert!(
                        matches!(
                            fl.kind,
                            AircraftKind::Narrow
                                | AircraftKind::Wide
                                | AircraftKind::Turboprop
                                | AircraftKind::RegionalJet
                                | AircraftKind::Cargo
                                | AircraftKind::Cessna
                                | AircraftKind::Private
                                | AircraftKind::Seaplane
                        ),
                        "{:?} does not use the airport",
                        fl.kind
                    );
                }
            }
        }
    }

    /// Same seed, same timetable; another seed, another one.
    #[test]
    fn the_same_seed_flies_the_same_day() {
        let f = facts(false, false, false);
        let a = schedule(11, 5, AirportStage::International, f);
        let b = schedule(11, 5, AirportStage::International, f);
        assert_eq!(a, b, "the same seed and day must give the same flights");
        let c = schedule(12, 5, AirportStage::International, f);
        let d = schedule(11, 6, AirportStage::International, f);
        assert!(a != c || a != d, "neither the seed nor the day changes anything");
        // And the kinds vary inside one day: no single sprite repeated all day.
        let kinds: std::collections::BTreeSet<u8> = a.iter().map(|f| f.kind.code()).collect();
        assert!(kinds.len() >= 3, "the timetable flew {} kinds", kinds.len());
    }

    /// Seaplanes need water; crop dusters need farms (B126 acceptance).
    #[test]
    fn the_kinds_follow_the_world() {
        // No water anywhere: no floatplane is ever booked, at any tier.
        for stage in [AirportStage::Strip, AirportStage::Regional, AirportStage::International] {
            let mix = flight_mix(stage, facts(false, true, false));
            assert!(!mix.iter().any(|(k, _)| *k == AircraftKind::Seaplane), "a seaplane without water at {stage:?}");
        }
        // With water, the floatplane is on the board.
        for stage in [AirportStage::Strip, AirportStage::Regional, AirportStage::International] {
            let mix = flight_mix(stage, facts(true, true, true));
            assert!(mix.iter().any(|(k, _)| *k == AircraftKind::Seaplane), "no seaplane over water at {stage:?}");
        }
        // And over a hundred days with water, one actually turns up.
        let mut seen = false;
        for day in 0..100 {
            if schedule(3, day, AirportStage::Regional, facts(true, false, false))
                .iter()
                .any(|f| f.kind == AircraftKind::Seaplane)
            {
                seen = true;
                break;
            }
        }
        assert!(seen, "a seaplane never flew in a hundred days over water");
    }

    /// The world's own answer: a sim with farms dusts, one without does not.
    #[test]
    fn dusters_need_farms() {
        // A desktop-sized world at day 12: the town is up, the farmland round
        // it is not yet eaten.
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
        let mut s = Sim::with_focus(1, Pace::Month, vp.w, vp.h, focus);
        s.set_viewport(vp.origin.0, vp.origin.1, 7040, 1440);
        s.ending.world_days = 1e9;
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(12.0 * 86400.0);
        assert!(!s.fields.is_empty(), "the test world grew no farms");
        assert!(s.duster_ready());
        let r = s.duster_route().expect("no duster route over a farmed world");
        assert!(r.len() >= 6, "the duster's pass is {} tiles", r.len());
        // Every tile of the pass is over a field.
        for &(x, y) in &r {
            assert_eq!(s.map.at(x, y).kind, Kind::Field, "the duster works ({x},{y}), which is not a field");
        }
        // Without fields there is no pass at all.
        s.fields.clear();
        assert!(!s.duster_ready());
        assert!(s.duster_route().is_none());
    }

    /// B162: flights booked for the same minute used to be spawned on top of one
    /// another. B216: the airport's own engine sequences them (one on the
    /// approach at a time, a stand each, taxi routes reserved), so however
    /// crowded the visits, no two aeroplanes on the ground ever overlap.
    #[test]
    fn crowded_timetable_never_stacks_aeroplanes() {
        use crate::airops::{shapes_hit, Visit};
        for seed in [1u64, 7, 11] {
            let vp = map::world_for_viewport(7040, 1440);
            let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
            let mut s = Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
            s.set_viewport(vp.origin.0, vp.origin.1, 7040, 1440);
            s.ending.world_days = 1e9;
            s.run_to(14.0 * 86400.0);
            s.plan_rail();
            if s.rail.airport.is_none() {
                eprintln!("seed {seed}: no airport yet");
                continue;
            }
            s.set_clock_hour(9.0);
            s.airops_step(1.0);
            let at = (s.hod() * 60.0) as u32;
            let mk = |kind, d| Visit { arrive: Some(at), depart: Some(at + d), kind, livery: 0 };
            s.rail.ops.visits = vec![
                mk(AircraftKind::Narrow, 50),
                mk(AircraftKind::Narrow, 50),
                mk(AircraftKind::Turboprop, 30),
                mk(AircraftKind::RegionalJet, 40),
                mk(AircraftKind::Cessna, 60),
                mk(AircraftKind::Narrow, 50),
            ];
            s.rail.ops.next_arrival = 0;
            let mut seen = 0usize;
            for _ in 0..5400 {
                s.time += 1.0;
                s.airops_step(1.0);
                let g: Vec<_> = s.rail.ops.planes.iter().filter(|p| p.on_ground()).collect();
                seen = seen.max(s.rail.ops.planes.len());
                for i in 0..g.len() {
                    for j in i + 1..g.len() {
                        assert!(!shapes_hit(&g[i].shape(), &g[j].shape()), "seed {seed}: aircraft {} and {} overlap", g[i].id, g[j].id);
                    }
                }
            }
            eprintln!("seed {seed}: up to {seen} aeroplanes, {:?}", s.rail.ops.stats);
            assert!(seen >= 2, "seed {seed}: the crowded timetable flew {seen}");
        }
    }
}
