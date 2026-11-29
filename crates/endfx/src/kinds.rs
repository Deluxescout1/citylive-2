//! B66: what the sim's city looks like to the renderer — in one place.
//!
//! The mapping from a sim lot (`sim::LotKind`, `sim::landmarks::LandmarkKind`)
//! to the renderer's object (`render::ObjKind`, `render::city::LandmarkKind`)
//! used to be copied into `present`, `present_x11`, `present_gnome`, the spike
//! and a dozen `tools/*` shots. Every new kind broke a tool at merge time, so
//! the table lives here once: this crate already depends on both `sim` and
//! `render`, and everything that needs the table can depend on this crate.
//!
//! Nothing here draws or decides anything; it is the translation, and only the
//! translation.

use render::CityObj;
use render::ObjKind;
use render::city::LandmarkKind as RK;
use sim::LotKind;
use sim::landmarks::LandmarkKind as SK;

/// The renderer's kind for a sim lot kind.
pub fn lot(k: LotKind) -> ObjKind {
    match k {
        LotKind::House => ObjKind::House,
        LotKind::Church => ObjKind::Church,
        LotKind::Store => ObjKind::Store,
        LotKind::Shop => ObjKind::Shop,
        LotKind::Barn => ObjKind::Barn,
        // B80: the farmhouse is an ordinary house to the renderer; its lot style
        // (6) asks the kit for the farmhouse.
        LotKind::Farmhouse => ObjKind::House,
        LotKind::Townhouse => ObjKind::Townhouse,
        LotKind::Apartment => ObjKind::Apartment,
        LotKind::Office => ObjKind::Office,
        LotKind::Tower => ObjKind::Tower,
        LotKind::Industry => ObjKind::Industry,
        LotKind::Park => ObjKind::Park,
        LotKind::Cemetery => ObjKind::Cemetery,
        LotKind::Hall => ObjKind::Hall,
        LotKind::Landmark(k) => ObjKind::Landmark(landmark(k)),
        LotKind::LogCabin => ObjKind::LogCabin,
        LotKind::CarPark => ObjKind::CarPark,
        LotKind::CarParkDeck => ObjKind::CarParkDeck,
        LotKind::GasStation => ObjKind::GasStation,
        LotKind::ChargingHub => ObjKind::ChargingHub,
        LotKind::DriveThrough => ObjKind::DriveThrough,
        LotKind::CarWash => ObjKind::CarWash,
        LotKind::Dealership => ObjKind::Dealership,
        LotKind::Motel => ObjKind::Motel,
        // B243 round 2: reserved set-piece ground (style = the piece, storeys
        // = its stage); the theme's kit draws it.
        LotKind::ThemeSite => ObjKind::SetPiece,
    }
}

/// The renderer's kind for a sim landmark kind.
pub fn landmark(k: SK) -> RK {
    match k {
        SK::Cathedral => RK::Cathedral,
        SK::Station => RK::Station,
        SK::School => RK::School,
        SK::Library => RK::Library,
        SK::FireStation => RK::FireStation,
        SK::Hospital => RK::Hospital,
        SK::Museum => RK::Museum,
        SK::Stadium => RK::Stadium,
        SK::SignatureTower => RK::SignatureTower,
        SK::Lighthouse => RK::Lighthouse,
        SK::Port => RK::Port,
        SK::FerrisWheel => RK::FerrisWheel,
        SK::Plaza => RK::Plaza,
        SK::Zoo => RK::Zoo,
        SK::Castle => RK::Castle,
        SK::Courthouse => RK::Courthouse,
        SK::PoliceStation => RK::PoliceStation,
        SK::PostOffice => RK::PostOffice,
        SK::FireShed => RK::FireShed,
    }
}

/// B78: what one lot wears, in the renderer's own shape.
pub fn wear_look(w: &sim::ageing::Wear) -> render::Wear {
    render::Wear {
        grime: w.grime,
        wet: w.wet,
        art: w.art,
        art_seed: w.art_seed,
        boarded: w.boarded,
        shut: w.shut,
        scaffold: w.scaffold,
        repaint: w.repaint,
        fascia: w.fascia,
    }
}

