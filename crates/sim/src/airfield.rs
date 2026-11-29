//! B216 (D206): the airfield as a working airport.
//!
//! The runway, the taxiway and the zones in [`crate::transit::Airport`] are
//! what is saved. Everything else (connectors and holding points, stands,
//! the airside service road, the terminal's length, the tower, hangars, the
//! fuel farm, the car park, the approach lights) is derived from that frame
//! and the stage here, so a save made before B216 loads into the same layout
//! after one re-plan, and the renderer and the ground operations read one
//! geometry.
//!
//! ## The frame
//!
//! Every airfield is laid out in its own `(i, a)` frame: `i` runs along the
//! runway from its first threshold (`runway[0]`, i = 0), `a` across it,
//! towards the apron. Tile `(i, a)` covers `[i, i+1) x [a, a+1)`. The rows:
//!
//! | rows    | what                                                         |
//! |---------|--------------------------------------------------------------|
//! | 0-1     | runway (centre line on the seam, a = 1.0)                    |
//! | 2-4     | runway strip (grass); connectors cross it; holding points     |
//! | 5       | parallel taxiway (centre a = 5.5)                             |
//! | 6       | apron edge: clear of every stand so a wing passes            |
//! | 7-10    | stands, nose-in to the terminal                              |
//! | 11      | airside service road (the ground vehicles' road)             |
//! | 12-13   | terminal, tower, fuel farm                                   |
//! | 14      | landside kerb road                                           |
//! | 15-16   | car park                                                      |
//!
//! ## Scale (D142)
//!
//! Aircraft footprints use [`M_PER_TILE`] = 20 m a tile, the scale the B126
//! art is drawn at (an A320's 76 px against a 64 px tile). At that scale the
//! runway centre to taxiway centre distance (4.5 tiles, 90 m) lets a
//! wide-body turn off the taxiway onto a connector and hold there with its
//! nose clear of the wing of another wide-body rolling on the runway
//! (half-span 1.62 tiles), and a stand's tail line (a = 7.35) clears the wing
//! of anything passing on the taxiway. Real separations (ICAO Annex 14 Table 3-1: 168 m runway to
//! taxiway for code E) are compressed by the same D142 factor as the runway's
//! length; the rule kept is the physical one: nothing ever overlaps.

use crate::transit::{Airport, AirportStage};

/// Metres a tile for aircraft and their ground vehicles (D142 scale).
pub const M_PER_TILE: f32 = 20.0;
/// Runway pavement rows.
pub const RUNWAY_W: i32 = 2;
/// The runway's centre line (across).
pub const RUNWAY_CL: f32 = 1.0;
/// The parallel taxiway row; its centre line is at `TAXI_ROW + 0.5`.
pub const TAXI_ROW: i32 = 5;
pub const TAXI_CL: f32 = TAXI_ROW as f32 + 0.5;
/// The apron's first row (the clear edge beside the taxiway).
pub const APRON_ROW: i32 = 6;
/// A parked aircraft's tail never comes nearer the taxiway than this.
pub const STAND_TAIL: f32 = 7.35;
/// The airside service road row.
pub const SERVICE_ROW: i32 = 11;
pub const SERVICE_CL: f32 = SERVICE_ROW as f32 + 0.5;
/// The terminal's rows (two deep), its face at `TERMINAL_ROW`.
pub const TERMINAL_ROW: i32 = 12;
/// The landside kerb road and the car park.
pub const KERB_ROW: i32 = 14;
pub const PARK_ROW: i32 = 15;
/// How many rows beyond the runway pavement the airfield takes (rows 2..=16).
pub const DEPTH: i32 = 15;
/// Nearest a holding aircraft's nose comes to the runway centre line: clear of
/// a wide-body's wing on the runway (half-span 1.62 tiles) with a margin. An
/// aircraft is off the runway once its tail is beyond this line.
pub const HOLD_NOSE: f32 = RUNWAY_CL + 1.7;
/// Where a holding (or exited) aircraft stands on its connector: a turn's
/// radius short of the taxiway centre line, its nose or tail beyond the hold
/// line for every type (a wide-body's tail at 2.95).
pub const HOLD_A: f32 = TAXI_CL - 0.8;

