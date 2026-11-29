//! B215 (D182): the rules of the water. Pure functions, no `Sim`, so every rule
//! can be tested on a scripted case.
//!
//! * **COLREGs (IMO 1972):** Rule 13 overtaking, Rule 14 head-on, Rule 15
//!   crossing, Rule 18 responsibilities between vessels (a vessel gives way to
//!   those above it in the ladder), Rule 9 keep to the starboard side of a
//!   channel (and a small boat does not impede a big one), Rule 6 safe speed.
//! * **Sailing:** a sailing vessel cannot sail closer than about 40-45 degrees
//!   to the true wind; one that must go there lowers sail and motors, and a
//!   motoring sailboat is a *power-driven* vessel for the rules (Rule 18).
//! * **Weather:** sailing days are Beaufort 2-5 in daylight in the season;
//!   fishing boats stay in from Beaufort 7; ferries run on a timetable.
//! * **Buoyage:** IALA Region A (red to port when returning from sea) or B
//!   (the Americas, Japan, Korea, the Philippines: red to starboard).
//! * **Lights (Rules 21-23):** masthead, side and stern lights, the fishing
//!   pair, the anchor light.
//!
//! Headings are tile-grid vectors in screen coordinates (y down), so a
//! positive cross product `a.x*d.y - a.y*d.x` puts `d` to starboard (the right
//! hand looking forward). Compass bearings follow the view's convention
//! (`render::light`, H12/T107): the camera faces **south** (the equator) on the
//! northern hemisphere, so south is the far edge (screen-up), north the near
//! edge, east screen-left: tile +x is north-west (315), +y north-east (45),
//! -x south-east (135), -y south-west (225), the inverse of
//! `light::toward(az) = ((cos az - sin az), (sin az + cos az)) / sqrt2`. On the
//! southern hemisphere the view faces north (B205 r2 `sky::view_az`): every
//! bearing turns 180 degrees ([`view_bearing`]).

/// The ladder of Rule 18: higher is more entitled to keep its course.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Class {
    /// A power-driven vessel (a motoring sailboat is one too).
    Power = 0,
    /// A vessel under sail only.
    Sail = 1,
    /// A vessel engaged in fishing (not one merely going to the grounds).
    Fishing = 2,
    /// Constrained by her draught, or restricted in her ability to manoeuvre:
    /// a loaded ship in the channel, a tug with a tow, a dredger.
    Restricted = 3,
}

/// What the rules need to know about one vessel.
#[derive(Clone, Copy, Debug)]
pub struct Vessel {
    pub pos: (f32, f32),
    /// Unit heading.
    pub dir: (f32, f32),
    pub class: Class,
    /// Length in tiles.
    pub len: f32,
    pub speed: f32,
}

/// What vessel A must do about vessel B.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Duty {
    /// A keeps clear: slows, stops or alters (to starboard) early.
    GiveWay,
    /// A holds course and speed (and keeps clear only to avoid a collision).
    StandOn,
    /// Head-on between equals: both alter to starboard.
    BothStarboard,
    /// Nothing to resolve (the vessels are not on converging courses).
    Clear,
}

/// How the two meet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Meeting {
    HeadOn,
    Crossing,
    /// A overtakes B.
    Overtaking,
    /// B overtakes A.
    Overtaken,
    Apart,
}

/// Bearing of `d` from heading `dir`, degrees, positive to starboard, -180..180.
pub fn rel_bearing(dir: (f32, f32), d: (f32, f32)) -> f32 {
    let cross = dir.0 * d.1 - dir.1 * d.0;
    let dot = dir.0 * d.0 + dir.1 * d.1;
    cross.atan2(dot).to_degrees()
}

fn unit(v: (f32, f32)) -> (f32, f32) {
    let n = (v.0 * v.0 + v.1 * v.1).sqrt().max(1e-6);
    (v.0 / n, v.1 / n)
}