/// One sim lot as a renderer object, at sim time `t` (seconds).
pub fn object(l: &sim::Lot, t: f64) -> CityObj {
    CityObj {
        x: l.x,
        y: l.y,
        w: l.w,
        h: l.h,
        level: l.level,
        kind: lot(l.kind),
        storeys: l.storeys,
        style: l.style,
        stage: render::BuildStage::from_index(l.stage.index() as u8),
        seed: l.seed,
        front: l.front,
        t: t as f32,
        kit: 0,
        wear: render::Wear::default(),
        driveway: 0,
        arch: 0,
    }
}

/// Every finished-and-unfinished lot of a sim as renderer objects, in lot
/// order (the order the ending's ruin codes are indexed by).
pub fn objects(s: &sim::Sim) -> Vec<CityObj> {
    s.lots
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut o = object(l, s.time);
            // B78: the years on this building (the tick's own answer; empty
            // before the first tick, which is a city of new buildings).
            if let Some(w) = s.lot_wear(i) {
                o.wear = wear_look(w);
            }
            o.driveway = s.lot_driveway_code(l);
            // B230: the style set, parent city and era this building went up in.
            o.arch = s.lot_arch(i);
            if s.theme == map::Theme::NeonMegacity {
                megacity(&mut o, s.headroom_storeys(l.x, l.y));
            }
            o
        })
        .collect()
}

/// B243 round 2 (D212): the megacity stands far denser and taller than the
/// sim's lots: cottages and shops are mid-rise blocks, blocks are towers,
/// towers stand 2.2x. The sim's own heights set the shape (its core is the
/// tallest), and a building never rises past the land line: `headroom` is
/// the sim's room above the lot (`Sim::headroom_storeys`, in 10 px steps; a
/// storey is 30 px in the product view).
pub fn megacity(o: &mut CityObj, headroom: u8) {
    let k = map::Theme::NeonMegacity.kit().tall_k;
    let room = if headroom == u8::MAX { u8::MAX } else { (headroom as u32 * 10 / 30).max(1) as u8 };
    let h = (o.seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
    let orig = o.storeys;
    match o.kind {
        ObjKind::House | ObjKind::Townhouse => {
            o.kind = ObjKind::Apartment;
            o.storeys = 5 + (h % 5) as u8;
            o.style = 0;
        }
        ObjKind::Shop | ObjKind::Store => {
            o.kind = ObjKind::Apartment;
            o.storeys = 6 + (h % 7) as u8;
            o.style = 0;
        }
        ObjKind::Apartment => {
            o.storeys = ((o.storeys as f32 * k).round() as u32).clamp(10, 36) as u8;
            if o.storeys >= 16 && o.w * o.h >= 4 {
                o.kind = ObjKind::Tower;
            }
        }
        ObjKind::Office | ObjKind::Tower => {
            o.kind = ObjKind::Tower;
            o.storeys = ((o.storeys as f32 * k).round() as u32).clamp(18, 46) as u8;
        }
        _ => return,
    }
    o.storeys = o.storeys.min(room.max(orig));
    if o.kind == ObjKind::Tower && o.storeys < 12 {
        o.kind = ObjKind::Apartment;
    }
}


/// B72 (D78): which of every lot's windows are lit at `hour`, keyed by the lot's
/// anchor tile — the plan the renderer's window pass reads.
pub fn window_plan(s: &sim::Sim, hour: f32) -> Vec<(i32, i32, u64)> {
    let bits = s.window_plan(hour as f64, s.is_weekend());
    s.lots
        .iter()
        .enumerate()
        .map(|(i, l)| (l.x, l.y, bits.get(i).copied().unwrap_or(0)))
        .collect()
}

/// B252 stage C (D209): who is inside every lot at `hour` (customers, guests),
/// keyed by the lot's anchor tile — for the rooms behind the windows.
pub fn window_company(s: &sim::Sim, hour: f32) -> Vec<(i32, i32, u8, u8)> {
    let c = s.window_company(hour as f64);
    s.lots
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (a, b) = c.get(i).copied().unwrap_or((0, 0));
            (l.x, l.y, a, b)
        })
        .collect()
}

