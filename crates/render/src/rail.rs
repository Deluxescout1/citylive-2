//! Rail, trams, boats and planes (B31): placeholder sprites plus the **static**
//! track, station platform, yard, marina pontoon and container stacks.
//!
//! The static parts are baked into the scene's static layer (they never move, so
//! a dirty-rect composite must not erase them); the movers are drawn per frame
//! with the depth plane, like the traffic.

use crate::framebuffer::{Framebuffer, Rect, Sprite};
use crate::iso::{Camera, height_unit};
use crate::palette::{self, pal, Color};
use map::TileMap;

/// What is moving, mirrored from `sim::rail::MoverKind`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Train,
    Tram,
    Boat,
    Ship,
    Plane,
    /// A bus on its line (B58).
    Bus,
    /// A harbour ferry.
    Ferry,
    /// An aircraft on the runway: taxi, take-off or landing.
    Aircraft,
    /// A level crossing's barrier arms and lights.
    Crossing,
    /// A container crane's trolley and its load.
    Crane,
    /// A worker on the cut-and-cover (B58: the subway is built visibly).
    Crew,
    /// B79: a person, a gull, a towel on the shore (`set` is the shore kind
    /// low nibble, variant high; `lift` the height in px).
    Shore,
    /// B188: a block signal beside the main line; `set` is its aspect (0 red,
    /// 1 yellow, 2 green), `dir` the way the line runs.
    Signal,
    /// B216: an airside mover: a ground vehicle, a jet bridge or the
    /// aerodrome beacon (`set` is `airfield::code`, `phase` its raise,
    /// extension or angle; a bridge's root is `trail[0]`).
    Airside,
}

/// One moving thing, ready to draw.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    /// Position of the head unit in tile space.
    pub x: f32,
    pub y: f32,
    pub dir: (f32, f32),
    pub kind: Kind,
    /// Trailing units (wagons, a tram's second car).
    pub cars: u8,
    /// Route points *behind* the head, so the cars follow the track.
    pub trail: [(f32, f32); 8],
    /// Pixels above the ground (planes).
    pub lift: i32,
    /// Lit (planes blink at night, trains carry lights).
    pub night: bool,
    /// Seconds since the mover appeared, for blinking.
    pub age: f32,
    /// The set: 0 diesel passenger, 1 electric passenger, 2 freight (B58).
    pub set: u8,
    /// A continuous 0..1 phase (a barrier's arm, a crane's trolley).
    pub phase: f32,
    /// B98: units inside a tunnel portal, not drawn: bit 8 the head, bits 0..7
    /// the trailing units.
    pub hidden: u16,
    /// B182: a train is one body per unit (engine, coach, wagon), each at its
    /// own pose on the rails; this is what that unit is. `phase` carries the
    /// doors (0 shut, 1 open) while it stands at a platform.
    pub car: crate::trains::CarLook,
    /// B126 r2: an aircraft's attitude (heading, pitch, bank, gear, flaps,
    /// lights, touchdown) for the 3D model. Other movers leave the default.
    pub air: crate::aircraft_model::AirPose,
}

/// Static things that belong in the baked layer.
#[derive(Default, Clone)]
pub struct Fixtures {
    /// Rail tiles, in order (the line).
    pub track: Vec<(i32, i32)>,
    /// B98: tunnel portals at the ends of the line that stay in the picture:
    /// (tile, unit step pointing out along the track, away from the line).
    pub portals: Vec<((i32, i32), (i32, i32))>,
    /// Level crossings (draw the sleepers across the street).
    pub crossings: Vec<(i32, i32)>,
    pub station: Option<(i32, i32)>,
    /// The platform beside the track: (x, y, side) (B31b).
    pub station_platform: Option<(i32, i32, u8)>,
    /// The tram avenue and its stops (B31b): rails in the street, kerbs at the
    /// stops.
    pub tram_line: Vec<(i32, i32)>,
    pub tram_stops: Vec<(i32, i32)>,
    pub yard: Option<(i32, i32, i32, i32)>,
    pub marina: Option<(i32, i32, i32, i32)>,
    pub port: Option<(i32, i32, i32, i32)>,
    pub containers: Vec<(i32, i32, u8)>,
    /// Everything else the city's transport builds (B58): the second track, the
    /// station, the bus and tram stops, the subway works, the airfield and the
    /// harbour. One value, so a change is one comparison.
    pub transit: Transit,
}