/// The size class of a stand (ICAO aerodrome reference code, simplified).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StandSize {
    /// Light aircraft (code A).
    Ga,
    /// Narrow-body, regional jet, turboprop (code C).
    Narrow,
    /// Wide-body (code E).
    Wide,
}

impl StandSize {
    /// The stand's width along the apron, tiles: the biggest wingspan it takes
    /// plus a clearance (ICAO 7.5 m for code C/E, scaled).
    pub fn width(self) -> i32 {
        match self {
            StandSize::Ga => 2,
            StandSize::Narrow => 3,
            StandSize::Wide => 4,
        }
    }
}

/// One aircraft stand.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stand {
    /// Centre along the apron (frame `i`, continuous).
    pub i: f32,
    pub size: StandSize,
    /// Served by a jet bridge from the terminal (else airstairs).
    pub bridge: bool,
}

/// The airfield's own frame (see the module docs).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame {
    /// 0: `i` runs along tile x; 1: along tile y.
    pub axis: u8,
    /// Which way the apron lies across the runway (+1/-1).
    pub flip: i32,
    /// Tile (0, 0): the first threshold's runway row 0.
    pub x: i32,
    pub y: i32,
}

impl Frame {
    /// The tile at frame `(i, a)`.
    pub fn tile(&self, i: i32, a: i32) -> (i32, i32) {
        if self.axis == 0 {
            (self.x + i, self.y + self.flip * a)
        } else {
            (self.x + self.flip * a, self.y + i)
        }
    }

    /// Continuous frame coordinates to tile space.
    pub fn world(&self, i: f32, a: f32) -> (f32, f32) {
        // Across, a mirrored frame counts down from the far side of row 0.
        let across = if self.flip > 0 { a } else { 1.0 - a };
        if self.axis == 0 {
            (self.x as f32 + i, self.y as f32 + across)
        } else {
            (self.x as f32 + across, self.y as f32 + i)
        }
    }

    /// Tile space back to the frame.
    pub fn frame_of(&self, x: f32, y: f32) -> (f32, f32) {
        let (i, across) = if self.axis == 0 {
            (x - self.x as f32, y - self.y as f32)
        } else {
            (y - self.y as f32, x - self.x as f32)
        };
        let a = if self.flip > 0 { across } else { 1.0 - across };
        (i, a)
    }

    /// A frame direction `(di, da)` as a tile-space direction.
    pub fn dir(&self, di: f32, da: f32) -> (f32, f32) {
        let da = da * self.flip as f32;
        if self.axis == 0 { (di, da) } else { (da, di) }
    }

    /// The frame of a planned airfield: the runway gives the axis and the
    /// origin, the taxiway the side the apron is on.
    pub fn of(ap: &Airport) -> Option<Frame> {
        let (a, b) = (*ap.runway.first()?, *ap.runway.get(1)?);
        let axis = if b.0 != a.0 { 0 } else { 1 };
        let t = *ap.taxiway.first()?;
        let flip = if axis == 0 { (t.1 - a.1).signum() } else { (t.0 - a.0).signum() };
        if flip == 0 {
            return None;
        }
        Some(Frame { axis, flip, x: a.0, y: a.1 })
    }

    /// How far across the taxiway lies from the runway (4 for a B216 layout,
    /// 3 for the B58 one).
    pub fn taxi_row(&self, ap: &Airport) -> i32 {
        let Some(&t) = ap.taxiway.first() else { return 0 };
        if self.axis == 0 { (t.1 - self.y).abs() } else { (t.0 - self.x).abs() }
    }
}

/// Everything derived from the frame, the runway's length and the stage.
#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    pub frame: Frame,
    pub stage: AirportStage,
    /// Runway tiles along.
    pub len: i32,
    /// Where the airfield was first laid out to (the hangar, tower and fuel
    /// farm sit at its end and never move).
    pub len0: i32,
    /// Connector taxiways (frame `i` of each), runway to taxiway, sorted.
    pub connectors: Vec<i32>,
    pub stands: Vec<Stand>,
    /// The terminal's extent along (`i0..i1`, rows 12-13).
    pub terminal: (i32, i32),
    /// The tower's tile along (rows 12-13), if the stage has one.
    pub tower: Option<i32>,
    /// Hangars (`i0`, width) on rows 7-10.
    pub hangars: Vec<(i32, i32)>,
    /// The fuel farm: first tile along, tank count (rows 12-13).
    pub fuel: (i32, i32),
    /// The car park's extent along (rows 15-16).
    pub park: (i32, i32),
    /// The service road's extent along (row 11).
    pub service: (i32, i32),
    /// Where the ground vehicles park (frame `i` on the service road).
    pub depot: i32,
    /// Where the landside rows (12-16: terminal, tower, fuel farm, kerb,
    /// car park) end along; the airside rows run to `service.1`.
    pub landside: i32,
}