/// B170 (D160): which of every lot's windows stand open at `hour`, keyed by the
/// lot's anchor tile. The lights plan is the same hour's (`window_plan`).
pub fn window_open_plan(
    s: &sim::Sim,
    hour: f32,
    air: &sim::winopen::Air,
    ages: sim::winopen::Ages,
) -> Vec<(i32, i32, u64)> {
    let lights = s.window_plan(hour as f64, s.is_weekend());
    let open = s.window_open_plan(&lights, hour as f64, air, ages);
    s.lots
        .iter()
        .enumerate()
        .map(|(i, l)| (l.x, l.y, open.get(i).copied().unwrap_or(0)))
        .collect()
}

/// B170: the weather the scene is drawing, as the windows read it.
pub fn air_of(w: &render::terrain::WeatherLook) -> sim::winopen::Air {
    sim::winopen::Air {
        rain: w.rain,
        snow: w.snow,
        storm: w.storm,
        fog: w.fog,
        wind_kmh: w.wind_kmh,
        warm: w.warm,
        snow_cover: w.snow_cover,
        dust: w.dust,
    }
}

/// B49: the delivery drones over the city, five of them, by day — tile space,
/// on the **motion** clock (B241) so they glide between frames and only fly in
/// daylight of the real day (B104g: moved here from `present` and the spike,
/// which each had their own copy and had already drifted apart — the spike read
/// the stepped clock).
pub fn drone_positions(s: &sim::Sim) -> Vec<(f32, f32)> {
    if !s.drones_active() {
        return Vec::new();
    }
    let now = s.motion_smooth();
    (0..5).filter_map(|i| s.drone_at(i, 5, now)).collect()
}

/// B59/B74: the cars a sim is showing parked (bays, kerb rows, driveways, a
/// drive-through queue, a dealership's stock), as traffic bodies the scene
/// draws. The live wallpaper has its own copy of this (B66's table predates
/// this module); stills had **none** until B74's parking pass needed them, so a
/// car park in a handback shot was always empty. B75 added `style`/`signal` to
/// the body; a parked car has neither (its lights are off and no signal shows).
pub fn parked_bodies(s: &sim::Sim) -> Vec<render::traffic::Body> {
    use sim::traffic::VehicleKind;
    // B241: the blink phase is a moving thing's phase — the motion clock, as
    // in `present`'s own copy of this.
    let t = s.motion_time() as f32;
    s.car_views()
        .into_iter()
        .map(|c| {
            // B153a round 2: during hail a quarter of the parked cars ring
            // their alarms — the same bay always blinks, not a re-roll.
            let alarm = s.traffic.alarm
                && map::rng::hash2(
                    ((c.x * 100.0) + c.y) as i32,
                    c.variant as i32,
                    0x153A_0001,
                ) < 0.25;
            render::traffic::Body {
                x: c.x,
                y: c.y,
                dir: c.dir,
                kind: match c.kind {
                    VehicleKind::Cart => render::traffic::Kind::Cart,
                    VehicleKind::Car => render::traffic::Kind::Car,
                    VehicleKind::Van => render::traffic::Kind::Van,
                    VehicleKind::Taxi => render::traffic::Kind::Taxi,
                    VehicleKind::Bus => render::traffic::Kind::Bus,
                    VehicleKind::Truck => render::traffic::Kind::Truck,
                    VehicleKind::Ev => render::traffic::Kind::Ev,
                    VehicleKind::Emergency => render::traffic::Kind::Emergency,
                    VehicleKind::Bike => render::traffic::Kind::Bike,
                },
                variant: c.variant,
                style: render::traffic::Style::from_u8(c.style),
                lights: false,
                blink: if alarm { t % 2.0 } else { 0.0 },
                lift: c.lift,
                brake: c.braking,
                signal: if alarm { 3 } else { 0 },
                motion: Default::default(), wreck: 0,
            }
        })
        .collect()
}