/// The transport fixtures that are not part of the railway itself (B58). All
/// primitives, so the whole thing compares cheaply and clones into the static
/// bake.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Transit {
    pub twin: Vec<(i32, i32)>,
    /// B185: the track crews' site (the old bend and the new one) while the
    /// line is shut, and whether the crews have started.
    pub bend_works: Vec<(i32, i32)>,
    pub works_started: bool,
    pub platforms: Vec<(i32, i32, u8)>,
    pub canopy: Vec<(i32, i32)>,
    pub station_build: Option<(i32, i32, i32, i32)>,
    pub station_kind: u8,
    pub sidings: Vec<(i32, i32)>,
    pub parked_wagons: Vec<((i32, i32), u8)>,
    pub tram_sides: Vec<u8>,
    pub bus_stops: Vec<(i32, i32, u8)>,
    pub depot: Option<(i32, i32, i32, i32)>,
    pub electrified: bool,
    pub subway: Option<SubwayLook>,
    pub airport: Option<AirportLook>,
    pub harbour: Option<HarbourLook>,
    /// B79: the islands' jetties.
    pub jetties: Vec<crate::jetty::JettyLook>,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub struct SubwayLook {
    pub line: Vec<(i32, i32)>,
    pub entrances: Vec<(i32, i32, u8)>,
    pub grates: Vec<(i32, i32)>,
    /// 0 hoardings, 1 open cut, 2 deck, 3 entrances, 4 open.
    pub stage: u8,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub struct AirportLook {
    /// 0 grass strip, 1 paved, 2 international.
    pub stage: u8,
    /// The centre line, in take-off order.
    pub runway: Vec<(i32, i32)>,
    /// How many rows of pavement (B58c: two).
    pub width: i32,
    /// Every pavement tile (all rows).
    pub paved: Vec<(i32, i32)>,
    pub taxiway: Vec<(i32, i32)>,
    pub terminal: (i32, i32, i32, i32),
    pub apron: (i32, i32, i32, i32),
    pub hangar: Option<(i32, i32, i32, i32)>,
    pub tower: Option<(i32, i32, u8)>,
    pub windsock: (i32, i32),
    pub access: Vec<(i32, i32)>,
    pub parked: Vec<(i32, i32)>,
    /// B216: the working airport's layout (a field planned before B216 has
    /// none and is drawn the old way).
    pub field: Option<crate::airfield::FieldLook>,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub struct HarbourLook {
    /// The straight quay, in order along the shore.
    pub quay: Vec<(i32, i32)>,
    /// Where the water lies from the quay.
    pub water_dir: (i32, i32),
    /// The piers, each a straight run out into the water.
    pub piers: Vec<Vec<(i32, i32)>>,
    pub moored: Vec<(i32, i32)>,
    /// The fish market shed [x, y, w, h]; (0,0,0,0) for none.
    pub shed: (i32, i32, i32, i32),
    /// Small cranes on the quay.
    pub cranes: Vec<(i32, i32)>,
}

impl Fixtures {
    pub fn is_empty(&self) -> bool {
        self.track.is_empty()
            && self.tram_line.is_empty()
            && self.station.is_none()
            && self.port.is_none()
            && self.transit == Transit::default()
    }
}

/// B192: the pontoon's thickness. The deck is painted tile by tile, and the water
/// tile in front of it is painted later, so a skirt drawn with the deck is lost.
/// This runs after every tile: the two camera-facing edges that open on water get
/// a dark fascia, a waterline and posts with a foam ring, so the marina is a built
/// float sitting in the sea and not a flat sheet laid on it.
pub fn draw_marina_skirt(fb: &mut Framebuffer, cam: &Camera, m: &TileMap, rect: (i32, i32, i32, i32)) {
    let (px, py, pw, ph) = rect;
    let deck = palette::rgb(0xa8, 0x88, 0x5e);
    let post = palette::rgb(0x5a, 0x46, 0x32);
    let fascia = palette::shade(deck, 0.55);
    let drop = 5.0f32;
    let in_marina = |tx: i32, ty: i32| tx >= px && tx < px + pw && ty >= py && ty < py + ph;
    for y in py..py + ph {
        for x in px..px + pw {
            if !m.in_bounds(x, y) || !m.at(x, y).is_water() {
                continue;
            }
            let z = m.at(x, y).min_level() as i32 * height_unit();
            let lift = z + 2;
            for (dx, dy) in [(1i32, 0i32), (0, 1)] {
                if in_marina(x + dx, y + dy) {
                    continue;
                }
                let (a0, a1) = if dx == 1 { ((1.0f32, 0.0f32), (1.0f32, 1.0f32)) } else { ((0.0, 1.0), (1.0, 1.0)) };
                let t0 = cam.project(x as f32 + a0.0, y as f32 + a0.1, lift);
                let t1 = cam.project(x as f32 + a1.0, y as f32 + a1.1, lift);
                let b0 = (t0.0, t0.1 + drop);
                let b1 = (t1.0, t1.1 + drop);
                fb.fill_poly(&[(t0.0, t0.1 + drop - 1.0), (t1.0, t1.1 + drop - 1.0), (b1.0, b1.1 + 2.0), (b0.0, b0.1 + 2.0)], palette::rgb(0x1e, 0x4a, 0x5c));
                fb.fill_poly(&[t0, t1, b1, b0], if dx == 1 { fascia } else { palette::shade(fascia, 0.8) });
                fb.line(t0, t1, palette::shade(deck, 1.15));
                for u in [0.15f32, 0.85] {
                    let c = cam.project(x as f32 + a0.0 + (a1.0 - a0.0) * u, y as f32 + a0.1 + (a1.1 - a0.1) * u, lift);
                    fb.line((c.0, c.1 + 1.0), (c.0, c.1 + drop + 3.0), post);
                    fb.put_blended(c.0 as i32 - 1, (c.1 + drop) as i32 + 3, rgb_foam(), 0.5);
                    fb.put_blended(c.0 as i32 + 1, (c.1 + drop) as i32 + 3, rgb_foam(), 0.4);
                }
            }
        }
    }
}

fn rgb_foam() -> Color {
    palette::rgb(0xf0, 0xf8, 0xfc)
}

/// Draw the static rail/station/port fixtures on a tile, if any (called from the
/// static rebuild, before the buildings are drawn on top).
#[allow(clippy::too_many_arguments)]
pub fn draw_fixture_tile(
    fb: &mut Framebuffer,
    cam: &Camera,
    m: &TileMap,
    x: i32,
    y: i32,
    land_y: i32,
    f: &Fixtures,
    glow: f32,
) {
    let t = m.at(x, y);
    let z = t.min_level() as i32 * height_unit();
    let tr = &f.transit;
    // --- water: the marina pontoon, the harbour piers and its boats ---
    if t.is_water() {
        let in_marina = f.marina.is_some_and(|(px, py, pw, ph)| {
            x >= px && x < px + pw && y >= py && y < py + ph
        });
        if in_marina {
            let deck = palette::rgb(0xa8, 0x88, 0x5e);
            let post = palette::rgb(0x5a, 0x46, 0x32);
            let plank = palette::shade(palette::rgb(0xa8, 0x88, 0x5e), 1.14);
            let lift = z + 2;
            // B66: the pontoon is **one** deck, not a raft of separate tiles.
            // The old 0.12 inset left a quarter-tile of water between every
            // deck tile, so a 4x4 marina drew as a grid of brown diamonds
            // floating on the sea. The deck now fills its tile; only the
            // water-facing edges keep a seam.
            // A 3 % overlap on every side: adjacent decks share their edge with
            // no seam of water between them.
            let e = -0.03;
            let inset = [
                cam.project(x as f32 + e, y as f32 + e, lift),
                cam.project(x as f32 + 1.0 - e, y as f32 + e, lift),
                cam.project(x as f32 + 1.0 - e, y as f32 + 1.0 - e, lift),
                cam.project(x as f32 + e, y as f32 + 1.0 - e, lift),
            ];
            fb.fill_poly(&inset, deck);
            let a = cam.project(x as f32 + 0.02, y as f32 + 0.02, lift);
            let b = cam.project(x as f32 + 0.98, y as f32 + 0.02, lift);
            fb.line(a, b, post);
            // Plank courses along the deck, so it reads as timber.
            for k in 1..4 {
                let v = k as f32 / 4.0;
                let p0 = cam.project(x as f32 + 0.02, y as f32 + v, lift);
                let p1 = cam.project(x as f32 + 0.98, y as f32 + v, lift);
                fb.line(p0, p1, palette::shade(deck, 0.92));
            }
            // A gangway onto the shore: the pontoon has to touch land (the sim
            // will not site one out at sea), and this is the join you see.
            for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if m.in_bounds(nx, ny) && !m.at(nx, ny).is_water() {
                    let (u0, v0) = match (dx, dy) {
                        (1, _) => (0.98, 0.30),
                        (-1, _) => (0.02, 0.70),
                        (_, 1) => (0.30, 0.98),
                        _ => (0.70, 0.02),
                    };
                    let (pu, pv) = if dx != 0 { (u0 + dx as f32 * 0.02, v0) } else { (u0, v0 + dy as f32 * 0.02) };
                    let g0 = cam.project(x as f32 + pu, y as f32 + pv, lift);
                    let g1 = cam.project(x as f32 + pu + dx as f32 * 0.10, y as f32 + pv + dy as f32 * 0.10, lift - 1);
                    fb.line(g0, g1, plank);
                    fb.line((g0.0, g0.1 + 1.0), (g1.0, g1.1 + 1.0), plank);
                }
            }
            if (x + y) % 2 == 0 {
                let (sx, sy) = cam.project(x as f32 + 0.35, y as f32 + 0.85, lift + 1);
                let hull = palette::rgb(0xf4, 0xf2, 0xea);
                let trim = palette::rgb(0x8a, 0x8e, 0x96);
                for i in 0..5 {
                    fb.put_blended(sx as i32 + i, sy as i32, hull, 1.0);
                    fb.put_blended(sx as i32 + i, sy as i32 + 1, if i == 0 || i == 4 { trim } else { hull }, 1.0);
                }
                fb.put_blended(sx as i32 + 2, sy as i32 - 1, trim, 0.8);
            }
            return;
        }
        // The harbour's piers, boats and quay are drawn as a whole in
        // `rebuild_static` (B58c), so nothing of it is per-tile here.
        return;
    }
    if m.morphed(x, y) {
        return;
    }
    let c = cam.corners(x, y, t.corner.map(|v| v as f32));
    let on_track = f.track.contains(&(x, y));
    let on_twin = tr.twin.contains(&(x, y));
    let on_siding = tr.sidings.contains(&(x, y));
    let in_port = f.port.is_some_and(|(px, py, pw, ph)| {
        x >= px && x < px + pw && y >= py && y < py + ph
    });
    let in_yard = f.yard.is_some_and(|(px, py, pw, ph)| {
        x >= px && x < px + pw && y >= py && y < py + ph
    });
    if on_track || on_twin || on_siding {
        let track: &[(i32, i32)] = if on_track {
            &f.track
        } else if on_twin {
            &tr.twin
        } else {
            &tr.sidings
        };
        let cross = (on_track || on_twin) && f.crossings.contains(&(x, y));
        draw_track(fb, cam, m, x, y, f, cross, glow);
        if tr.bend_works.contains(&(x, y)) {
            let has_rails = track_geom(f)
                .segs_for(f, x, y)
                .is_some_and(|segs| segs.iter().any(|sg| sg.locate(x as f32 + 0.5, y as f32 + 0.5).0 < 0.32));
            draw_bend_works(fb, cam, x, y, z, tr.works_started, has_rails, &tr.bend_works);
        }
        if on_siding {
            draw_buffer_stop(fb, cam, x, y, f, z);
        }
        if !cross {
            draw_line_fence(fb, cam, m, x, y, f, track, z);
        }
        if on_track {
            if let Some(&(_, out)) = f.portals.iter().find(|(t, _)| *t == (x, y)) {
                draw_portal(fb, cam, x, y, out, z);
            }
        }
        if cross {
            // B83: a level crossing reads as rail in a road — the crossbuck
            // signs, not the two full-width white bars that made it look like a
            // zebra crossing (that is what the owner's phone shot showed).
            let along_x = track.contains(&(x + 1, y)) || track.contains(&(x - 1, y));
            draw_crossbucks(fb, cam, x, y, along_x, z);
        }
        // The catenary: on the main line, masts and contact wire following the
        // smooth curve (B185); on the second track and the passing loops (B188
        // stage 4, still drawn per tile) a mast every third tile.
        if tr.electrified && on_track {
            if let Some(masts) = track_geom(f).masts.get(&(x, y)) {
                draw_catenary_masts(fb, cam, m, masts);
            }
        } else if tr.electrified && on_twin {
            let list: &[(i32, i32)] = &tr.twin;
            let idx = list.iter().position(|p| *p == (x, y)).unwrap_or(0);
            if idx % 3 == 0 {
                let along_x = list.contains(&(x + 1, y)) || list.contains(&(x - 1, y));
                crate::transit::draw_catenary_tile(fb, cam, m, x, y, list, along_x);
            }
        }
        return;
    }
    // --- B185: smooth curve spillover onto adjacent open ground ---
    let near_curve = !t.is_water()
        && !t.kind.is_lane()
        && !tr.platforms.iter().any(|p| (p.0, p.1) == (x, y))
        && tr.station_build.is_none_or(|zone| x < zone.0 || x >= zone.0 + zone.2 || y < zone.1 || y >= zone.1 + zone.3)
        && track_geom(f).segs_for(f, x, y).is_some();
    if near_curve {
        draw_track(fb, cam, m, x, y, f, false, glow);
        if tr.bend_works.contains(&(x, y)) {
            draw_bend_works(fb, cam, x, y, z, tr.works_started, true, &tr.bend_works);
        }
        if tr.electrified {
            if let Some(masts) = track_geom(f).masts.get(&(x, y)) {
                draw_catenary_masts(fb, cam, m, masts);
            }
        }
        return;
    }
    // --- B185: the crews' site on open ground (the new bend's bed) ---
    if tr.bend_works.contains(&(x, y)) {
        draw_bend_works(fb, cam, x, y, z, tr.works_started, false, &tr.bend_works);
        return;
    }
    // --- the station: platforms, canopy and the booking hall ---
    if let Some(&(_, _, side)) = tr.platforms.iter().find(|p| (p.0, p.1) == (x, y)) {
        let canopy = tr.canopy.contains(&(x, y));
        crate::transit::draw_platform_tile(fb, cam, m, x, y, side, canopy, glow);
        if canopy {
            // The roof goes up after the platform's own furniture, and both are
            // on this tile, so the painter order is right (B58: the first pass
            // drew the columns and never the roof).
            crate::transit::draw_canopy_tile(fb, cam, m, x, y, side, glow);
            crate::transit::draw_platform_furniture(fb, cam, m, x, y, side);
        }
        return;
    }
    if let Some(zone) = tr.station_build {
        if x >= zone.0 && x < zone.0 + zone.2 && y >= zone.1 && y < zone.1 + zone.3 {
            // Per tile, so each tile's own ground is painted before its walls
            // (one-pass drawing let the ground of the next tile erase them).
            // The roof sits at a constant height, so a flat site gives one
            // continuous roof.
            crate::transit::draw_station_tile(fb, cam, m, x, y, zone, tr.station_kind, glow);
            return;
        }
    }
    // --- the airfield is drawn as a whole (surfaces, then its buildings) in
    // `rebuild_static`: a runway made of per-tile quads gets a green seam
    // between every tile, and a terminal made of per-tile boxes is a field of
    // slabs (B58c).
    // --- the subway works ---
    if let Some(sub) = &tr.subway {
        if let Some(i) = sub.line.iter().position(|p| *p == (x, y)) {
            let along_x = sub.line.windows(2).any(|w| w[0].1 == w[1].1);
            let entrance = sub.entrances.iter().any(|(ex, ey, _)| (*ex, *ey) == (x, y));
            let grate = sub.grates.contains(&(x, y));
            let _ = i;
            crate::transit::draw_subway_tile(fb, cam, m, x, y, along_x, sub.stage, false, grate, glow);
            return;
        }
        if let Some(&(_, _, side)) = sub.entrances.iter().find(|(ex, ey, _)| (*ex, *ey) == (x, y)) {
            let _ = side;
            crate::transit::draw_subway_tile(fb, cam, m, x, y, false, sub.stage, true, false, glow);
            return;
        }
        if sub.grates.contains(&(x, y)) {
            crate::transit::draw_subway_tile(fb, cam, m, x, y, false, sub.stage.max(3), false, true, glow);
            return;
        }
    }
    // --- the bus and tram stops: the shelter stands on the pavement tile ---
    let side_vec = |s: u8| -> (i32, i32) {
        match s {
            0 => (1, 0),
            1 => (-1, 0),
            2 => (0, 1),
            _ => (0, -1),
        }
    };
    if let Some(&(bx, by, side)) = tr
        .bus_stops
        .iter()
        .find(|&&(sx, sy, side)| (sx + side_vec(side).0, sy + side_vec(side).1) == (x, y))
    {
        let _ = (bx, by);
        crate::transit::draw_bus_stop_tile(fb, cam, m, x, y, side, true, glow);
        return;
    }
    let mut tram_shelter = None;
    for (i, &(sx, sy)) in f.tram_stops.iter().enumerate() {
        let s = tr.tram_sides.get(i).copied().unwrap_or(0);
        let (dx, dy) = side_vec(s);
        if (sx + dx, sy + dy) == (x, y) {
            tram_shelter = Some(s);
            break;
        }
    }
    if let Some(side) = tram_shelter {
        crate::transit::draw_shelter_tile(fb, cam, m, x, y, side, glow);
        return;
    }
    // --- the bus depot: a shed and a parked bus on an apron ---
    if let Some((dx, dy, dw, dh)) = tr.depot {
        if x >= dx && x < dx + dw && y >= dy && y < dy + dh {
            let cut = (dx..dx + dw).any(|sx| {
                let sz = crate::iso::level_px(m.at(sx, dy).min_level() as f32);
                cam.project(sx as f32 + 0.5, dy as f32 + 0.5, sz).1 < (land_y + 20) as f32
            });
            if cut {
                return;
            }
            let gravel = palette::rgb(0x7a, 0x74, 0x6a);
            fb.fill_poly(&c, gravel);
            // The shed on the back row, the buses in front.
            if y == dy && x + 1 < dx + dw {
                crate::transit::draw_depot_shed(fb, cam, m, x, y);
            } else if y == dy + 1 && x == dx + 1 {
                crate::transit::draw_parked_bus(fb, cam, m, x, y);
            }
            return;
        }
    }
    if in_port {
        let quay = palette::rgb(0x8a, 0x86, 0x80);
        fb.fill_poly(&c, quay);
        return;
    }
    if let Some(i) = tr.parked_wagons.iter().position(|(p, _)| *p == (x, y)) {
        crate::transit::draw_parked_wagon(fb, cam, m, x, y, tr.parked_wagons[i].1);
        return;
    }
    // --- the tram rails in the avenue and a kerb at each stop ---
    let on_tram = f.tram_line.contains(&(x, y));
    if on_tram {
        let along_x = f.tram_line.contains(&(x + 1, y)) || f.tram_line.contains(&(x - 1, y));
        let steel = palette::rgb(0xb4, 0xb0, 0xa6);
        // B202: a double track, one for each way (the trams keep to their own,
        // `sim::rail::TRAM_TRACK` either side of the centre), four rails.
        for v in [0.26f32, 0.40, 0.60, 0.74] {
            let (a, b) = if along_x {
                (cam.project(x as f32, y as f32 + v, z + 1), cam.project(x as f32 + 1.0, y as f32 + v, z + 1))
            } else {
                (cam.project(x as f32 + v, y as f32, z + 1), cam.project(x as f32 + v, y as f32 + 1.0, z + 1))
            };
            fb.line(a, b, steel);
        }
        if f.tram_stops.contains(&(x, y)) {
            let kerb = palette::rgb(0xd0, 0xcc, 0xc0);
            // B202: the island stands clear of the near track's tram body.
            let (ka, kb) = if along_x {
                ((0.15, 0.03), (0.85, 0.16))
            } else {
                ((0.03, 0.15), (0.16, 0.85))
            };
            let top = [
                cam.project(x as f32 + ka.0, y as f32 + ka.1, z + 2),
                cam.project(x as f32 + kb.0, y as f32 + ka.1, z + 2),
                cam.project(x as f32 + kb.0, y as f32 + kb.1, z + 2),
                cam.project(x as f32 + ka.0, y as f32 + kb.1, z + 2),
            ];
            fb.fill_poly(&top, kerb);
            let pole = if along_x {
                cam.project(x as f32 + 0.5, y as f32 + 0.09, z + 2)
            } else {
                cam.project(x as f32 + 0.09, y as f32 + 0.5, z + 2)
            };
            fb.line(pole, (pole.0, pole.1 - 12.0), palette::rgb(0x3a, 0x3e, 0x44));
            fb.put_blended(pole.0 as i32, pole.1 as i32 - 13, palette::rgb(0xe0, 0x5a, 0x3a), 1.0);
        }
    }
    if in_yard {
        let gravel = palette::rgb(0x7a, 0x74, 0x6a);
        fb.fill_poly(&c, gravel);
        return;
    }
}

/// The track itself on a tile, embedded in asphalt at a level crossing.
/// B98: a tunnel portal. The line runs into a rock cutting: a stone face across
/// the track at the tile's centre, a dark arch in it, and the hill behind it
/// (grass on top, sloping down to the ground at the tile's outer edge). Trains
/// are swallowed by the face (`sim::rail::Mover::hidden_units`).
fn draw_portal(fb: &mut Framebuffer, cam: &Camera, x: i32, y: i32, out: (i32, i32), z: i32) {
    let (ox, oy) = (out.0 as f32, out.1 as f32);
    // Across the track.
    let (px, py) = (-oy, ox);
    let c = (x as f32 + 0.5, y as f32 + 0.5);
    let at = |along: f32, across: f32, h: f32| cam.project(c.0 + ox * along + px * across, c.1 + oy * along + py * across, z + h as i32);
    const H: f32 = 22.0;
    let stone = palette::rgb(0x8c, 0x86, 0x7a);
    let stone_dark = palette::shade(stone, 0.78);
    let grass = palette::rgb(0x5c, 0x7a, 0x44);
    let grass_dark = palette::shade(grass, 0.82);
    let earth = palette::rgb(0x6e, 0x5e, 0x48);
    // The hill: two sloping flanks and the top, from the face back to the edge.
    fb.fill_poly(&[at(0.0, -0.5, 0.0), at(0.0, -0.5, H - 6.0), at(0.5, -0.5, 3.0), at(0.5, -0.5, 0.0)], earth);
    fb.fill_poly(&[at(0.0, 0.5, 0.0), at(0.0, 0.5, H - 6.0), at(0.5, 0.5, 3.0), at(0.5, 0.5, 0.0)], earth);
    fb.fill_poly(&[at(0.0, -0.5, H - 6.0), at(0.0, 0.5, H - 6.0), at(0.5, 0.5, 3.0), at(0.5, -0.5, 3.0)], grass_dark);
    fb.fill_poly(&[at(0.0, -0.5, H - 6.0), at(0.0, 0.5, H - 6.0), at(0.25, 0.5, H - 4.0), at(0.25, -0.5, H - 4.0)], grass);
    // The face: dressed stone across the track, with a coping.
    fb.fill_poly(&[at(0.0, -0.5, 0.0), at(0.0, 0.5, 0.0), at(0.0, 0.5, H - 6.0), at(0.0, -0.5, H - 6.0)], stone);
    fb.line(at(0.0, -0.5, H - 6.0), at(0.0, 0.5, H - 6.0), palette::shade(stone, 1.18));
    fb.line(at(0.0, -0.5, H - 8.0), at(0.0, 0.5, H - 8.0), stone_dark);
    // The arch: a dark opening the width of the track, a round head.
    let dark = palette::rgb(0x12, 0x10, 0x14);
    let (w, h) = (0.26f32, 12.0f32);
    let mut arch: Vec<(f32, f32)> = vec![at(-0.001, -w, 0.0), at(-0.001, w, 0.0)];
    for i in 0..=6 {
        let a = std::f32::consts::PI * i as f32 / 6.0;
        arch.push(at(-0.001, w * a.cos(), h - 4.0 + 4.0 * a.sin()));
    }
    fb.fill_poly(&arch, dark);
    // The voussoirs: a lighter ring round the opening.
    for i in 0..=6 {
        let a = std::f32::consts::PI * i as f32 / 6.0;
        let (p, q) = (at(-0.001, (w + 0.05) * a.cos(), h - 4.0 + (4.0 + 1.6) * a.sin()), at(-0.001, w * a.cos(), h - 4.0 + 4.0 * a.sin()));
        fb.line(p, q, palette::shade(stone, 1.12));
    }
    // The rails run in under the arch.
    for s in [-0.12f32, 0.12] {
        fb.line(at(0.0, s, 0.0), at(0.0, s, 3.0), palette::rgb(0x40, 0x3c, 0x38));
    }
}

/// The four ways out of a tile: +x, -x, +y, -y.
const ARMS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

// B199 r2: the tools' tag pass. While `set_track_tag(true)` is in force, every
// pixel the drawn bed paints carries an alpha tag (`TAG_RAIL`, `TAG_RAIL_STEEL`
// for the rail heads), so a harness can measure against the pixels a frame
// really rasterised instead of against the path model. Off by default: the
// product render's pixels keep plain opaque colours.
use std::sync::atomic::{AtomicBool, Ordering};
static TRACK_TAG: AtomicBool = AtomicBool::new(false);

/// Tag the drawn track's pixels while it draws (a debug facility for the B199
/// pixel measurement in the shot tools). Call again with `false` to stop.
pub fn set_track_tag(on: bool) {
    TRACK_TAG.store(on, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn track_tag_on() -> bool {
    TRACK_TAG.load(Ordering::Relaxed)
}

#[inline]
fn rail_tagged(c: Color, tag: u8) -> Color {
    if TRACK_TAG.load(Ordering::Relaxed) {
        (c & 0x00FF_FFFF) | ((tag as Color) << 24)
    } else {
        c
    }
}

/// Where a path leaves the tile, in tile space (the middle of that edge).
fn edge_mid(arm: usize) -> (f32, f32) {
    match arm {
        0 => (1.0, 0.5),
        1 => (0.0, 0.5),
        2 => (0.5, 1.0),
        _ => (0.5, 0.0),
    }
}

/// One piece of track through a tile: a straight between opposite edges or a
/// quarter-circle between two perpendicular ones.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    a: usize,
    b: usize,
}

impl Piece {
    fn straight(&self) -> bool {
        (self.a ^ 1) == self.b
    }
    /// Distance from `(u, v)` to the piece's centre line, and how far along it
    /// the nearest point is, both in tile units.
    fn locate(&self, u: f32, v: f32) -> (f32, f32) {
        if self.straight() {
            if self.a < 2 { ((v - 0.5).abs(), u) } else { ((u - 0.5).abs(), v) }
        } else {
            // The corner the two edges share.
            let cx = if self.a == 0 || self.b == 0 { 1.0 } else { 0.0 };
            let cy = if self.a == 2 || self.b == 2 { 1.0 } else { 0.0 };
            let (dx, dy) = (u - cx, v - cy);
            let r = (dx * dx + dy * dy).sqrt();
            ((r - 0.5).abs(), dy.atan2(dx) * 0.5)
        }
    }
}

/// B185: one straight bit of the smooth centre line, in tile space, and the
/// true distance along the line at its start.
#[derive(Clone, Copy, Debug)]
struct Seg {
    a: (f32, f32),
    b: (f32, f32),
    s0: f32,
    cap_start: bool,
    cap_end: bool,
}

impl Seg {
    /// Distance from `(px, py)` to the bit, and how far along the line the
    /// nearest point is.
    fn locate(&self, px: f32, py: f32) -> (f32, f32) {
        let (dx, dy) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        let l2 = (dx * dx + dy * dy).max(1e-9);
        let raw_t = ((px - self.a.0) * dx + (py - self.a.1) * dy) / l2;
        if (self.cap_start && raw_t < 0.0) || (self.cap_end && raw_t > 1.0) {
            return (f32::MAX, 0.0);
        }
        let t = raw_t.clamp(0.0, 1.0);
        let (qx, qy) = (self.a.0 + dx * t, self.a.1 + dy * t);
        (((px - qx).powi(2) + (py - qy).powi(2)).sqrt(), self.s0 + t * l2.sqrt())
    }
}

/// One overhead catenary mast along the smoothed line and its wire span to
/// the next mast.
#[derive(Clone, Debug)]
struct CatenaryMast {
    pos: (f32, f32),
    base: (f32, f32),
    spans: Vec<Vec<(f32, f32)>>,
}

/// The smooth centre line of the main line and of the second track, cut into
/// the tiles it passes (a tile keeps every bit within the bed's reach).
#[derive(Default)]
struct TrackGeom {
    key: u64,
    main: std::collections::HashMap<(i32, i32), std::sync::Arc<Vec<Seg>>>,
    twin: std::collections::HashMap<(i32, i32), std::sync::Arc<Vec<Seg>>>,
    masts: std::collections::HashMap<(i32, i32), Vec<CatenaryMast>>,
}

impl TrackGeom {
    fn segs_for(&self, f: &Fixtures, x: i32, y: i32) -> Option<std::sync::Arc<Vec<Seg>>> {
        if f.track.contains(&(x, y)) {
            self.main.get(&(x, y)).cloned()
        } else if f.transit.twin.contains(&(x, y)) {
            self.twin.get(&(x, y)).cloned()
        } else if !f.transit.sidings.contains(&(x, y)) {
            self.main.get(&(x, y)).or_else(|| self.twin.get(&(x, y))).cloned()
        } else {
            None
        }
    }
}

fn cut_line(list: &[(i32, i32)]) -> std::collections::HashMap<(i32, i32), std::sync::Arc<Vec<Seg>>> {
    use std::collections::HashMap;
    let mut out: HashMap<(i32, i32), Vec<Seg>> = HashMap::new();
    if list.len() < 2 {
        return HashMap::new();
    }
    let curve = map::railcurve::Curve::new(list);
    const REACH: f32 = 0.50;
    let mut push_seg = |seg: Seg| {
        let (a, b) = (seg.a, seg.b);
        let (x0, x1) = ((a.0.min(b.0) - REACH).floor() as i32, (a.0.max(b.0) + REACH).floor() as i32);
        let (y0, y1) = ((a.1.min(b.1) - REACH).floor() as i32, (a.1.max(b.1) + REACH).floor() as i32);
        for ty in y0..=y1 {
            for tx in x0..=x1 {
                out.entry((tx, ty)).or_default().push(seg);
            }
        }
    };
    let n = curve.pts.len();
    if n >= 2 {
        let unit = |p: (f32, f32), q: (f32, f32)| {
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let l = dx.hypot(dy).max(1e-6);
            (dx / l, dy / l)
        };
        let d0 = unit(curve.pts[0], curve.pts[1]);
        let p0 = (curve.pts[0].0 - d0.0 * 0.5, curve.pts[0].1 - d0.1 * 0.5);
        push_seg(Seg { a: p0, b: curve.pts[0], s0: -0.5, cap_start: true, cap_end: false });
        for i in 0..n - 1 {
            push_seg(Seg {
                a: curve.pts[i],
                b: curve.pts[i + 1],
                s0: curve.cum[i],
                cap_start: false,
                cap_end: false,
            });
        }
        let d1 = unit(curve.pts[n - 2], curve.pts[n - 1]);
        let p1 = (curve.pts[n - 1].0 + d1.0 * 0.5, curve.pts[n - 1].1 + d1.1 * 0.5);
        push_seg(Seg { a: curve.pts[n - 1], b: p1, s0: curve.len(), cap_start: false, cap_end: true });
    }
    out.into_iter().map(|(k, v)| (k, std::sync::Arc::new(v))).collect()
}

fn build_masts(f: &Fixtures) -> std::collections::HashMap<(i32, i32), Vec<CatenaryMast>> {
    use std::collections::HashMap;
    let mut out: HashMap<(i32, i32), Vec<CatenaryMast>> = HashMap::new();
    if !f.transit.electrified || f.track.len() < 2 {
        return out;
    }
    let curve = map::railcurve::Curve::new(&f.track);
    let step = (3.0 / map::railcurve::H).round() as usize;
    // On a bend the masts close up (a polygon of short spans, as real lines
    // are strung): a quarter of the straight spacing where the heading turns.
    let turning = |i: usize| -> bool {
        let n = curve.pts.len();
        let (a, b) = (curve.pts[i.saturating_sub(6)], curve.pts[i]);
        let c = curve.pts[(i + 6).min(n - 1)];
        let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
        let (lu, lv) = (u.0.hypot(u.1).max(1e-5), v.0.hypot(v.1).max(1e-5));
        (u.0 * v.0 + u.1 * v.1) / (lu * lv) < 0.9995
    };
    let mut list: Vec<(usize, (f32, f32), (f32, f32))> = Vec::new();
    let mut i = 0usize;
    while i < curve.pts.len() {
        let pos = curve.pts[i];
        let tile = (pos.0.floor() as i32, pos.1.floor() as i32);
        let skip = f.crossings.contains(&tile)
            || f.transit.platforms.iter().any(|p| (p.0, p.1) == tile);
        if !skip {
            let a = curve.pts[i.saturating_sub(2)];
            let b = curve.pts[(i + 2).min(curve.pts.len() - 1)];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt().max(1e-5);
            let (tx, ty) = (dx / len, dy / len);
            let mut n = (-ty, tx);
            if n.0 + n.1 > 0.0 {
                n = (-n.0, -n.1);
            }
            let base = (pos.0 + n.0 * 0.48, pos.1 + n.1 * 0.48);
            list.push((i, pos, base));
        }
        // Look ahead: a bend starting inside the straight step pulls the next
        // mast in to the short spacing.
        let short = (1.25 / map::railcurve::H).round() as usize;
        let mut nxt = i + step;
        if (i + 1..=(i + step).min(curve.pts.len() - 1)).any(turning) {
            nxt = i + short;
        }
        i = nxt.max(i + 1);
    }
    let mut spans_for: Vec<Vec<Vec<(f32, f32)>>> = vec![Vec::new(); list.len()];
    let order_key = |p: (f32, f32)| {
        let (tx, ty) = (p.0.floor() as i32, p.1.floor() as i32);
        (tx + ty, ty, tx)
    };
    for k in 0..list.len().saturating_sub(1) {
        let (i0, p0, _) = list[k];
        let (i1, p1, _) = list[k + 1];
        if i1 - i0 <= step * 2 {
            // Every second curve point (a quarter tile): the wire is the
            // track's own line raised, so it never leaves it.
            let mut span: Vec<(f32, f32)> = (i0..=i1).step_by(2).map(|idx| curve.pts[idx]).collect();
            if (i1 - i0) % 2 == 1 {
                span.push(curve.pts[i1]);
            }
            // Attach to whichever mast is visited later in painter order so
            // subsequent terrain tiles never overwrite the wire.
            let owner = if order_key(p1) >= order_key(p0) { k + 1 } else { k };
            spans_for[owner].push(span);
        }
    }
    for (k, &(_, pos, base)) in list.iter().enumerate() {
        let tile = (pos.0.floor() as i32, pos.1.floor() as i32);
        let spans = std::mem::take(&mut spans_for[k]);
        out.entry(tile).or_default().push(CatenaryMast { pos, base, spans });
    }
    out
}

fn draw_catenary_masts(fb: &mut Framebuffer, cam: &Camera, m: &TileMap, masts: &[CatenaryMast]) {
    let mast_col = palette::rgb(0x5a, 0x5e, 0x64);
    let ins_col = palette::rgb(0x3a, 0x3e, 0x44);
    let wire = palette::rgb(0x2e, 0x32, 0x38);
    let msg = palette::shade(wire, 1.3);
    let z_at = |px: f32, py: f32| {
        let (tx, ty) = ((px.floor() as i32).clamp(0, m.w - 1), (py.floor() as i32).clamp(0, m.h - 1));
        m.at(tx, ty).min_level() as i32 * height_unit()
    };
    for mast in masts {
        let zb = z_at(mast.base.0, mast.base.1);
        let zp = z_at(mast.pos.0, mast.pos.1);
        let base = cam.project(mast.base.0, mast.base.1, zb);
        let top = (base.0, base.1 - 24.0);
        fb.line(base, top, mast_col);
        let over = cam.project(mast.pos.0, mast.pos.1, zp + 24);
        fb.line(top, over, mast_col);
        fb.put(over.0 as i32, over.1 as i32 + 1, ins_col);
        for span in &mast.spans {
            if span.len() < 2 {
                continue;
            }
            let n = (span.len() - 1) as f32;
            for w in 0..span.len() - 1 {
                let u0 = w as f32 / n;
                let u1 = (w + 1) as f32 / n;
                let (p0, p1) = (span[w], span[w + 1]);
                let (z0, z1) = (z_at(p0.0, p0.1), z_at(p1.0, p1.1));
                let s0 = cam.project(p0.0, p0.1, z0 + 24);
                let s1 = cam.project(p1.0, p1.1, z1 + 24);
                // The sag scales with the span (a 3-tile span 2 px, a short one less).
                let amp = 2.0 * (n * 2.0 * map::railcurve::H / 3.0).powi(2).min(1.0);
                let sag0 = 4.0 * u0 * (1.0 - u0) * amp;
                let sag1 = 4.0 * u1 * (1.0 - u1) * amp;
                fb.line((s0.0, s0.1 + sag0), (s1.0, s1.1 + sag1), wire);
                fb.line((s0.0, s0.1 - 3.0 + sag0 * 0.4), (s1.0, s1.1 - 3.0 + sag1 * 0.4), msg);
            }
        }
    }
}

fn geom_key(f: &Fixtures) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    f.track.hash(&mut h);
    f.transit.twin.hash(&mut h);
    f.transit.electrified.hash(&mut h);
    f.crossings.hash(&mut h);
    h.finish()
}

fn track_geom(f: &Fixtures) -> std::sync::Arc<TrackGeom> {
    use std::sync::{Arc, Mutex};
    static CACHE: Mutex<Option<Arc<TrackGeom>>> = Mutex::new(None);
    let key = geom_key(f);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = g.as_ref() {
        if c.key == key {
            return c.clone();
        }
    }
    let built = Arc::new(TrackGeom {
        key,
        main: cut_line(&f.track),
        twin: cut_line(&f.transit.twin),
        masts: build_masts(f),
    });
    *g = Some(built.clone());
    built
}

/// B159: which pieces of track this tile carries. Neighbours in the same list
/// join; a siding that starts beside the line (or beside the next siding) turns
/// out of it as a turnout, so the yard reads as connected, not as a bare strip.
fn track_pieces(f: &Fixtures, x: i32, y: i32) -> Vec<Piece> {
    let tr = &f.transit;
    let lists: [&[(i32, i32)]; 3] = [&f.track, &tr.twin, &tr.sidings];
    let list = lists.iter().copied().find(|l| l.contains(&(x, y))).unwrap_or(&f.track);
    let has = |l: &[(i32, i32)], d: (i32, i32)| l.contains(&(x + d.0, y + d.1));
    // B188 stage 4: a yard's roads lie side by side, a tile apart, so a siding
    // joins only the tiles laid before and after it on its own road.
    let n: Vec<bool> = if std::ptr::eq(list, tr.sidings.as_slice()) {
        siding_arms(list, x, y).to_vec()
    } else {
        ARMS.iter().map(|&d| has(list, d)).collect()
    };
    let mut out = Vec::new();
    let xs = n[0] || n[1];
    let ys = n[2] || n[3];
    if xs && ys {
        // A bend of the line: the two arms it uses.
        let a = if n[0] { 0 } else { 1 };
        let b = if n[2] { 2 } else { 3 };
        out.push(Piece { a, b });
    } else if xs {
        out.push(Piece { a: 0, b: 1 });
    } else if ys {
        out.push(Piece { a: 2, b: 3 });
    } else {
        out.push(Piece { a: 0, b: 1 });
    }
    // A siding's first tile turns out of the track beside it. B188 stage 4:
    // and so does each end of the second track (a loop's crossovers).
    let twin = std::ptr::eq(list, tr.twin.as_slice());
    if std::ptr::eq(list, tr.sidings.as_slice()) || twin {
        let on_line = |p: (i32, i32)| {
            f.track.contains(&p) || (!twin && (tr.twin.contains(&p) || tr.sidings.contains(&p)))
        };
        for (i, &d) in ARMS.iter().enumerate() {
            let along = if xs { [0usize, 1] } else { [2, 3] };
            if along.contains(&i) {
                continue;
            }
            // B188 stage 4: a siding starts at the first tile of its run in the
            // list (they are laid from the junction outward), whichever way
            // the line runs; the second track turns out at both ends.
            let first = twin || {
                let k = list.iter().position(|&p| p == (x, y)).unwrap_or(0);
                k == 0 || (list[k - 1].0 - x).abs() + (list[k - 1].1 - y).abs() != 1
            };
            if first && on_line((x + d.0, y + d.1)) && (n[along[0]] ^ n[along[1]]) {
                // A start (one along-neighbour only): curve to the beside track.
                let fwd = if n[along[0]] { along[0] } else { along[1] };
                out.clear();
                out.push(Piece { a: fwd, b: i });
                break;
            }
        }
    }
    out
}

/// B159: a buffer stop where a siding ends: a sleeper-built block across the
/// track with a red stop board.
fn draw_buffer_stop(fb: &mut Framebuffer, cam: &Camera, x: i32, y: i32, f: &Fixtures, z: i32) {
    let sid = &f.transit.sidings;
    let n: Vec<bool> = siding_arms(sid, x, y).to_vec();
    let along = if n[0] || n[1] { [0usize, 1] } else { [2, 3] };
    // Exactly one along-neighbour and no turnout: the other edge is the end.
    if n[along[0]] == n[along[1]] || !(n[along[0]] ^ n[along[1]]) {
        return;
    }
    if pieces_are_turnout(f, x, y) {
        return;
    }
    let end = if n[along[0]] { along[1] } else { along[0] };
    let (u, v) = edge_mid(end);
    let (u, v) = (0.5 + (u - 0.5) * 0.86, 0.5 + (v - 0.5) * 0.86);
    let p = cam.project(x as f32 + u, y as f32 + v, z);
    let (px, py) = (p.0 as i32, p.1 as i32);
    fb.fill_rect(px - 4, py - 3, 9, 3, palette::rgb(0x4a, 0x3c, 0x30));
    fb.fill_rect(px - 4, py - 3, 9, 1, palette::rgb(0x6a, 0x58, 0x46));
    fb.fill_rect(px - 1, py - 8, 3, 5, palette::rgb(0xb8, 0x2a, 0x28));
    fb.fill_rect(px - 1, py - 8, 3, 1, palette::rgb(0xf0, 0xe8, 0xe0));
}

/// B188 stage 4: which arms of a siding tile join its own road: the tiles
/// just before and after it in the list (each road is laid in order, from the
/// junction outward), when they touch it.
fn siding_arms(sid: &[(i32, i32)], x: i32, y: i32) -> [bool; 4] {
    let mut n = [false; 4];
    let Some(k) = sid.iter().position(|&p| p == (x, y)) else { return n };
    for q in [k.checked_sub(1).and_then(|j| sid.get(j)), sid.get(k + 1)].into_iter().flatten() {
        for (i, &(dx, dy)) in ARMS.iter().enumerate() {
            if (x + dx, y + dy) == *q {
                n[i] = true;
            }
        }
    }
    n
}

fn pieces_are_turnout(f: &Fixtures, x: i32, y: i32) -> bool {
    track_pieces(f, x, y).iter().any(|p| !p.straight())
}

/// B159: in a town (a pavement or a street beside the line) the railway is
/// fenced: a low timber fence a little off the bed on the town side.
fn draw_line_fence(fb: &mut Framebuffer, cam: &Camera, m: &TileMap, x: i32, y: i32, f: &Fixtures, track: &[(i32, i32)], z: i32) {
    let xs = track.contains(&(x + 1, y)) || track.contains(&(x - 1, y));
    let ys = track.contains(&(x, y + 1)) || track.contains(&(x, y - 1));
    if xs == ys {
        return; // bends keep no fence
    }
    // B185: only fence dead-straight stretches (±3 tiles along the line) so a
    // wide curve approaching a bend never crosses a fence.
    let straight3 = if xs {
        (-3..=3).all(|k| track.contains(&(x + k, y)))
            && (-2..=2).all(|k| !track.contains(&(x + k, y - 1)) && !track.contains(&(x + k, y + 1)))
    } else {
        (-3..=3).all(|k| track.contains(&(x, y + k)))
            && (-2..=2).all(|k| !track.contains(&(x - 1, y + k)) && !track.contains(&(x + 1, y + k)))
    };
    if !straight3 {
        return;
    }
    let segs = track_geom(f).segs_for(f, x, y);
    let perp: [(i32, i32); 2] = if xs { [(0, 1), (0, -1)] } else { [(1, 0), (-1, 0)] };
    for (dx, dy) in perp {
        let (nx, ny) = (x + dx, y + dy);
        if !m.in_bounds(nx, ny) || track.contains(&(nx, ny)) {
            continue;
        }
        let k = m.at(nx, ny).kind;
        let town = matches!(k, map::Kind::Sidewalk | map::Kind::Paved | map::Kind::Road)
            || map::WearStage::of(m.wear(nx, ny)) >= map::WearStage::Footpath;
        if !town {
            continue;
        }
        let tile_pt = |along: f32, off: f32| {
            let (u, v) = if xs { (along, 0.5 + off * dy as f32) } else { (0.5 + off * dx as f32, along) };
            (x as f32 + u, y as f32 + v)
        };
        if let Some(segs) = &segs {
            let clear = [0.05f32, 0.5, 0.95].iter().all(|&a| {
                let (px, py) = tile_pt(a, 0.44);
                segs.iter().map(|sg| sg.locate(px, py).0).fold(f32::MAX, f32::min) >= 0.40
            });
            if !clear {
                continue;
            }
        }
        let at = |along: f32, off: f32| {
            let (px, py) = tile_pt(along, off);
            cam.project(px, py, z)
        };
        let col = palette::rgb(0x6e, 0x66, 0x5a);
        let (a, b) = (at(0.0, 0.44), at(1.0, 0.44));
        fb.line((a.0, a.1 - 4.0), (b.0, b.1 - 4.0), col);
        for t in [0.1f32, 0.5, 0.9] {
            let p = at(t, 0.44);
            fb.line(p, (p.0, p.1 - 6.0), palette::shade(col, 0.8));
        }
    }
}

/// B185: track works on a tile of the bend being rebuilt: red-and-white
/// barriers round the site, cones, and on open ground a strip of bare earth
/// (the new bed). Once the crews are at work a yellow excavator stands on the
/// middle of the site.
fn draw_bend_works(fb: &mut Framebuffer, cam: &Camera, x: i32, y: i32, z: i32, started: bool, on_track: bool, site: &[(i32, i32)]) {
    let earth = palette::rgb(0x8a, 0x6e, 0x4c);
    let earth_dk = palette::rgb(0x70, 0x58, 0x3c);
    let (red, white) = (palette::rgb(0xc8, 0x3a, 0x2c), palette::rgb(0xee, 0xea, 0xe0));
    let sh = ((x * 7 + y * 13) & 3) as f32 * 0.02;
    if !on_track {
        let q = [
            cam.project(x as f32 + 0.12, y as f32 + 0.12, z),
            cam.project(x as f32 + 0.88, y as f32 + 0.12, z),
            cam.project(x as f32 + 0.88, y as f32 + 0.88, z),
            cam.project(x as f32 + 0.12, y as f32 + 0.88, z),
        ];
        fb.fill_poly(&q, if started { earth } else { earth_dk });
        let a = cam.project(x as f32 + 0.3, y as f32 + 0.5 + sh, z);
        let b = cam.project(x as f32 + 0.7, y as f32 + 0.5 - sh, z);
        fb.line(a, b, earth_dk);
    }
    // Barriers along the open edges of the site.
    for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
        if site.contains(&(x + dx, y + dy)) {
            continue;
        }
        let (ex, ey) = (0.5 + dx as f32 * 0.46, 0.5 + dy as f32 * 0.46);
        let (px, py) = if dx != 0 { (0.0, 0.34) } else { (0.34, 0.0) };
        let a = cam.project(x as f32 + ex - px, y as f32 + ey - py, z);
        let b = cam.project(x as f32 + ex + px, y as f32 + ey + py, z);
        fb.line((a.0, a.1 - 4.0), (b.0, b.1 - 4.0), white);
        fb.line((a.0, a.1 - 3.0), (b.0, b.1 - 3.0), red);
        fb.line(a, (a.0, a.1 - 5.0), palette::shade(red, 0.8));
        fb.line(b, (b.0, b.1 - 5.0), palette::shade(red, 0.8));
    }
    // The excavator, on the middle tile of the site.
    let mid = site[site.len() / 2];
    if started && mid == (x, y) {
        let c = cam.project(x as f32 + 0.5, y as f32 + 0.5, z);
        let (cx, cy) = (c.0 as i32, c.1 as i32);
        let yellow = palette::rgb(0xe8, 0xb4, 0x20);
        fb.fill_rect(cx - 7, cy - 4, 14, 3, palette::rgb(0x30, 0x30, 0x34));
        fb.fill_rect(cx - 5, cy - 11, 9, 7, yellow);
        fb.fill_rect(cx - 4, cy - 10, 4, 3, palette::rgb(0x9a, 0xc4, 0xd8));
        fb.line((cx as f32 + 3.0, cy as f32 - 9.0), (cx as f32 + 11.0, cy as f32 - 14.0), yellow);
        fb.line((cx as f32 + 11.0, cy as f32 - 14.0), (cx as f32 + 13.0, cy as f32 - 7.0), yellow);
    }
    // Cones at the corners of the tile.
    if (x + y) % 2 == 0 {
        let c = cam.project(x as f32 + 0.2, y as f32 + 0.8, z);
        fb.fill_rect(c.0 as i32, c.1 as i32 - 3, 2, 3, palette::rgb(0xf0, 0x7a, 0x1c));
    }
}