impl Layout {
    /// The layout of a planned airfield (B216 frame only: a B58 field is
    /// re-planned first, see `Sim::upgrade_airport_layout`).
    pub fn of(ap: &Airport) -> Option<Layout> {
        let frame = Frame::of(ap)?;
        if frame.taxi_row(ap) != TAXI_ROW {
            return None;
        }
        // The hangar was placed at the first layout's far end (len0 - 4) and
        // never moves, so it carries the first length.
        let len0 = ap
            .hangar
            .map(|h| if frame.axis == 0 { h.x - frame.x } else { h.y - frame.y } + 4)
            .unwrap_or(ap.runway.len() as i32);
        Some(Self::build(frame, ap.runway.len() as i32, len0.max(8), ap.stage))
    }

    /// The layout for a frame, runway length, first length and stage.
    pub fn build(frame: Frame, len: i32, len0: i32, stage: AirportStage) -> Layout {
        // The hangar, the tower and the fuel farm sit at the far end of the
        // first layout; the stands fill the apron before them.
        let hangar_i = (len0 - 4).max(4);
        let mut stands = Vec::new();
        let mut i = 2;
        let room = hangar_i;
        match stage {
            AirportStage::Strip => {
                while i + StandSize::Ga.width() <= room && stands.len() < 3 {
                    stands.push(Stand { i: i as f32 + 1.0, size: StandSize::Ga, bridge: false });
                    i += StandSize::Ga.width();
                }
            }
            AirportStage::Regional => {
                // Three code-C stands, airstairs on the first (a turboprop's
                // own), a bridge on the rest.
                while i + StandSize::Narrow.width() <= room && stands.len() < 3 {
                    let n = stands.len();
                    stands.push(Stand { i: i as f32 + 1.5, size: StandSize::Narrow, bridge: n > 0 });
                    i += StandSize::Narrow.width();
                }
            }
            AirportStage::International => {
                // The regional stands stay; the apron fills to the hangar with
                // wide-body stands first, then code C.
                let mut wides = 0;
                loop {
                    let want = if wides < 2 && i + StandSize::Wide.width() <= room && stands.len() >= 1 {
                        StandSize::Wide
                    } else {
                        StandSize::Narrow
                    };
                    let w = want.width();
                    if i + w > room || stands.len() >= 7 {
                        break;
                    }
                    if want == StandSize::Wide {
                        wides += 1;
                    }
                    stands.push(Stand { i: i as f32 + w as f32 / 2.0, size: want, bridge: true });
                    i += w;
                }
            }
        }
        let apron_end = stands.last().map(|s| (s.i + s.size.width() as f32 / 2.0).ceil() as i32).unwrap_or(4);
        // The landside (terminal, tower, fuel farm, kerb and car park) ends
        // with the hangar; the airside can run on past it.
        let landside = hangar_i + 3;
        let mut airside = landside;
        if stage == AirportStage::International {
            // Remote stands (B216 round 2): beyond the hangar, in the
            // international runway's extension, code-C stands boarded by
            // airstairs and bus, as at any busy field whose piers are full.
            // The ground vehicles' depot moves to their far end so every
            // stand still lies upstream of it (the service road's one-way
            // lanes), and the road stays inside the runway's length.
            let mut r = landside;
            let w = StandSize::Narrow.width();
            while r + w + 3 <= len {
                stands.push(Stand { i: r as f32 + w as f32 / 2.0, size: StandSize::Narrow, bridge: false });
                r += w;
            }
            airside = r.max(landside);
            if airside > landside {
                airside += 3;
            }
        }
        let terminal = match stage {
            // A clubhouse at a grass field.
            AirportStage::Strip => (2, 2 + 3.min(apron_end - 2).max(2)),
            _ => (1, apron_end.max(4)),
        };
        let tower = match stage {
            AirportStage::Strip => None,
            _ => Some(hangar_i - 1),
        };
        let hangars = match stage {
            AirportStage::International => vec![(hangar_i, 3)],
            _ => vec![(hangar_i, 3)],
        };
        let fuel = (hangar_i, match stage {
            AirportStage::Strip => 1,
            AirportStage::Regional => 2,
            AirportStage::International => 3,
        });
        let park = match stage {
            AirportStage::Strip => (2, 4),
            _ => (1, terminal.1),
        };
        let service = (1, airside);
        let mut connectors = vec![0, len - 1];
        if stage >= AirportStage::Regional && len >= 10 {
            connectors.push((len as f32 * 0.55).round() as i32);
        }
        if stage >= AirportStage::International && len >= 18 {
            connectors.push((len as f32 * 0.78).round() as i32);
        }
        connectors.sort_unstable();
        connectors.dedup();
        Layout {
            frame,
            stage,
            len,
            len0,
            connectors,
            stands,
            terminal,
            tower,
            hangars,
            fuel,
            park,
            service,
            landside,
            depot: airside - 2,
        }
    }