/// Angle between two headings, 0..180 degrees.
pub fn angle_between(a: (f32, f32), b: (f32, f32)) -> f32 {
    let (a, b) = (unit(a), unit(b));
    (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Rule 13: is `a` in the sector abaft the beam (more than 22.5 degrees abaft
/// `b`'s beam, so 112.5 degrees either side of dead astern... i.e. its bearing
/// from `b` is more than 112.5 degrees off `b`'s heading) and not slower?
pub fn classify(a: &Vessel, b: &Vessel) -> Meeting {
    let ab = (b.pos.0 - a.pos.0, b.pos.1 - a.pos.1);
    let ba = (-ab.0, -ab.1);
    let dist = (ab.0 * ab.0 + ab.1 * ab.1).sqrt();
    if dist < 1e-4 {
        return Meeting::Crossing;
    }
    let beta_a = rel_bearing(a.dir, ab); // where B lies from A
    let beta_b = rel_bearing(b.dir, ba); // where A lies from B
    let between = angle_between(a.dir, b.dir);
    // Overtaking: the one coming up from abaft the other's beam, going the
    // same way (courses within 90 degrees), a faster one or one that is closing.
    if beta_b.abs() > 112.5 && between < 90.0 && beta_a.abs() < 90.0 {
        return Meeting::Overtaking;
    }
    if beta_a.abs() > 112.5 && between < 90.0 && beta_b.abs() < 90.0 {
        return Meeting::Overtaken;
    }
    // Head-on: each sees the other nearly ahead and the courses reciprocal.
    if beta_a.abs() < 15.0 && beta_b.abs() < 15.0 && between > 160.0 {
        return Meeting::HeadOn;
    }
    // Moving apart: each is moving away from the other.
    let closing = a.dir.0 * ab.0 + a.dir.1 * ab.1 - (b.dir.0 * ab.0 + b.dir.1 * ab.1);
    if closing <= 0.0 && beta_a.abs() > 90.0 && beta_b.abs() > 90.0 {
        return Meeting::Apart;
    }
    Meeting::Crossing
}

/// What `a` must do about `b` (Rules 9, 12, 13, 14, 15, 18). For two
/// vessels under sail use [`duty_sail`], which needs the wind.
pub fn duty(a: &Vessel, b: &Vessel) -> Duty {
    let m = classify(a, b);
    if m == Meeting::Apart {
        return Duty::Clear;
    }
    // Rule 13: whatever the ladder says, the overtaker keeps clear.
    match m {
        Meeting::Overtaking => return Duty::GiveWay,
        Meeting::Overtaken => return Duty::StandOn,
        _ => {}
    }
    // Rule 18: a lower rung gives way to a higher one.
    if a.class != b.class {
        return if a.class < b.class { Duty::GiveWay } else { Duty::StandOn };
    }
    // Rule 9: between two power-driven vessels a much smaller one does not
    // impede a vessel that can only navigate in the channel.
    if a.class == Class::Power && (a.len * 2.5 < b.len || b.len * 2.5 < a.len) {
        return if a.len < b.len { Duty::GiveWay } else { Duty::StandOn };
    }
    match m {
        // Rule 14: both alter course to starboard and pass port to port.
        Meeting::HeadOn => Duty::BothStarboard,
        // Rule 15: the vessel that has the other on her own starboard side
        // gives way.
        _ => {
            let beta = rel_bearing(a.dir, (b.pos.0 - a.pos.0, b.pos.1 - a.pos.1));
            if beta > 0.0 {
                Duty::GiveWay
            } else {
                Duty::StandOn
            }
        }
    }
}

// ---------------------------------------------------------------- wind

/// Compass bearing (degrees, north 0, clockwise) a tile heading points to, on
/// a northern-hemisphere map (the camera faces south; see the module docs).
pub fn compass_of(dir: (f32, f32)) -> f32 {
    // light::toward: tile (a, b) = ((cos - sin), (sin + cos)) / sqrt2, so
    // cos az ~ a + b and sin az ~ b - a.
    let deg = (dir.1 - dir.0).atan2(dir.0 + dir.1).to_degrees();
    deg.rem_euclid(360.0)
}

/// A real compass bearing (the weather's wind direction) in the map's frame:
/// unchanged on the northern hemisphere, turned 180 degrees on the southern,
/// where the view faces north (B205 r2 `sky::view_az`).
pub fn view_bearing(bearing: f32, south: bool) -> f32 {
    if south { (bearing + 180.0).rem_euclid(360.0) } else { bearing.rem_euclid(360.0) }
}

/// The tile heading of a compass bearing (inverse of [`compass_of`]).
pub fn dir_of(bearing: f32) -> (f32, f32) {
    let r = bearing.to_radians();
    let (s, c) = (r.sin(), r.cos());
    let k = std::f32::consts::FRAC_1_SQRT_2;
    ((c - s) * k, (s + c) * k)
}

/// The angle (0..180) between a heading and the direction the wind blows
/// *from* (compass degrees): 0 is dead into the wind.
pub fn off_wind(dir: (f32, f32), wind_from: f32) -> f32 {
    let d = (compass_of(dir) - wind_from).rem_euclid(360.0);
    if d > 180.0 { 360.0 - d } else { d }
}

/// A sailing vessel cannot make way closer than this to the wind.
pub const NO_GO: f32 = 45.0;
/// The tests' hard limit: a boat under sail is never closer than this.
pub const NO_GO_HARD: f32 = 40.0;

/// Can a sailboat be under sail on this heading?
pub fn can_sail(dir: (f32, f32), wind_from: f32) -> bool {
    off_wind(dir, wind_from) >= NO_GO
}

/// Which tack: +1 wind over the starboard side (starboard tack), -1 port tack.
pub fn tack(dir: (f32, f32), wind_from: f32) -> i32 {
    let d = (wind_from - compass_of(dir)).rem_euclid(360.0);
    if d < 180.0 { 1 } else { -1 }
}

/// Rule 12: two sailing vessels. On different tacks the one with the wind on
/// her port side (port tack) keeps out of the way; on the same tack the one to
/// windward keeps out of the way of the one to leeward.
pub fn duty_sail(a: &Vessel, b: &Vessel, wind_from: f32) -> Duty {
    let m = classify(a, b);
    if m == Meeting::Apart {
        return Duty::Clear;
    }
    match m {
        Meeting::Overtaking => return Duty::GiveWay,
        Meeting::Overtaken => return Duty::StandOn,
        _ => {}
    }
    let (ta, tb) = (tack(a.dir, wind_from), tack(b.dir, wind_from));
    if ta != tb {
        return if ta < 0 { Duty::GiveWay } else { Duty::StandOn };
    }
    // Same tack: windward is the side the wind comes from. Project the
    // vector a->b on the direction the wind comes from: b to windward of a
    // means a is to leeward and stands on.
    let w = dir_of(wind_from);
    let ab = (b.pos.0 - a.pos.0, b.pos.1 - a.pos.1);
    if ab.0 * w.0 + ab.1 * w.1 > 0.0 { Duty::StandOn } else { Duty::GiveWay }
}

/// How close to the wind a boat sails on a tack: a little outside the no-go
/// zone, so a beat never comes within [`NO_GO_HARD`].
pub const BEAT: f32 = 48.0;

/// Real tacking (round 2): the two legs a sailing boat sails to make good a
/// course `seg` (tile heading) that lies inside the no-go zone. Returns each
/// leg's angle off `seg` in degrees (starboard positive): leg one heads `BEAT`
/// degrees to one side of the wind, leg two `BEAT` to the other, and
/// alternating them makes good `seg`. A course near the edge of the zone has
/// one leg close to it and the other near (even a little past) the beam, as
/// it really is. None when `seg` can be sailed directly.
pub fn tack_legs(seg: (f32, f32), wind_from: f32) -> Option<(f32, f32)> {
    let c = compass_of(seg);
    let rel = ((c - wind_from + 540.0).rem_euclid(360.0)) - 180.0; // seg off the wind, signed
    if rel.abs() >= NO_GO {
        return None;
    }
    // Leg headings (compass) wind +- BEAT, as angles off the course; compass
    // angles grow clockwise, and clockwise is starboard on this map's tile
    // grid as well (a positive cross product).
    Some((BEAT - rel, -BEAT - rel))
}

/// Where the boom lies for a heading `off` degrees off the wind (0..180): close
/// hauled (45) it is sheeted in near the centreline, on a beam reach about 40
/// degrees out, running (180) it is out near 80. Degrees off the centreline.
pub fn boom_angle(off: f32) -> f32 {
    if off < NO_GO {
        return 0.0;
    }
    (8.0 + (off - NO_GO) * 0.55).clamp(8.0, 82.0)
}

/// Beaufort force from a wind speed in km/h.
pub fn beaufort(kmh: f32) -> u8 {
    const UPPER: [f32; 12] = [1.0, 5.0, 11.0, 19.0, 28.0, 38.0, 49.0, 61.0, 74.0, 88.0, 102.0, 117.0];
    UPPER.iter().position(|&u| kmh < u).map(|p| p as u8).unwrap_or(12)
}

/// Is it a day for sailing for pleasure? Daylight, Beaufort 2-5, and in
/// season (`season` 0 deep winter .. 1 midsummer, the calendar's, B211).
pub fn sailing_day(hod: f32, kmh: f32, season: f32) -> bool {
    let f = beaufort(kmh);
    (7.5..19.5).contains(&hod) && (2..=5).contains(&f) && season >= 0.35
}

/// Fishing boats stay in port from Beaufort 7 (a near gale), or in a storm.
pub fn fishing_gale(kmh: f32) -> bool {
    beaufort(kmh) >= 7
}

/// Inshore fleets: leave 03:00-05:00, land 07:00-11:00. `u` is the boat's own
/// 0..1 offset. Returns (leaves, starts for home, is home).
pub fn fishing_hours(u: f32) -> (f32, f32, f32) {
    let leaves = 3.0 + 2.0 * u;
    let lands = 7.0 + 4.0 * u;
    (leaves, lands - 1.5, lands)
}

// ------------------------------------------------------------ timetables

/// Minutes between ferry departures by city size (lots): 15-60 min.
pub fn ferry_interval_min(lots: u32) -> f32 {
    match lots {
        0..=14 => 60.0,
        15..=39 => 45.0,
        40..=99 => 30.0,
        _ => 15.0,
    }
}

/// Ferries run 06:00-23:00.
pub fn ferry_hours(hod: f32) -> bool {
    (6.0..23.0).contains(&hod)
}

/// Is the clock inside the departure window of a timetable slot (`offset_min`
/// shifts a route's slots so the two ends are not in step)?
pub fn ferry_slot(hod: f32, interval_min: f32, offset_min: f32) -> bool {
    let m = (hod * 60.0 - offset_min).rem_euclid(interval_min);
    m < 2.0
}

// ------------------------------------------------------------- harbour

/// Rule 6, and the usual harbour byelaw: 5-8 knots in the harbour. This is
/// the factor on a boat's speed within `harbour_tiles` of a berth.
pub fn safe_speed(dist_to_berth: f32, harbour_tiles: f32) -> f32 {
    if dist_to_berth >= harbour_tiles {
        1.0
    } else {
        (0.45 + 0.55 * (dist_to_berth / harbour_tiles)).clamp(0.45, 1.0)
    }
}

// ------------------------------------------------------------- buoyage

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Region {
    /// Europe, Africa, most of Asia, Oceania: red to port when returning.
    A,
    /// The Americas, Japan, Korea, the Philippines: red to starboard.
    B,
}

/// IALA region from an ISO 3166 alpha-2 country code.
pub fn region_for_country(code: &str) -> Region {
    match code.trim().to_ascii_uppercase().as_str() {
        "US" | "CA" | "MX" | "BZ" | "CR" | "SV" | "GT" | "HN" | "NI" | "PA" | "CU" | "DO" | "HT" | "JM" | "BS" | "BB"
        | "TT" | "CO" | "VE" | "EC" | "PE" | "BO" | "BR" | "CL" | "AR" | "UY" | "PY" | "GY" | "SR" | "JP" | "KR" | "PH"
        | "PR" | "VI" | "GU" => Region::B,
        _ => Region::A,
    }
}

/// Which side of a returning vessel the red marks stand on: -1 port, +1 starboard.
pub fn red_side(region: Region) -> i32 {
    match region {
        Region::A => -1,
        Region::B => 1,
    }
}

// -------------------------------------------------------------- lights

/// The lights a vessel shows (Rules 21-23).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Lights {
    /// White masthead lights: 0 none, 1, or 2 (over 50 m).
    pub masthead: u8,
    pub port_red: bool,
    pub starboard_green: bool,
    pub stern_white: bool,
    /// Fishing: the all-round pair (top, bottom), as 'g'/'r' over white.
    pub fishing: Option<char>,
    /// At anchor: one white all-round light.
    pub anchor: bool,
    /// Tug with a tow: two (or three) masthead lights in a vertical line.
    pub tow_masthead: bool,
}

/// What a vessel shows. `length_m` real length; `under_way` false at anchor or
/// made fast; `trawling` for green-over-white, else red-over-white fishing.
pub fn lights(class: Class, length_m: f32, under_way: bool, sailing: bool, fishing: Option<bool>, towing: bool) -> Lights {
    if !under_way {
        return Lights { anchor: true, ..Lights::default() };
    }
    let mut l = Lights { port_red: true, starboard_green: true, stern_white: true, ..Lights::default() };
    if sailing && class == Class::Sail {
        // Sidelights and stern only (the masthead is not shown under sail).
        return l;
    }
    l.masthead = if length_m > 50.0 { 2 } else { 1 };
    if let Some(trawl) = fishing {
        l.fishing = Some(if trawl { 'g' } else { 'r' });
    }
    if towing {
        l.tow_masthead = true;
        l.masthead = 2;
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, dx: f32, dy: f32, class: Class, len: f32) -> Vessel {
        Vessel { pos: (x, y), dir: unit((dx, dy)), class, len, speed: 1.0 }
    }

    #[test]
    fn head_on_both_alter_to_starboard() {
        let a = v(0.0, 0.0, 1.0, 0.0, Class::Power, 1.0);
        let b = v(8.0, 0.1, -1.0, 0.0, Class::Power, 1.0);
        assert_eq!(classify(&a, &b), Meeting::HeadOn);
        assert_eq!(duty(&a, &b), Duty::BothStarboard);
        assert_eq!(duty(&b, &a), Duty::BothStarboard);
    }

    #[test]
    fn crossing_gives_way_to_the_vessel_on_the_starboard_side() {
        // A heads east; B is south of it (screen down = starboard) heading north.
        let a = v(0.0, 0.0, 1.0, 0.0, Class::Power, 1.0);
        let b = v(4.0, 4.0, 0.0, -1.0, Class::Power, 1.0);
        assert_eq!(classify(&a, &b), Meeting::Crossing);
        assert!(rel_bearing(a.dir, (4.0, 4.0)) > 0.0, "B is on A's starboard side");
        assert_eq!(duty(&a, &b), Duty::GiveWay, "A has B on her starboard side: A gives way");
        assert_eq!(duty(&b, &a), Duty::StandOn, "B has A on her port side: B stands on");
        // Mirror image: B to port.
        let c = v(4.0, -4.0, 0.0, 1.0, Class::Power, 1.0);
        assert_eq!(duty(&a, &c), Duty::StandOn);
        assert_eq!(duty(&c, &a), Duty::GiveWay);
    }

    #[test]
    fn the_overtaker_gives_way_whatever_the_ladder_says() {
        // A comes up astern of a slower B, both heading east; B is a ship.
        let a = v(0.0, 0.0, 1.0, 0.0, Class::Power, 0.5);
        let b = v(3.0, 0.3, 1.0, 0.0, Class::Restricted, 3.0);
        assert_eq!(classify(&a, &b), Meeting::Overtaking);
        assert_eq!(duty(&a, &b), Duty::GiveWay);
        assert_eq!(duty(&b, &a), Duty::StandOn);
        // A restricted vessel overtaking a small power boat still keeps clear.
        let small = v(5.0, 0.0, 1.0, 0.0, Class::Power, 0.5);
        let big = v(0.0, 0.2, 1.0, 0.0, Class::Restricted, 3.0);
        assert_eq!(duty(&big, &small), Duty::GiveWay);
    }

    #[test]
    fn power_gives_way_to_sail_and_both_to_fishing() {
        let power = v(0.0, 0.0, 1.0, 0.0, Class::Power, 1.0);
        let sail = v(4.0, -4.0, 0.0, 1.0, Class::Sail, 1.0); // on A's port side: A would stand on
        assert_eq!(duty(&power, &sail), Duty::GiveWay, "Rule 18: power gives way to sail");
        assert_eq!(duty(&sail, &power), Duty::StandOn);
        let fish = v(4.0, -4.0, 0.0, 1.0, Class::Fishing, 1.0);
        assert_eq!(duty(&sail, &fish), Duty::GiveWay);
        assert_eq!(duty(&power, &fish), Duty::GiveWay);
        let ship = v(4.0, -4.0, 0.0, 1.0, Class::Restricted, 3.0);
        assert_eq!(duty(&fish, &ship), Duty::GiveWay);
    }

    #[test]
    fn a_small_power_boat_keeps_out_of_a_big_ones_way() {
        // Rule 9: the dinghy has the ferry on her port side, so by Rule 15
        // alone she would stand on; the ferry is five times as long.
        let dinghy = v(0.0, 0.0, 1.0, 0.0, Class::Power, 0.3);
        let ferry = v(4.0, -4.0, 0.0, 1.0, Class::Power, 1.6);
        assert_eq!(duty(&dinghy, &ferry), Duty::GiveWay);
        assert_eq!(duty(&ferry, &dinghy), Duty::StandOn);
    }

    #[test]
    fn vessels_moving_apart_have_nothing_to_resolve() {
        let a = v(0.0, 0.0, -1.0, 0.0, Class::Power, 1.0);
        let b = v(6.0, 0.0, 1.0, 0.0, Class::Power, 1.0);
        assert_eq!(duty(&a, &b), Duty::Clear);
    }

    #[test]
    fn no_sailing_inside_the_no_go_zone() {
        // Every wind on all four tile headings.
        for wind in (0..360).step_by(5) {
            for dir in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
                let off = off_wind(dir, wind as f32);
                assert_eq!(can_sail(dir, wind as f32), off >= NO_GO);
                assert!((0.0..=180.0).contains(&off));
            }
        }
        // A heading dead into the wind is not sailable, one on the beam is.
        let d = (1.0, 0.0); // north-west, 315
        assert!(!can_sail(d, 315.0));
        assert!(can_sail(d, 45.0));
        assert!(can_sail(d, 135.0)); // dead astern
        assert!(NO_GO >= NO_GO_HARD);
    }

    #[test]
    fn compass_of_tile_headings() {
        // The camera faces south (render::light): tile +x points north-west,
        // +y north-east, -x south-east, -y south-west.
        assert!((compass_of((1.0, 0.0)) - 315.0).abs() < 0.1);
        assert!((compass_of((0.0, 1.0)) - 45.0).abs() < 0.1);
        assert!((compass_of((-1.0, 0.0)) - 135.0).abs() < 0.1);
        assert!((compass_of((0.0, -1.0)) - 225.0).abs() < 0.1);
        // Far edge (screen-up, tile -x-y) is south; screen-left (-x+y) east.
        assert!((compass_of((-1.0, -1.0)) - 180.0).abs() < 0.1);
        assert!((compass_of((-1.0, 1.0)) - 90.0).abs() < 0.1);
        for b in [0.0f32, 37.0, 90.0, 200.0, 333.0] {
            assert!((compass_of(dir_of(b)) - b).abs() < 0.05, "round trip {b}");
        }
        assert_eq!(view_bearing(30.0, false), 30.0);
        assert_eq!(view_bearing(30.0, true), 210.0);
    }

    #[test]
    fn rule_12_port_tack_gives_way_and_windward_keeps_clear() {
        // Wind from the north (0). A heads north-west (+x, port... wind on her
        // starboard side), B heads north-east (+y, wind on her port side).
        let a = v(0.0, 0.0, 1.0, 0.0, Class::Sail, 1.0);
        let b = v(6.0, -6.0, 0.0, 1.0, Class::Sail, 1.0);
        assert_eq!(tack(a.dir, 0.0), 1, "NW heading, north wind: starboard tack");
        assert_eq!(tack(b.dir, 0.0), -1, "NE heading, north wind: port tack");
        assert_eq!(duty_sail(&b, &a, 0.0), Duty::GiveWay, "port tack keeps clear");
        assert_eq!(duty_sail(&a, &b, 0.0), Duty::StandOn);
        // Same tack, abeam: the windward one (to the north, tile +x+y) keeps
        // clear.
        let lee = v(0.0, 0.0, 1.0, 0.0, Class::Sail, 1.0);
        let wind = v(0.0, 2.0, 1.0, 0.0, Class::Sail, 1.0);
        assert_eq!(duty_sail(&wind, &lee, 0.0), Duty::GiveWay, "windward keeps clear");
        assert_eq!(duty_sail(&lee, &wind, 0.0), Duty::StandOn);
    }

    #[test]
    fn tacking_legs_stay_outside_the_no_go_zone() {
        for wind in (0..360).step_by(5) {
            let wind = wind as f32;
            for k in 0..16 {
                let a = k as f32 * 22.5;
                let seg = dir_of(a);
                match tack_legs(seg, wind) {
                    None => assert!(off_wind(seg, wind) >= NO_GO - 0.01),
                    Some((k1, k2)) => {
                        assert!(k1 > 0.0 && k2 < 0.0, "legs either side of the course: {k1} {k2}");
                        assert!(k1 - k2 > 2.0 * BEAT - 0.1, "the legs are a tack apart");
                        let n = |v: (f32, f32)| { let l = (v.0 * v.0 + v.1 * v.1).sqrt(); (v.0 / l, v.1 / l) };
                        let p = (-seg.1, seg.0);
                        for a in [k1, k2] {
                            let (sn, cs) = a.to_radians().sin_cos();
                            let h = n((seg.0 * cs + p.0 * sn, seg.1 * cs + p.1 * sn));
                            let off = off_wind(h, wind);
                            assert!((off - BEAT).abs() < 0.5, "wind {wind} seg {a}: leg {off} off the wind");
                        }
                    }
                }
            }
        }
        assert_eq!(boom_angle(30.0), 0.0);
        assert!(boom_angle(50.0) < 15.0 && boom_angle(90.0) > 25.0 && boom_angle(175.0) > 70.0);
    }

    #[test]
    fn beaufort_scale_and_sailing_days() {
        assert_eq!(beaufort(0.0), 0);
        assert_eq!(beaufort(8.0), 2);
        assert_eq!(beaufort(25.0), 4);
        assert_eq!(beaufort(45.0), 6);
        assert_eq!(beaufort(80.0), 9);
        assert!(sailing_day(13.0, 20.0, 0.9), "a breezy summer afternoon");
        assert!(!sailing_day(13.0, 2.0, 0.9), "no wind");
        assert!(!sailing_day(13.0, 45.0, 0.9), "force 6: reefed or ashore");
        assert!(!sailing_day(3.0, 20.0, 0.9), "night");
        assert!(!sailing_day(13.0, 20.0, 0.1), "deep winter");
        assert!(fishing_gale(55.0));
        assert!(!fishing_gale(30.0));
    }

    #[test]
    fn fishing_boats_leave_before_dawn_and_land_in_the_morning() {
        for k in 0..=10 {
            let (out, home_start, home) = fishing_hours(k as f32 / 10.0);
            assert!((3.0..=5.0).contains(&out));
            assert!((7.0..=11.0).contains(&home));
            assert!(home_start < home && home_start > out);
        }
    }

    #[test]
    fn ferry_timetable_by_city_size() {
        assert_eq!(ferry_interval_min(5), 60.0);
        assert_eq!(ferry_interval_min(120), 15.0);
        assert!(ferry_hours(6.0) && ferry_hours(22.5) && !ferry_hours(23.5) && !ferry_hours(3.0));
        // A half-hourly service has two windows an hour.
        let n = (0..24 * 60).filter(|&m| ferry_slot(m as f32 / 60.0, 30.0, 0.0)).count();
        assert_eq!(n, 24 * 2 * 2);
    }

    #[test]
    fn harbour_speed_limit_eases_in() {
        assert_eq!(safe_speed(10.0, 4.0), 1.0);
        assert!(safe_speed(0.0, 4.0) <= 0.46);
        assert!(safe_speed(2.0, 4.0) > safe_speed(1.0, 4.0));
    }

    #[test]
    fn buoyage_region_follows_the_country() {
        for c in ["GB", "de", "FR", "AU", "ZA", "IN", "CN", "NZ", "XX"] {
            assert_eq!(region_for_country(c), Region::A, "{c}");
        }
        for c in ["US", "CA", "MX", "BR", "JP", "kr", "PH", "AR"] {
            assert_eq!(region_for_country(c), Region::B, "{c}");
        }
        assert_eq!(red_side(Region::A), -1);
        assert_eq!(red_side(Region::B), 1);
    }

    #[test]
    fn navigation_lights_follow_rules_21_to_23() {
        let power = lights(Class::Power, 30.0, true, false, None, false);
        assert!(power.port_red && power.starboard_green && power.stern_white);
        assert_eq!(power.masthead, 1);
        let ship = lights(Class::Restricted, 120.0, true, false, None, false);
        assert_eq!(ship.masthead, 2, "two masthead lights over 50 m");
        let sail = lights(Class::Sail, 10.0, true, true, None, false);
        assert_eq!(sail.masthead, 0);
        assert!(sail.port_red && sail.starboard_green && sail.stern_white);
        let trawler = lights(Class::Fishing, 25.0, true, false, Some(true), false);
        assert_eq!(trawler.fishing, Some('g'));
        let line = lights(Class::Fishing, 12.0, true, false, Some(false), false);
        assert_eq!(line.fishing, Some('r'));
        let anchored = lights(Class::Power, 30.0, false, false, None, false);
        assert!(anchored.anchor && !anchored.port_red && anchored.masthead == 0);
        let tug = lights(Class::Restricted, 30.0, true, false, None, true);
        assert!(tug.tow_masthead);
    }
}