fn draw_track(
    fb: &mut Framebuffer,
    cam: &Camera,
    m: &TileMap,
    x: i32,
    y: i32,
    f: &Fixtures,
    crossing: bool,
    glow: f32,
) {
    let c = cam.corners(x, y, m.at(x, y).corner.map(|v| v as f32));
    let salt = ((x as u32) << 8) ^ (y as u32);
    let pieces = track_pieces(f, x, y);
    // B185: the main line and the second track follow the smooth curve.
    let curve_segs = track_geom(f).segs_for(f, x, y);
    // After dark the rail heads catch the lamps of a platform or a crossing: a
    // lit sheen along the steel there (emissive, so the night tint keeps it).
    let lamp_lit = glow > 0.35
        && (f.transit.platforms.iter().any(|p| (p.0 - x).abs() <= 2 && (p.1 - y).abs() <= 2)
            || f.crossings.iter().any(|p| (p.0 - x).abs() <= 1 && (p.1 - y).abs() <= 1));
    // Concrete sleepers on a wired (modern) line, timber on the rest.
    let modern = f.transit.electrified;
    let timber = if modern { palette::rgb(0x9a, 0x98, 0x94) } else { palette::rgb(0x8a, 0x70, 0x54) };
    let ballast = palette::rgb(0x8e, 0x8b, 0x86);
    let ballast_lo = palette::rgb(0x7a, 0x77, 0x73);
    let slope = palette::rgb(0x6c, 0x74, 0x58); // the shoulder, grass-tinged
    let panel = palette::rgb(0x6a, 0x66, 0x62); // level-crossing deck
    let steel = palette::rgb(0xc8, 0xc6, 0xc0);
    let web = palette::rgb(0x2e, 0x2c, 0x2a);
    // Half gauge and the widths of the bed, in tile units (a tile is ~36 px
    // across the street: gauge 8 px, sleeper 15 px, bed 24 px, shoulder 30 px).
    const G: f32 = 0.14;
    const SLEEPER: f32 = 0.235;
    const BED: f32 = 0.335;
    const SHOULDER: f32 = 0.41;
    // The bed follows the tile's own top face: the ground splits the tile along
    // the tile's short seam (`terrain::triangles`), and a cross-seam tile with
    // uneven corners puts the two halves at different heights — B199: the fixed
    // diagonal-0 split drew the bed on the wrong plane there, so a train on a
    // terraced diagonal stood beside its rails.
    // B199 r2: the tools' tag pass (see `set_track_tag`): the pixels this bed
    // paints carry `TAG_RAIL`, the rail heads `TAG_RAIL_STEEL`.
    let (was_tagged, solid_keep) = (TRACK_TAG.load(Ordering::Relaxed), fb.solid);
    if was_tagged {
        fb.solid = crate::framebuffer::TAG_RAIL;
    }
    for tri in crate::terrain::triangles(m.at(x, y).diagonal()) {
        crate::tex::diamond_tri_px(fb, &c, tri, |px, py, u, v| {
            // The nearest piece decides.
            let mut best = (f32::MAX, 0.0f32);
            if let Some(segs) = &curve_segs {
                let (px_, py_) = (x as f32 + u, y as f32 + v);
                for sg in segs.iter() {
                    let (d, s) = sg.locate(px_, py_);
                    if d < best.0 {
                        best = (d, s);
                    }
                }
            } else {
                for p in &pieces {
                    let (d, s) = p.locate(u, v);
                    if d < best.0 {
                        best = (d, s);
                    }
                }
            }
            let (d, s) = best;
            if d > SHOULDER {
                return palette::TRANSPARENT;
            }
            // Which side of the centre line this pixel is on, for the sun side.
            if crossing {
                // The road deck: a rubber/timber panel flush with the rails.
                if d < BED {
                    let plank = (s * 8.0).fract() < 0.08;
                    let col = if plank { palette::shade(panel, 0.82) } else { panel };
                    return col;
                }
                return palette::TRANSPARENT;
            }
            // The rail: a bright head, with a dark web under the outer side.
            let rd = (d - G).abs();
            if rd < 0.026 {
                if lamp_lit && (s * 3.0).fract() < 0.6 {
                    return rail_tagged(palette::pal::WINDOW_LIT, crate::framebuffer::TAG_RAIL_STEEL);
                }
                return rail_tagged(steel, crate::framebuffer::TAG_RAIL_STEEL);
            }
            if d > G + 0.026 && d < G + 0.060 {
                return web;
            }
            if d < G - 0.026 && d > G - 0.050 {
                // The inside of the web catches a little light.
                return palette::mix(web, steel, 0.25);
            }
            if d > BED {
                // The shoulder: a clean two-tone slope (lit upper half, shaded
                // foot) with a hard edge against the ground, no dither.
                let k = (d - BED) / (SHOULDER - BED);
                if k > 0.85 {
                    return palette::TRANSPARENT;
                }
                return if k < 0.45 { palette::mix(ballast_lo, slope, 0.2) } else { palette::mix(ballast_lo, slope, 0.6) };
            }
            // The bed: grey ballast, with a sleeper every eighth of a tile
            // showing between the rails and a little beyond them.
            let sleeper = d < SLEEPER && (s * 8.0).fract() < 0.46;
            if sleeper {
                let end = d > G + 0.04;
                let col = if end { palette::shade(timber, 0.92) } else { timber };
                return col;
            }
            if d > BED - 0.05 { ballast_lo } else { ballast }
        });
    }
    if was_tagged {
        fb.solid = solid_keep;
    }
}