    /// A stand's tile (the middle of its rows 7-10 at its centre).
    pub fn stand_tile(&self, s: &Stand) -> (i32, i32) {
        self.frame.tile(s.i.floor() as i32, 8)
    }

    /// Frame rectangle `(i0, a0, i1, a1)` (exclusive ends) as tiles.
    pub fn rect_tiles(&self, i0: i32, a0: i32, i1: i32, a1: i32) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        for a in a0..a1 {
            for i in i0..i1 {
                out.push(self.frame.tile(i, a));
            }
        }
        out
    }

    /// The paved connector tiles (rows 2-4 at each connector).
    pub fn connector_tiles(&self) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        for &c in &self.connectors {
            for a in RUNWAY_W..TAXI_ROW {
                out.push(self.frame.tile(c, a));
            }
        }
        out
    }

    /// The approach lights beyond each threshold: five tiles out along the
    /// centre line (ICAO simple approach lighting is 420 m; a precision
    /// system 900 m, scaled by the runway's own D142 factor).
    pub fn approach_tiles(&self) -> Vec<(i32, i32, i32)> {
        let n = match self.stage {
            AirportStage::Strip => 0,
            AirportStage::Regional => 3,
            AirportStage::International => 5,
        };
        let mut out = Vec::new();
        for k in 1..=n {
            // (tile, distance out from the threshold, which end).
            let (x, y) = self.frame.tile(-k, 0);
            out.push((x, y, -k));
            let (x, y) = self.frame.tile(self.len - 1 + k, 0);
            out.push((x, y, k));
        }
        out
    }

    /// Every tile the airfield uses besides the runway, its shoulders and the
    /// taxiway: apron, connectors, service road, terminal, tower, hangars,
    /// fuel farm, kerb road and car park.
    pub fn land_tiles(&self) -> Vec<(i32, i32)> {
        let apron_end = self.service.1;
        let mut out = self.connector_tiles();
        out.extend(self.rect_tiles(1, APRON_ROW, apron_end, TERMINAL_ROW));
        out.extend(self.rect_tiles(1, TERMINAL_ROW, self.landside, PARK_ROW + 2));
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The runway's true heading for take-offs along `+i` (end 0) or `-i`.
    pub fn true_heading(&self, end: u8) -> f64 {
        let (dx, dy) = self.frame.dir(if end == 0 { 1.0 } else { -1.0 }, 0.0);
        crate::wmm::tile_heading(dx, dy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_round_trips() {
        for axis in [0u8, 1] {
            for flip in [1, -1] {
                let f = Frame { axis, flip, x: 20, y: 30 };
                for (i, a) in [(0.5f32, 0.5f32), (3.25, 4.5), (10.0, 9.75)] {
                    let (x, y) = f.world(i, a);
                    let (i2, a2) = f.frame_of(x, y);
                    assert!((i - i2).abs() < 1e-4 && (a - a2).abs() < 1e-4, "{axis} {flip}: {i},{a} -> {i2},{a2}");
                    // The continuous point lies in the tile the frame names.
                    let t = f.tile(i.floor() as i32, a.floor() as i32);
                    assert_eq!((x.floor() as i32, y.floor() as i32), t, "{axis} {flip} ({i},{a})");
                }
            }
        }
    }

    #[test]
    fn stands_fit_their_apron_and_grow_with_the_era() {
        let f = Frame { axis: 0, flip: 1, x: 0, y: 0 };
        for len0 in [10, 14, 18, 24] {
            let mut last = 0;
            for st in [AirportStage::Strip, AirportStage::Regional, AirportStage::International] {
                // The international era lengthens the runway by up to 7.
                let l = Layout::build(f, len0 + if st == AirportStage::International { 7 } else { 3 }, len0, st);
                assert!(!l.stands.is_empty(), "len0 {len0} {st:?}: no stand");
                for w in l.stands.windows(2) {
                    let gap = w[1].i - w[0].i;
                    let need = (w[0].size.width() + w[1].size.width()) as f32 / 2.0;
                    assert!(gap + 1e-3 >= need, "stands overlap: {:?}", w);
                }
                for s in &l.stands {
                    let h = l.hangars[0];
                    let before = s.i + s.size.width() as f32 / 2.0 <= h.0 as f32 + 1e-3;
                    let beyond = s.i - s.size.width() as f32 / 2.0 >= (h.0 + h.1) as f32 - 1e-3;
                    assert!(before || beyond, "a stand runs into the hangar");
                    // Every stand lies upstream of the vehicles' depot and on
                    // the taxiway's length.
                    assert!(s.i + s.size.width() as f32 / 2.0 <= l.depot as f32 + 1e-3, "a stand beyond the depot");
                    assert!(s.i + s.size.width() as f32 / 2.0 <= l.len as f32 - 1.0, "a stand off the taxiway's end");
                    assert!(!beyond || !s.bridge, "a remote stand with a jet bridge");
                }
                if st != AirportStage::Strip {
                    assert!(l.stands.len() >= last, "{st:?} has fewer stands than the stage before");
                    last = l.stands.len();
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod site_tests {
    use crate::{Pace, Sim};

    /// A desktop-sized world (the 7040x1440 union) at `days`.
    pub(crate) fn world(seed: u64, days: f64) -> Sim {
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
        let mut s = Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
        crate::theme_tests::pin(&mut s); // B256: an ordinary town's test
        s.set_viewport(vp.origin.0, vp.origin.1, 7040, 1440);
        s.ending.world_days = 1e9;
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    }

    /// B216: the bigger airfield still finds a site, every site is laid out
    /// as a working airport, and nothing the city built stands on it.
    #[test]
    fn airfields_are_sited_and_kept_clear() {
        let mut sited = 0;
        for seed in [1u64, 2, 3, 4, 5, 6] {
            let s = world(seed, 26.0);
            let Some(ap) = s.rail.airport.as_ref() else {
                eprintln!("seed {seed}: no airport");
                continue;
            };
            let l = ap.layout().expect("a B216 layout");
            sited += 1;
            eprintln!("seed {seed}: {} len {} stands {} connectors {:?}", ap.stage.name(), l.len, l.stands.len(), l.connectors);
            let mut tiles = ap.runway_tiles();
            tiles.extend(ap.taxiway.iter().copied());
            tiles.extend(l.land_tiles());
            for &(x, y) in &tiles {
                assert!(!s.lots.iter().any(|lot| lot.covers(x, y)), "seed {seed}: a lot on airfield tile ({x},{y})");
                assert!(!s.map.at(x, y).kind.is_lane(), "seed {seed}: a street through the airfield at ({x},{y})");
            }
            for (x, y) in ap.approach_clear() {
                if s.map.in_bounds(x, y) {
                    assert_eq!(s.map.at(x, y).prop, map::Prop::None, "seed {seed}: a tree or prop in the approach at ({x},{y})");
                }
            }
            // Nothing tall in front of the runway, taxiway or apron as the
            // camera sees them (round 2: a wood hid the taxiway's end).
            for (x, y) in ap.view_clear() {
                if s.map.in_bounds(x, y) {
                    assert_eq!(s.map.at(x, y).prop, map::Prop::None, "seed {seed}: a tree in front of the movement area at ({x},{y})");
                }
            }
        }
        assert!(sited >= 4, "only {sited} of 6 worlds found an airfield site");
    }
}