/// The crossbuck signs at a level crossing: a white X on a post, on the kerb
/// side of the road at each approach. Two of them is what makes a crossing read
/// Is this tile one of the drawn bed's (the line, the twin or a siding)? The
/// scene's street pass paints over the ballast where the roads cross the line;
/// B199 draws the bed back on top of it.
pub fn is_track_tile(f: &Fixtures, x: i32, y: i32) -> bool {
    f.track.contains(&(x, y)) || f.transit.twin.contains(&(x, y)) || f.transit.sidings.contains(&(x, y))
}

/// The bed drawn back on top of the street pass: the crossing's deck where a
/// crossing is planned, the plain ballast where the road simply crosses at
/// grade (B199 — the highway's lane painted as one had swallowed the tracks).
pub fn redraw_track_tile(
    fb: &mut Framebuffer,
    cam: &Camera,
    m: &TileMap,
    x: i32,
    y: i32,
    f: &Fixtures,
    glow: f32,
) {
    draw_track(fb, cam, m, x, y, f, f.crossings.contains(&(x, y)), glow);
}

/// The crossing's deck drawn on top of the street pass: the same geometry
/// `draw_track` rasterises for a crossing tile, called again after the
/// highway's lane and a junction's mouth have painted their own surfaces, so
/// a level crossing on the big road reads as rail over the asphalt (B199).
pub fn redraw_crossing_deck(
    fb: &mut Framebuffer,
    cam: &Camera,
    m: &TileMap,
    x: i32,
    y: i32,
    f: &Fixtures,
    glow: f32,
) {
    draw_track(fb, cam, m, x, y, f, true, glow);
}

/// The crossbuck signs at a level crossing: a white X on a post, on the kerb
/// side of the road at each approach. Two of them is what makes a crossing read
/// as a railway in a street.
fn draw_crossbucks(fb: &mut Framebuffer, cam: &Camera, x: i32, y: i32, along_x: bool, z: i32) {
    // Beside the *road*, which runs across the track: the signs stand where a
    // driver on the approach can see them.
    for side in [1i32, -1] {
        // On the near kerb, a little before the crossing: a sign in the middle
        // of the carriageway is a sign a driver would hit.
        let (fx, fy) = if along_x {
            (x as f32 + 0.5, y as f32 + 0.38 + side as f32 * 0.30)
        } else {
            (x as f32 + 0.38 + side as f32 * 0.30, y as f32 + 0.5)
        };
        let base = cam.project(fx, fy, z);
        let top = (base.0, base.1 - 11.0);
        fb.line(base, top, palette::rgb(0x6a, 0x6a, 0x66));
        let (cx, cy) = (top.0 as i32, top.1 as i32 - 3);
        fb.line((cx as f32 - 4.0, cy as f32 - 2.0), (cx as f32 + 4.0, cy as f32 + 2.0), palette::rgb(0xf2, 0xf0, 0xe8));
        fb.line((cx as f32 - 4.0, cy as f32 + 2.0), (cx as f32 + 4.0, cy as f32 - 2.0), palette::rgb(0xf2, 0xf0, 0xe8));
    }
}

/// Gantry cranes along the port quay (B31b): a mast, a boom over the water and a
/// trolley, one every third quay tile that touches water.
pub fn draw_cranes(fb: &mut Framebuffer, cam: &Camera, m: &TileMap, port: (i32, i32, i32, i32)) {
    let (px, py, pw, ph) = port;
    let mut quay = 0;
    for ty in py..py + ph {
        for tx in px..px + pw {
            let water = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .find(|(dx, dy)| m.at(tx + dx, ty + dy).is_water())
                .copied();
            let Some(dir) = water else { continue };
            quay += 1;
            if quay % 3 != 1 {
                continue;
            }
            let z = m.at(tx, ty).min_level() as i32 * height_unit();
            let base = cam.project(tx as f32 + 0.5, ty as f32 + 0.5, z + 2);
            let top = (base.0, base.1 - 20.0);
            let steel = palette::rgb(0xe8, 0x9a, 0x22);
            let dark = palette::rgb(0x3a, 0x38, 0x34);
            let pale = palette::rgb(0xf2, 0xc8, 0x58);
            // Two legs and the top beam.
            fb.line((base.0 - 5.0, base.1), (top.0 - 2.0, top.1), dark);
            fb.line((base.0 + 5.0, base.1), (top.0 + 2.0, top.1), dark);
            fb.line((top.0 - 3.0, top.1), (top.0 + 3.0, top.1), steel);
            // The boom reaches out over the water, with a slight sag.
            let reach = (dir.0 as f32 * 10.0, dir.1 as f32 * 5.0);
            let tip = (top.0 + reach.0 + 3.0, top.1 + reach.1 - 2.0);
            fb.line((top.0 - 2.0, top.1), tip, pale);
            fb.line((top.0 + 2.0, top.1), tip, steel);
            // B58: the trolley and its container are drawn per frame from the
            // sim's crane cycle (a mover), so the mast here is only the mast.
            // A cab on the quay side.
            fb.put_blended((base.0 - 1.0) as i32, (base.1 - 4.0) as i32, pale, 1.0);
        }
    }
}

/// Containers: small coloured boxes standing on the quay.
pub fn draw_container(fb: &mut Framebuffer, cam: &Camera, m: &TileMap, x: i32, y: i32, pick: u8) {
    let t = m.at(x, y);
    let z = t.min_level() as i32 * height_unit();
    let colours = [
        palette::rgb(0xc0, 0x4a, 0x3a),
        palette::rgb(0x3a, 0x6a, 0xa8),
        palette::rgb(0x3a, 0x8a, 0x5a),
        palette::rgb(0xc8, 0x9a, 0x32),
        palette::rgb(0x8a, 0x8a, 0x92),
    ];
    let c = colours[(pick as usize) % colours.len()];
    let (x0, y0) = (x as f32 + 0.15, y as f32 + 0.15);
    let (x1, y1) = (x as f32 + 0.85, y as f32 + 0.85);
    let h = 4;
    let top = [
        cam.project(x0, y0, z + h),
        cam.project(x1, y0, z + h),
        cam.project(x1, y1, z + h),
        cam.project(x0, y1, z + h),
    ];
    fb.fill_poly(&top, palette::shade(c, 1.12));
    let left = [
        cam.project(x0, y1, z + h),
        cam.project(x1, y1, z + h),
        cam.project(x1, y1, z),
        cam.project(x0, y1, z),
    ];
    fb.fill_poly(&left, palette::shade(c, 0.86));
    let right = [
        cam.project(x1, y0, z + h),
        cam.project(x1, y1, z + h),
        cam.project(x1, y1, z),
        cam.project(x1, y0, z),
    ];
    fb.fill_poly(&right, palette::shade(c, 0.68));
}

/// Movers, with their sprites.
pub struct MoverRenderer {
    /// B182: the rolling stock, baked per model and heading on first use.
    stock: crate::trains::Stock,
    tram: [Sprite; 4],
    plane: Sprite,
    bus: [Sprite; 4],
    /// B126 r2: the 3D aircraft, baked per pose and light on first use.
    hangar: crate::aircraft_model::Hangar,
    /// The light and weather the aircraft are drawn in (set by the scene).
    air_env: std::sync::Mutex<crate::aircraft_model::AirEnv>,
}

impl MoverRenderer {
    /// B61f: the bytes the mover sprites hold (for the memory report).
    pub fn bytes(&self) -> usize {
        let set = |v: &Vec<[Sprite; 4]>| v.iter().flatten().map(|s| s.bytes()).sum::<usize>();
        let q = |v: &[Sprite; 4]| v.iter().map(|s| s.bytes()).sum::<usize>();
        let _ = set;
        self.stock.bytes()
            + q(&self.tram)
            + self.plane.bytes()
            + q(&self.bus)
            + crate::boats::bytes()
            + self.hangar.bytes()
    }

    pub fn new() -> Self {
        Self {
            stock: crate::trains::Stock::new(),
            tram: std::array::from_fn(|d| vehicle_sprite(Kind::Tram, d)),
            plane: plane_sprite(),
            bus: std::array::from_fn(|d| bus_sprite(d)),
            hangar: crate::aircraft_model::Hangar::new(),
            air_env: std::sync::Mutex::new(crate::aircraft_model::AirEnv::default()),
        }
    }

    /// B126 r2: the light and weather the aircraft are lit by this frame.
    pub fn set_air_env(&self, env: crate::aircraft_model::AirEnv) {
        if let Ok(mut e) = self.air_env.lock() {
            *e = env;
        }
    }

    pub fn air_env(&self) -> crate::aircraft_model::AirEnv {
        self.air_env.lock().map(|e| *e).unwrap_or_default()
    }

    /// B126 r2: the baked-pose cache's size (the memory report).
    pub fn hangar_count(&self) -> usize {
        self.hangar.count()
    }

    /// B126 r2: draw one aircraft (a runway or sky mover) with its 3D model:
    /// the shadow on the ground, the airframe, its rotors, banner, lights and
    /// the touchdown smoke and spray.
    pub fn draw_aircraft(&self, fb: &mut Framebuffer, cam: &Camera, map: &TileMap, b: &Body, depth: &[u16]) {
        let env = self.air_env();
        let mut pose = air_pose_of(b);
        pose.off_map = b.x < 0.0 || b.y < 0.0 || b.x >= map.w as f32 || b.y >= map.h as f32;
        let kind = crate::aircraft_model::Kind::from_code(pose.kind);
        // `b.lift` is the screen height of the aircraft; the ground under it
        // has its own (an airfield graded on a hillside, the hills beyond).
        let ground = map.ground_px(b.x, b.y);
        let lift = (b.lift - ground).max(0) as f32;
        let baked = self.hangar.get(&pose, &env);
        let (sx, sy) = cam.project(b.x, b.y, b.lift);
        let (gx, gy) = cam.project(b.x, b.y, ground);
        // Beyond the land's top row there is only the backdrop and the sky.
        pose.off_map |= gy < env.ground_top;
        let clip = fb.clip();
        // Into the cloud base on an overcast day: the higher it is, the less of
        // it shows (a departure climbs into the cloud; an arrival breaks out).
        let base = cloud_base_px(env.cloud);
        let deep = ((lift - base) / 60.0).clamp(0.0, 1.0);
        let fade = pose.fade * (1.0 - deep * 0.85);
        // The shadow, where the sun puts it (the world's own rule for a height),
        // or a soft contact patch under a grounded aircraft in flat light.
        if let Some(sh) = &baked.shadow {
            let caster = env.light.caster().filter(|c| c.strength > 0.1);
            let (ox, oy, k) = match (caster, env.light.ground_offset(lift)) {
                (Some(c), Some((tx, ty))) if c.alt >= 8.0 => {
                    // Where the shadow lands: the ground there, at its height.
                    let z2 = map.ground_px(b.x + tx, b.y + ty).min(b.lift);
                    let (a, bq) = cam.project(b.x + tx, b.y + ty, z2);
                    (a - gx, bq - gy, 0.42 * c.strength * (1.0 - lift / 420.0).max(0.25))
                }
                _ => (0.0, 0.0, if lift < 6.0 { 0.22 } else { 0.0 }),
            };
            let (x, y) = ((gx + ox).round() as i32, (gy + oy).round() as i32);
            let r = Rect::new(x - sh.ax, y - sh.ay, x - sh.ax + sh.w as i32, y - sh.ay + sh.h as i32);
            // A shadow falls on the map's ground only: an approach that starts
            // beyond the map's edge has nothing under it but the backdrop
            // and the sky (B126 r3: it was painted on the far hills).
            let (tx, ty) = match (caster, env.light.ground_offset(lift)) {
                (Some(c), Some(o)) if c.alt >= 8.0 => (b.x + o.0, b.y + o.1),
                _ => (b.x, b.y),
            };
            let on_map = tx >= 0.0 && ty >= 0.0 && tx < map.w as f32 && ty < map.h as f32;
            if k > 0.01 && on_map && (y as f32) >= env.ground_top && r.intersects(&clip) {
                crate::aircraft_model::blit_shadow(fb, sh, x, y, k * pose.fade);
            }
        }
        let s = &baked.sprite;
        let (x, y) = (sx.round() as i32, sy.round() as i32);
        let r = Rect::new(x - s.ax, y - s.ay, x - s.ax + s.w as i32, y - s.ay + s.h as i32);
        let reach = 90;
        if !r.expanded(reach).intersects(&clip) {
            return;
        }
        if lift <= 2.0 {
            // B216: on the ground it is tested against its *front* diagonal,
            // so a terminal or a hangar nearer the camera hides it and nothing
            // behind does (an airframe spans several painter diagonals; a
            // per-tile key would cut it in two). In the air it is not tested.
            let ext = crate::aircraft_model::radius_m(kind) / crate::aircraft_model::M_PER_TILE * 0.6;
            let front = (b.x + b.y + ext).floor() as i32 + 1;
            let key = crate::actors::actor_key(front, 0);
            crate::airfield::depth_guard(fb, r.expanded(2), key, depth, |fb| crate::aircraft_model::blit(fb, s, x, y, fade));
        } else {
            crate::aircraft_model::blit(fb, s, x, y, fade);
        }
        crate::aircraft_model::draw_rotors(fb, &pose, sx, sy, b.age, &env);
        if kind == crate::aircraft_model::Kind::Banner {
            let text = crate::aircraft_model::livery(kind, pose.livery, pose.era).name;
            crate::aircraft_model::draw_banner(fb, &pose, sx, sy, b.age, text);
        }
        crate::aircraft_model::draw_effects(fb, &pose, gx, gy, b.age, &env, lift);
        crate::aircraft_model::draw_lights(fb, &AirPoseFade(pose, fade).get(), sx, sy, b.age, &env, lift);
        if deep > 0.02 {
            crate::aircraft_model::draw_cloud_veil(fb, sx, sy - 6.0, 26.0, deep, b.age, env.glow > 0.45);
        }
    }

    /// B243 stage 4: in a horse-age theme (castle towns, the brass city, the
    /// ruins) the bus line runs a closed coach behind two horses (the
    /// kingdom's own coach art) and the trams are horse trams; any other
    /// theme gets the motor bus and the electric tram back.
    pub fn set_horse_buses(&mut self, on: bool) {
        use crate::kingdom_vehicles::{sprite, KVehicle};
        self.bus = if on {
            std::array::from_fn(|d| crate::traffic::trim(sprite(KVehicle::Coach, d, 2, 0)))
        } else {
            std::array::from_fn(bus_sprite)
        };
        // The tram line's cars are horse trams: a closed coach per car.
        self.tram = if on {
            std::array::from_fn(|d| crate::traffic::trim(sprite(KVehicle::Coach, d, 1, 0)))
        } else {
            std::array::from_fn(|d| vehicle_sprite(Kind::Tram, d))
        };
    }

    /// Draw the movers. `only_planes` splits the pass in two: the sky overflight
    /// belongs in the sky band, everything on the ground is clipped to the land
    /// (B58d: a train at the back of the map was painting over the sky).
    pub fn draw(
        &self,
        fb: &mut Framebuffer,
        cam: &Camera,
        map: &TileMap,
        bodies: &[Body],
        bands: &crate::bands::Bands,
        // How far above and below its point any of `bodies` paints.
        pad: i32,
        depth: &[u16],
        only_planes: bool,
        haze: Option<&[f32]>,
        under: &dyn Fn(usize) -> Color,
    ) {
        let (fb_w, fb_h) = (fb.w, fb.h);
        // The static layer's colour under a screen point (what a distant boat
        // fades towards): the same in a damaged part and in the whole frame.
        let under_at = |sx: i32, sy: i32| -> Color {
            // (A boat half off the frame takes the edge's.)
            let (x, y) = (sx.clamp(0, fb_w as i32 - 1) as usize, sy.clamp(0, fb_h as i32 - 1) as usize);
            under(y * fb_w + x)
        };
        // B61e: one mover, by list index; the band index below keeps a damaged
        // rectangle on its own rows.
        let clip = fb.clip();
        let mut one = |bi: usize| {
            let b = &bodies[bi];
            if (b.kind == Kind::Plane) != only_planes {
                return;
            }
            match b.kind {
                Kind::Plane => {
                    // In the sky band: no depth test, it is in front of the hills.
                    // B126 r2: a distant airliner at cruise, its own 3D model,
                    // with a contrail in cold air; drawn in the aircraft pass.
                    let _ = &self.plane;
                }
                Kind::Aircraft => {
                    // B126 r2: drawn in their own pass below (a 3D airframe and
                    // its shadow reach further than a band's pad).
                }
                Kind::Boat | Kind::Ship | Kind::Ferry => {
                    // B91: the boat kit. The set byte carries the kind (low five
                    // bits) and the variant (top three).
                    let class = match b.kind {
                        Kind::Boat => crate::boats::Class::Boat,
                        Kind::Ship => crate::boats::Class::Ship,
                        _ => crate::boats::Class::Ferry,
                    };
                    let (bk, var) = crate::boats::BoatKind::decode(class, b.set);
                    let z = map.ground_px(b.x, b.y);
                    let (sx, sy) = cam.project(b.x, b.y, z);
                    let key = crate::actors::actor_key(b.x.floor() as i32, b.y.floor() as i32);
                    // A tug's tow: the trailing unit is a barge of the same set.
                    for i in (0..b.cars as usize).rev() {
                        let (cx, cy) = b.trail.get(i).copied().unwrap_or((b.x, b.y));
                        let z2 = map.ground_px(cx, cy);
                        let (px, py) = cam.project(cx, cy, z2);
                        let k = crate::actors::actor_key(cx.floor() as i32, cy.floor() as i32);
                        crate::boats::draw(
                            fb,
                            &crate::boats::Pose {
                                kind: crate::boats::BoatKind::Barge,
                                variant: var,
                                dir: b.dir,
                                sx: px as i32,
                                sy: py as i32 + crate::boats::bob(b.age, cx + cy, crate::boats::BoatKind::Barge),
                                night: b.night,
                                age: b.age,
                                moving: b.lift == 0,
                                depth: Some((k, depth)),
                                haze,
                                haze_to: under_at(px as i32, py as i32),
                                code: 9.0,
                                wake: &[],
                            },
                        );
                    }
                    // B215 r2: the wake follows the track behind the boat
                    // (the trail is the hull's past positions unless it tows).
                    let half_tile = map::iso_consts::tile_w() as f32 * 0.5;
                    let wake: Vec<(f32, f32)> = if b.cars == 0 && b.lift == 0 {
                        b.trail.iter().map(|&(tx, ty)| ((tx - b.x) * half_tile, (ty - b.y) * half_tile)).collect()
                    } else {
                        Vec::new()
                    };
                    crate::boats::draw(
                        fb,
                        &crate::boats::Pose {
                            kind: bk,
                            variant: var,
                            dir: b.dir,
                            sx: sx as i32,
                            sy: sy as i32 + crate::boats::bob(b.age, b.x + b.y, bk),
                            night: b.night,
                            age: b.age,
                            moving: b.lift == 0,
                            depth: Some((key, depth)),
                            haze,
                            haze_to: under_at(sx as i32, sy as i32),
                            code: b.phase,
                            wake: &wake,
                        },
                    );
                }
                Kind::Train => {
                    // B182: one unit of a train, at its own pose on the rails.
                    if b.hidden & (1 << 8) != 0 {
                        return;
                    }
                    let z = crate::trains::unit_z(map, b.x, b.y, b.dir, b.car.model);
                    let key = crate::actors::actor_key(b.x.floor() as i32, b.y.floor() as i32);
                    crate::trains::draw_unit(fb, &self.stock, cam, z, b.x, b.y, b.dir, b.car, b.night, b.phase, b.age, key, depth);
                }
                Kind::Tram | Kind::Bus => {
                    let d = dir_index(b.dir);
                    let head: &Sprite = match b.kind {
                        Kind::Tram => &self.tram[d],
                        Kind::Bus => &self.bus[d],
                        _ => &self.tram[d],
                    };
                    let z = map.ground_px(b.x, b.y);
                    let (sx, sy) = cam.project(b.x, b.y, z);
                    let key = crate::actors::actor_key(b.x.floor() as i32, b.y.floor() as i32);
                    // The units behind the head: coaches on a passenger set,
                    // mixed wagons on a freight, a second car on a tram.
                    for i in (0..b.cars as usize).rev() {
                        if b.hidden & (1 << i) != 0 {
                            continue;
                        }
                        let (cx, cy) = b.trail.get(i).copied().unwrap_or((b.x, b.y));
                        let z2 = map.ground_px(cx, cy);
                        let (px, py) = cam.project(cx, cy, z2);
                        let k = crate::actors::actor_key(cx.floor() as i32, cy.floor() as i32);
                        let unit: &Sprite = match b.kind {
                            Kind::Tram => &self.tram[d],
                            _ => head,
                        };
                        fb.blit_sprite_depth(unit, px as i32 - unit.ax, py as i32 - unit.ay, k, depth);
                    }
                    if b.hidden & (1 << 8) == 0 {
                        fb.blit_sprite_depth(head, sx as i32 - head.ax, sy as i32 - head.ay, key, depth);
                    }
                    if b.night && b.hidden & (1 << 8) == 0 {
                        // Vehicle lights along the way (trains, buses, trams).
                        let fx = sx + b.dir.0 * 6.0;
                        let fy = sy + b.dir.1 * 3.0;
                        fb.put_blended(fx as i32, fy as i32, pal::HEADLIGHT, 0.9);
                    }
                }
                Kind::Crossing => {
                    crate::transit::draw_crossing(fb, cam, map, b.x.floor() as i32, b.y.floor() as i32, b.dir, b.phase, b.age);
                }
                Kind::Crane => {
                    crate::transit::draw_crane_trolley(fb, cam, map, b.x.floor() as i32, b.y.floor() as i32, b.dir, b.phase);
                }
                Kind::Crew => {
                    crate::transit::draw_crew(fb, cam, map, b.x, b.y, ((b.age * 3.0) as i32) % 2 == 0);
                }
                Kind::Shore => {
                    crate::shore::draw(fb, cam, map, b.x, b.y, b.dir, b.set, b.lift, b.phase, b.night, depth, haze, under);
                }
                Kind::Signal => {
                    crate::transit::draw_signal(fb, cam, map, b.x, b.y, b.set, b.night, depth);
                }
                Kind::Airside => {
                    // Behind the terminal stays behind it: tested against the
                    // diagonal past its own (B216).
                    let test_key = crate::actors::actor_key((b.x + b.y).floor() as i32 + 1, 0);
                    let (sx, sy) = cam.project(b.x, b.y, map.ground_px(b.x, b.y));
                    match b.set {
                        crate::airfield::code::BRIDGE => {
                            let (rx, ry) = cam.project(b.trail[0].0, b.trail[0].1, map.ground_px(b.x, b.y));
                            let rr = crate::framebuffer::Rect::new(sx.min(rx) as i32 - 12, sy.min(ry) as i32 - 30, sx.max(rx) as i32 + 12, sy.max(ry) as i32 + 8);
                            crate::airfield::depth_guard(fb, rr, test_key, depth, |fb| {
                                // B126 r2: the door's sill rides in `lift`, its
                                // height in `cars`.
                                let door = if b.lift > 0 { (b.lift, b.lift + b.cars as i32) } else { crate::aircraft_model::door_px(crate::aircraft_model::Kind::Narrow) };
                                crate::airfield::draw_bridge(fb, cam, map, b.trail[0], (b.x, b.y), b.phase, b.night, door);
                            });
                        }
                        crate::airfield::code::BEACON => {
                            crate::airfield::draw_beacon(fb, cam, map, b.x, b.y, b.lift, b.phase);
                        }
                        k => {
                            let rr = crate::framebuffer::Rect::new(sx as i32 - 30, sy as i32 - 30, sx as i32 + 30, sy as i32 + 18);
                            crate::airfield::depth_guard(fb, rr, test_key, depth, |fb| {
                                crate::airfield::draw_gse(fb, cam, map, b.x, b.y, b.dir, k, b.phase, b.night, b.age);
                            });
                        }
                    }
                }
            }
        };
        if bands.is_empty() {
            for i in 0..bodies.len() {
                one(i);
            }
        } else {
            // A train's carriages trail behind the head, and a plane is in the
            // sky: the pad covers a set's length above and below.
            bands.for_each(clip, pad.max(80), |i| one(i as usize));
        }
        // B126 r2: the aircraft, every one (there are a handful): an airframe,
        // its shadow, a banner or a contrail reach further from the anchor
        // than the band pad.
        // They are drawn with the sky pass (the whole frame): a climbing
        // aircraft rises in front of the sky band, and the band's clouds,
        // drawn after, take it in.
        for b in bodies {
            if !only_planes {
                continue;
            }
            match b.kind {
                Kind::Aircraft => self.draw_aircraft(fb, cam, map, b, depth),
                Kind::Plane => self.draw_cruise(fb, cam, b),
                _ => {}
            }
        }
    }

    /// B126 r2: an airliner at cruise crossing the sky band, small and far,
    /// with a contrail when the air up there is cold and damp enough.
    pub fn draw_cruise(&self, fb: &mut Framebuffer, cam: &Camera, b: &Body) {
        let env = self.air_env();
        let mut pose = air_pose_of(b);
        pose.ground = false;
        pose.gear = 0.0;
        pose.landing_lights = false;
        let baked = self.hangar.get(&pose, &env);
        let (sx, sy) = cam.project(b.x, b.y, b.lift);
        let clip = fb.clip();
        let (k, len) = contrail_of(&env);
        let s = &baked.sprite;
        let c = CONTRAIL_PX + 5;
        let r = Rect::new(sx as i32 - s.ax - c, sy as i32 - s.ay - c, sx as i32 - s.ax + s.w as i32 + c, sy as i32 - s.ay + s.h as i32 + c);
        if !r.intersects(&clip) {
            return;
        }
        if k > 0.0 {
            let d = cam.project(b.x + pose.heading.0, b.y + pose.heading.1, b.lift);
            crate::aircraft_model::draw_contrail(fb, sx, sy, (d.0 - sx, d.1 - sy), len, k);
        }
        crate::aircraft_model::blit(fb, s, sx.round() as i32, sy.round() as i32, 1.0);
        crate::aircraft_model::draw_lights(fb, &pose, sx, sy, b.age, &env, b.lift as f32);
    }
}

/// B216: the height an aircraft is drawn at: its lift above the airfield's
/// ground level, which rides in `trail[0]` (the runway's middle for the
/// airport's own aircraft; the route point behind it for the field work).
/// Drawing at `lift` alone put an aeroplane on an embanked airfield several
/// tiles below the apron it stood on.
pub fn aircraft_z(_map: &TileMap, b: &Body) -> i32 {
    // B126 r2: every producer now puts the airfield's level into `lift`
    // (transitview adds it), so the anchor is `lift` itself.
    b.lift
}

impl Default for MoverRenderer {
    fn default() -> Self {
        Self::new()
    }
}

pub fn dir_index(dir: (f32, f32)) -> usize {
    crate::traffic::dir_index(dir)
}

fn vehicle_sprite(kind: Kind, dir: usize) -> Sprite {
    // B32: every mover is an isometric box anchored on its ground point, the
    // same primitive the traffic uses, so a train car sits centred on the rails
    // (H31b note: cars were drawn beside/across the track).
    let (len, wid, hgt) = match kind {
        Kind::Train => (36.0, 10.0, 12.0),
        Kind::Tram => (32.0, 9.0, 11.0),
        Kind::Bus => (30.0, 9.5, 11.0),
        Kind::Boat => (18.0, 7.0, 4.0),
        Kind::Ferry => (26.0, 10.0, 6.0),
        Kind::Ship => (46.0, 16.0, 10.0),
        _ => (20.0, 4.0, 4.0),
    };
    let (body, roof): (Color, Color) = match kind {
        Kind::Train => (palette::rgb(0x6a, 0x2a, 0x2a), palette::rgb(0x9a, 0x44, 0x3a)),
        Kind::Tram => (palette::rgb(0xc8, 0x9a, 0x38), palette::rgb(0xe8, 0xc4, 0x60)),
        Kind::Bus => (palette::rgb(0xc8, 0x8a, 0x2a), palette::rgb(0xe8, 0xb0, 0x50)),
        Kind::Boat => (palette::rgb(0xe0, 0xdc, 0xd0), palette::rgb(0xf6, 0xf4, 0xec)),
        Kind::Ferry => (palette::rgb(0xe8, 0xe4, 0xd8), palette::rgb(0x2e, 0x5a, 0x8a)),
        Kind::Ship => (palette::rgb(0x3a, 0x44, 0x52), palette::rgb(0x62, 0x6e, 0x7c)),
        _ => (palette::rgb(0xdc, 0xde, 0xe2), palette::rgb(0xf0, 0xf2, 0xf6)),
    };
    let spec = crate::traffic::BoxSpec {
        len,
        wid,
        hgt,
        body,
        roof,
        glass: pal::CAR_GLASS,
        windows: matches!(kind, Kind::Train | Kind::Tram | Kind::Bus),
        wheels: false,
        iso: matches!(kind, Kind::Tram), // B276 r7: the tram is a tile-grid box; the screen-perpendicular width put its roof beside its body
        cabin: false,
    };
    crate::traffic::iso_box_sprite(dir, &spec)
}

/// B126 r2: a contrail's reach behind a cruising airliner, px.
pub const CONTRAIL_PX: i32 = 150;

/// B126 r2: does cold, damp air aloft make a contrail, and how strong and long?
/// The air at cruise is always far below the -40 °C a trail needs; what decides
/// whether one forms and lasts is the moisture up there, which the ground's
/// temperature and the cloud cover stand in for.
pub fn contrail_of(env: &crate::aircraft_model::AirEnv) -> (f32, f32) {
    let cold = ((18.0 - env.temp_c) / 18.0).clamp(0.0, 1.0);
    let damp = (0.25 + env.cloud * 1.2).clamp(0.0, 1.0);
    let k = cold * damp;
    if k < 0.12 {
        return (0.0, 0.0);
    }
    (k.min(1.0), 40.0 + (CONTRAIL_PX as f32 - 40.0) * k.min(1.0))
}

/// B126 r2: the cloud base, px of lift (overcast lowers it; a clear sky has
/// none an aircraft here reaches).
pub fn cloud_base_px(cloud: f32) -> f32 {
    if cloud < 0.45 {
        return 10_000.0;
    }
    330.0 - 230.0 * cloud.min(1.0)
}

/// B126 r2: a body's air pose, or one made from its route heading when the
/// producer did not set one (an old tool, the sky-band overflight).
pub fn air_pose_of(b: &Body) -> crate::aircraft_model::AirPose {
    if b.air.valid {
        let mut p = b.air;
        if b.kind == Kind::Plane {
            p.kind = 0;
        }
        return p;
    }
    let kind = if b.kind == Kind::Plane { 0 } else { b.set & 0x0f };
    crate::aircraft_model::AirPose {
        kind,
        livery: if b.kind == Kind::Plane { (b.lift.rem_euclid(4)) as u8 } else { b.set >> 4 },
        era: if b.kind == Kind::Plane { 2 } else { b.cars & 3 },
        heading: b.dir,
        ground: b.lift <= 0,
        gear: if b.lift < 40 { 1.0 } else { 0.0 },
        valid: true,
        ..Default::default()
    }
}

struct AirPoseFade(crate::aircraft_model::AirPose, f32);

impl AirPoseFade {
    fn get(&self) -> crate::aircraft_model::AirPose {
        let mut p = self.0;
        p.fade = self.1;
        p
    }
}

fn sput(s: &mut Sprite, x: i32, y: i32, c: Color) {
    if x >= 0 && y >= 0 {
        s.set(x as usize, y as usize, c);
    }
}

/// A city bus: yellow with a window strip and a route board (B58).
fn bus_sprite(dir: usize) -> Sprite {
    let mut s = vehicle_sprite(Kind::Bus, dir);
    let body = palette::rgb(0xc8, 0x8a, 0x2a);
    // A destination board over the windscreen.
    let (ax, ay) = (s.ax, s.ay);
    for k in 0..5 {
        sput(&mut s, ax as i32 + k + 3, ay - 10, palette::shade(body, 0.5));
    }
    s
}

fn plane_sprite() -> Sprite {
    // An airliner at 2x the old size (B31b: at 1x a 9x5 airliner was a blink):
    // fuselage with a lit cabin strip, swept wings, tail fin and engine pods.
    let mut s = Sprite::new(19, 11);
    let body = palette::rgb(0xe8, 0xea, 0xee);
    let shade = palette::rgb(0xc0, 0xc4, 0xcc);
    let wing = palette::rgb(0xa8, 0xac, 0xb6);
    for x in 0..19 {
        s.set(x, 5, body);
        s.set(x, 6, shade);
    }
    for x in 6..13 {
        s.set(x, 4, body);
        s.set(x, 3, wing);
        s.set(x, 7, wing);
        s.set(x, 2, wing);
        s.set(x, 8, wing);
    }
    for x in 8..11 {
        s.set(x, 1, wing);
        s.set(x, 9, wing);
    }
    // Tail fin.
    s.set(1, 4, wing);
    s.set(1, 3, wing);
    s.set(2, 3, wing);
    // Nose.
    s.set(18, 5, palette::rgb(0x9a, 0x9e, 0xa6));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tram's roof sits on its body. The box was built with the screen-perpendicular width (`iso: false`), which put the top face
    /// far to one side of the sides in every facing (the roof lay beside the body). The roof's pixels must lie over the body's.
    #[test]
    fn the_tram_roof_sits_on_the_body() {
        let roof = palette::rgb(0xe8, 0xc4, 0x60) & 0x00FF_FFFF;
        for dir in 0..4 {
            let s = vehicle_sprite(Kind::Tram, dir);
            let (mut r, mut b) = ((s.w, 0usize), (s.w, 0usize));
            for y in 0..s.h {
                for x in 0..s.w {
                    let c = s.px[y * s.w + x] & 0x00FF_FFFF;
                    if c == 0 {
                        continue;
                    }
                    // The roof is the pure roof colour; the body's faces are the yellow body scaled (red clearly over blue).
                    if c == roof {
                        r = (r.0.min(x), r.1.max(x));
                    } else if palette::r(c) as i32 > palette::b(c) as i32 + 40 {
                        b = (b.0.min(x), b.1.max(x));
                    }
                }
            }
            assert!(r.1 >= r.0 && b.1 >= b.0, "dir {dir}: no roof or no body");
            assert!(r.0 + 2 >= b.0 && r.1 <= b.1 + 2, "dir {dir}: roof spans {r:?} but the body spans {b:?}");
        }
    }

    #[test]
    fn every_mover_has_a_sprite() {
        let r = MoverRenderer::new();
        for s in r.tram.iter().chain(r.bus.iter()) {
            let set = s.px.iter().filter(|c| **c != 0).count();
            assert!(set > 8, "sprite has only {set} pixels");
        }
        // B126 r2: the aircraft are 3D models now (`aircraft_model` tests
        // every kind and livery).
        assert!(r.plane.px.iter().filter(|c| **c != 0).count() > 6);
    }

    /// B199: the bed follows the tile's own top face. A cross-seam tile with
    /// uneven corners puts its two halves at different heights, and the bed
    /// must follow the same diagonal split the ground draws it on - or every
    /// train crossing terraced ground stands beside its drawn rails.
    #[test]
    fn the_bed_follows_the_tile_diagonal() {
        let (w, h) = (160usize, 160usize);
        // A cross-seam tile at (8,8): the seam runs along the c0..c1 diagonal
        // (`diagonal()` 1), so the fixed diagonal-0 projection sat 12 px off.
        let at = (8i32, 8i32);
        let mut m = map::TileMap::fill(16, 16, map::Tile::new(6, map::Kind::Grass), 7);
        m.set(at.0, at.1, map::Tile { corner: [6, 4, 4, 4], kind: map::Kind::Grass, prop: map::Prop::None, aux: 0 });
        assert_eq!(m.at(at.0, at.1).diagonal(), 1, "the test tile is a diagonal-seam tile");
        // A straight east-west line through it.
        let fixture = Fixtures { track: vec![(7, 8), (8, 8), (9, 8)], ..Default::default() };
        // The tile lands mid-frame: 17 half-tiles below the origin, 60 px up.
        let cam = Camera::new(80, -100);
        let mut fb = Framebuffer::new(w, h);
        draw_track(&mut fb, &cam, &m, at.0, at.1, &fixture, false, 0.0);
        // The two rail heads (steel, unlit under the bare renderer) cross the
        // tile centre's own column at u = v = 0.36 and 0.64; each must land on
        // the tile's OWN top-face plane there (within 1 px). The old fixed
        // diagonal-0 split drew the far rail 5+ px up-slope of this.
        let steel = palette::rgb(0xc8, 0xc6, 0xc0);
        let px = fb.px();
        for uv in [0.36f32, 0.64] {
            let pt = (at.0 as f32 + uv, at.1 as f32 + uv);
            let z = (m.surface_level_at(pt.0, pt.1) * crate::iso::height_unit() as f32).round() as i32;
            let (sx, sy) = cam.project(pt.0, pt.1, z);
            let (sx, sy) = (sx as i32, sy as i32);
            // RGB equality, alpha-masked: the tools' tag pass (another test may
            // hold it while this runs) keeps the RGB and moves only the alpha.
            let rows: Vec<i32> = ((sy - 20).max(0)..(sy + 20).min(h as i32))
                .filter(|&y| (px[(y as usize) * w + sx as usize] & 0x00FF_FFFF) == (steel & 0x00FF_FFFF))
                .collect();
            assert!(
                rows.iter().any(|&y| (y - sy).abs() <= 1),
                "no rail head at the tile's own plane point {sx},{sy} (steel rows {rows:?})",
            );
        }
    }

    /// B199 r2: the tools' tag pass. While `set_track_tag(true)` is in force the
    /// drawn bed's pixels carry `TAG_RAIL` and the rail heads `TAG_RAIL_STEEL`;
    /// off (the default — the state after this test) leaves plain opaque
    /// colours, so the product render's pixels never change.
    #[test]
    fn the_track_tag_marks_bed_and_steel_only_while_asked() {
        let at = (8i32, 8i32);
        let m = map::TileMap::fill(16, 16, map::Tile::new(6, map::Kind::Grass), 7);
        let fixture = Fixtures { track: vec![(7, 8), (8, 8), (9, 8)], ..Default::default() };
        let cam = Camera::new(80, -100);
        let count = |fb: &Framebuffer| {
            let (mut bed, mut steel) = (0usize, 0usize);
            for &c in fb.px() {
                match palette::alpha(c) {
                    x if x == crate::framebuffer::TAG_RAIL => bed += 1,
                    x if x == crate::framebuffer::TAG_RAIL_STEEL => steel += 1,
                    _ => {}
                }
            }
            (bed, steel)
        };
        // Tag off (reset first, in case a previous run of this binary left it).
        set_track_tag(false);
        let mut fb = Framebuffer::new(160, 160);
        draw_track(&mut fb, &cam, &m, at.0, at.1, &fixture, false, 0.0);
        let (bed, steel) = count(&fb);
        assert_eq!((bed, steel), (0, 0), "untagged pixels must carry no rail tag");
        // Tagged: the steel heads and the rest of the bed both show.
        set_track_tag(true);
        let mut fb2 = Framebuffer::new(160, 160);
        draw_track(&mut fb2, &cam, &m, at.0, at.1, &fixture, false, 0.0);
        set_track_tag(false);
        let (bed, steel) = count(&fb2);
        assert!(steel >= 8, "rail heads not tagged (steel px {steel})");
        assert!(bed > steel * 4, "bed not tagged (bed {bed}, steel {steel})");
        // The tag is alpha-only: a tagged steel pixel keeps the plain steel RGB
        // (same draw, same geometry as the untagged frame).
        let steel_rgb = palette::rgb(0xc8, 0xc6, 0xc0) & 0x00FF_FFFF;
        assert!(
            fb2.px().iter().any(|&c| palette::alpha(c) == crate::framebuffer::TAG_RAIL_STEEL && (c & 0x00FF_FFFF) == steel_rgb),
            "a tagged rail head must keep the steel colour",
        );
    }
}

