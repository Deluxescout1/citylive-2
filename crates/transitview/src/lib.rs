//! The sim's transport → the renderer's fixtures and bodies (B58).
//!
//! One conversion, used by the wallpaper, the spike and the shot tools, so the
//! trains the wallpaper draws and the trains a handback shows can never be two
//! different cities. `sim` knows nothing about pixels and `render` knows nothing
//! about the sim; this crate is the seam.

use render::rail::{
    AirportLook, Body, Fixtures, HarbourLook, Kind, SubwayLook, Transit,
};
use sim::rail::{MoverKind, Zone};

fn zone(z: Option<Zone>) -> Option<(i32, i32, i32, i32)> {
    z.map(|z| (z.x, z.y, z.w, z.h))
}

/// The static transport the sim has planned, in the renderer's form.
pub fn fixtures(s: &sim::Sim) -> Fixtures {
    let tr = &s.rail;
    let subway = tr.subway.as_ref().zip(s.subway_works()).map(|(w, (stage, _))| SubwayLook {
        line: w.line.clone(),
        entrances: w.stations.iter().map(|st| st.entrance).collect(),
        grates: w.grates.clone(),
        stage,
    });
    let airport = tr.airport.as_ref().map(|ap| AirportLook {
        stage: ap.stage.index(),
        runway: ap.runway.clone(),
        width: ap.width.max(1),
        paved: ap.runway_tiles(),
        taxiway: ap.taxiway.clone(),
        terminal: (ap.terminal.x, ap.terminal.y, ap.terminal.w, ap.terminal.h),
        apron: (ap.apron.x, ap.apron.y, ap.apron.w, ap.apron.h),
        hangar: ap.hangar.map(|h| (h.x, h.y, h.w, h.h)),
        tower: ap.tower,
        windsock: ap.windsock,
        access: ap.access.clone(),
        parked: ap.parked.clone(),
        field: field_look(s, ap),
    });
    let harbour = tr.harbour.as_ref().map(|h| HarbourLook {
        quay: h.quay.clone(),
        water_dir: h.water_dir,
        piers: h.piers.clone(),
        moored: h.moored.clone(),
        shed: h.shed,
        cranes: h.cranes.clone(),
    });
    let (platforms, canopy, station_build, station_kind) = match &tr.station_build {
        Some(b) => (
            b.platforms.clone(),
            b.canopy.clone(),
            Some((b.building.x, b.building.y, b.building.w, b.building.h)),
            b.kind.index(),
        ),
        None => (Vec::new(), Vec::new(), None, 0),
    };
    Fixtures {
        track: tr.line.clone(),
        portals: tr.portals.iter().map(|p| (p.tile, p.out)).collect(),
        crossings: s.level_crossings(),
        station: tr.station,
        station_platform: tr.station_platform,
        tram_line: tr.tram_line.clone(),
        tram_stops: tr.tram_stops.clone(),
        yard: zone(tr.yard),
        marina: zone(tr.marina),
        port: zone(tr.port),
        containers: tr.containers.clone(),
        transit: Transit {
            twin: tr.twin.clone(),
            bend_works: s.bend_site().map(|(t, _, _)| t.to_vec()).unwrap_or_default(),
            works_started: s.bend_site().is_some_and(|(_, _, b)| b),
            platforms,
            canopy,
            station_build,
            station_kind,
            sidings: tr.sidings.clone(),
            parked_wagons: tr.parked_wagons.clone(),
            tram_sides: tr.tram_stop_sides.clone(),
            bus_stops: s.bus_stops(),
            depot: zone(tr.depot),
            electrified: tr.electrified,
            subway,
            airport,
            harbour,
            jetties: s
                .rail
                .isles
                .jetties
                .iter()
                .map(|j| render::jetty::JettyLook {
                    deck: j.deck[..j.visible_len()].to_vec(),
                    dir: j.dir,
                    level: j.level,
                    shore: j.shore,
                })
                .collect(),
        },
    }
}

/// B126 r2: the airfield's ground level, px: every aircraft height is
/// measured from it (`sim::airways::Sim::air_obstacles`).
pub fn air_base(s: &sim::Sim) -> f32 {
    s.rail
        .airport
        .as_ref()
        .and_then(|ap| ap.runway.first().copied())
        .map(|(x, y)| s.map.ground_px(x as f32 + 0.5, y as f32 + 0.5) as f32)
        .unwrap_or(0.0)
}

/// B126 r2: the renderer's pose of an aircraft from the sim's attitude.
pub fn air_pose(set: u8, era: u8, a: &sim::airmotion::Attitude) -> render::aircraft_model::AirPose {
    render::aircraft_model::AirPose {
        kind: set & 0x0f,
        livery: set >> 4,
        era: era.min(3),
        heading: a.heading,
        pitch: a.pitch,
        bank: a.bank,
        gear: a.gear,
        flaps: a.flaps,
        ground: a.ground,
        speed: a.speed,
        since_touch: a.since_touch,
        reverse: a.reverse,
        landing_lights: a.landing_lights,
        fade: a.fade,
        valid: true,
        off_map: false,
        flood: false,
    }
}

/// B126 r2: the 3D model's attitude of one of the airport engine's aircraft:
/// its own pitch and height, the heading along its path in world space, a
/// bank from the path's curvature in the air (a climb-out turn), gear and
/// flaps by phase, reversers and tyre smoke on the landing roll.
pub fn plane_attitude(p: &sim::airops::Plane, f: &sim::airfield::Frame, clock: f64) -> sim::airmotion::Attitude {
    use sim::airops::Phase;
    let (x, y) = f.world(p.at.0, p.at.1);
    let dir = f.dir(p.dir.0, p.dir.1);
    let lift = p.lift_px() as f32;
    let ground = p.on_ground();
    let bank = if ground || p.path.is_empty() {
        0.0
    } else {
        // Heading change over a tile of path at this speed: a coordinated
        // turn banks by atan(v * turn rate / g), here in the art's units.
        let (_, d0) = p.path.at((p.s - 0.5).max(0.0));
        let (_, d1) = p.path.at((p.s + 0.5).min(p.path.len()));
        let (d0, d1) = (f.dir(d0.0, d0.1), f.dir(d1.0, d1.1));
        let turn = (d0.0 * d1.1 - d0.1 * d1.0).atan2(d0.0 * d1.0 + d0.1 * d1.1);
        (turn.to_degrees() * 1.6).clamp(-30.0, 30.0)
    };
    let since = if matches!(p.phase, Phase::Rollout | Phase::Touch) { (clock - p.phase_at) as f32 } else { -1.0 };
    let mut a = sim::airmotion::Attitude::from_parts(p.kind, (x, y), dir, lift, p.pitch, bank, ground, since);
    a.speed = p.v;
    a.reverse = p.reverse || a.reverse && p.phase == Phase::Rollout;
    // Flaps: take-off setting from line-up to clean-up, landing on the
    // approach and the roll; up on the stand and taxiing in.
    a.flaps = match p.phase {
        Phase::Approach | Phase::GoAround => 1.0,
        Phase::Rollout | Phase::Touch => 0.8,
        Phase::TaxiOut | Phase::Holding | Phase::LineUp | Phase::Takeoff => 0.4,
        Phase::Climb => if lift < 120.0 { 0.4 } else { 0.0 },
        _ => 0.0,
    };
    // Gear: down and locked on the approach (a real final is flown gear
    // down from ~8 km out), retracting after a positive climb.
    if matches!(p.phase, Phase::Approach) {
        a.gear = 1.0;
    }
    a.landing_lights = !matches!(p.phase, Phase::Parked | Phase::Pushback | Phase::Unhook) && lift < 200.0;
    a
}

/// B216: the working airport's layout, in the renderer's form.
fn field_look(s: &sim::Sim, ap: &sim::transit::Airport) -> Option<render::airfield::FieldLook> {
    use sim::airfield::StandSize;
    let l = ap.layout()?;
    let ops = &s.rail.ops;
    let names = s.runway_names().unwrap_or((0, 0));
    let wx = ops.wx;
    Some(render::airfield::FieldLook {
        axis: l.frame.axis,
        flip: l.frame.flip,
        x: l.frame.x,
        y: l.frame.y,
        stage: ap.stage.index(),
        len: l.len,
        connectors: l.connectors.clone(),
        stands: l
            .stands
            .iter()
            .map(|st| (st.i, match st.size { StandSize::Ga => 0, StandSize::Narrow => 1, StandSize::Wide => 2 }, st.bridge))
            .collect(),
        terminal: l.terminal,
        tower: l.tower,
        hangars: l.hangars.clone(),
        fuel: l.fuel,
        park: l.park,
        service: l.service,
        landside: l.landside,
        end: ops.end,
        low_vis: wx.low_vis(),
        names,
        approach: l.approach_tiles().len() as i32 / 2,
        access: ap.access.clone(),
        windsock: ap.windsock,
        // The windsock moves in steps of 15° and 5 km/h, so the static layer
        // is not re-baked for every gust.
        wind: wx.wind_from.map(|f| (((f / 15.0).round() * 15.0) % 360.0, (wx.wind_kmh / 5.0).round() * 5.0)),
    })
}

/// B216: the airport's movers: the aircraft (pitched at rotation and in the
/// flare), their ground vehicles, the jet bridges and the beacon.
pub fn airside_bodies(out: &mut Vec<Body>, s: &sim::Sim, night: bool) {
    use render::airfield::code;
    use sim::airops::{Gse, Phase};
    let ops = &s.rail.ops;
    let Some(l) = ops.layout.as_ref() else { return };
    let f = l.frame;
    let age = (s.rail.clock % 1000.0) as f32;
    let body = |x: f32, y: f32, dir: (f32, f32), kind: Kind, set: u8, lift: i32, phase: f32, trail0: (f32, f32), cars: u8| {
        let mut trail = [(x, y); 8];
        trail[0] = trail0;
        Body { x, y, dir, kind, cars, trail, lift, night, age, set, phase, hidden: 0, car: Default::default(), air: Default::default() }
    };
    let field_ref = f.world(l.len as f32 / 2.0, 1.0);
    let era = s.air_era();
    let clock = s.rail.clock;
    for p in &ops.planes {
        if p.phase == Phase::Gone {
            continue;
        }
        let (x, y) = f.world(p.at.0, p.at.1);
        let dir = f.dir(p.dir.0, p.dir.1);
        // The airfield's own level (the runway's middle) is the ground the
        // lift is measured from; B126 r2: the body carries the absolute
        // height (as the town's aircraft do) and the 3D model's pose.
        let base = s.map.ground_px(field_ref.0, field_ref.1);
        let mut b = body(x, y, dir, Kind::Aircraft, p.kind.code() | (p.livery << 4), base + p.lift_px(), p.pitch, field_ref, era);
        b.air = air_pose(b.set, era, &plane_attitude(p, &f, clock));
        // B216 round 3: on a lit stand (the masts stand at a regional or
        // international field's stands) it is in the floodlights' pool.
        b.air.flood = night
            && l.stage >= sim::transit::AirportStage::Regional
            && p.stand.is_some()
            && matches!(p.phase, Phase::Parked | Phase::Pushback | Phase::Unhook);
        out.push(b);
    }
    for v in &ops.vehicles {
        let (x, y) = f.world(v.at.0, v.at.1);
        let dir = f.dir(v.dir.0, v.dir.1);
        let k = match v.kind {
            Gse::Tug => code::TUG,
            Gse::BaggageTractor => code::BAGGAGE,
            Gse::BeltLoader => code::BELT,
            Gse::FuelTruck => code::FUEL,
            Gse::Catering => code::CATERING,
            Gse::Stairs => code::STAIRS,
            Gse::WaterLav => code::WATER,
            Gse::Deicer => code::DEICER,
            Gse::FollowMe => code::FOLLOW_ME,
        };
        out.push(body(x, y, dir, Kind::Airside, k, 0, v.raise, (x, y), 0));
    }
    // A jet bridge at every bridged stand: parked against the terminal, or
    // out on the door of the aircraft standing there.
    for (k, st) in l.stands.iter().enumerate() {
        if !st.bridge || st.i < l.terminal.0 as f32 || st.i > l.terminal.1 as f32 {
            continue;
        }
        let plane = ops.planes.iter().find(|p| p.stand == Some(k) && p.phase == Phase::Parked);
        let root = (st.i - 0.35, sim::airfield::TERMINAL_ROW as f32 - 0.05);
        let (door, ext) = match plane {
            Some(p) => {
                let (hl, _) = sim::airops::footprint(p.kind);
                ((p.at.0 - (hl * 0.12).max(0.05) - 0.05, p.at.1 + hl * 0.62), p.bridge)
            }
            None => ((st.i - 0.25, sim::airfield::STAND_TAIL + 2.4), 0.0),
        };
        // B126 r2: the cab meets the door of the aircraft it serves (a
        // wide-body's sill is twice a regional jet's), or a narrow-body's
        // door height while it waits.
        let kind = plane.map(|p| p.kind).unwrap_or(sim::flights::AircraftKind::Narrow);
        let (sill, top) = render::aircraft_model::door_px(render::aircraft_model::Kind::from_code(kind.code()));
        let (rx, ry) = f.world(root.0, root.1);
        let (dx, dy) = f.world(door.0, door.1);
        out.push(body(dx, dy, (1.0, 0.0), Kind::Airside, code::BRIDGE, sill, ext, (rx, ry), (top - sill).clamp(1, 255) as u8));
    }
    // The aerodrome beacon on the tower, by night and in low visibility.
    if let Some(t) = l.tower {
        let lit = night || ops.wx.low_vis();
        if lit {
            let (x, y) = f.world(t as f32 + 0.5, sim::airfield::TERMINAL_ROW as f32 + 0.5);
            let h = if l.stage >= sim::transit::AirportStage::International { 90 } else { 62 };
            out.push(body(x, y, (1.0, 0.0), Kind::Airside, code::BEACON, h, ops.beacon, (x, y), 0));
        }
    }
}

/// The movers to draw this frame: trains, trams, buses, boats, ferries, ships,
/// aircraft, planes, the cranes' trolleys — plus the level-crossing barriers
/// and the subway's crews, which are movers too so they animate on a dirty rect
/// like everything else (D71).
pub fn bodies(s: &sim::Sim, night: bool) -> Vec<Body> {
    let mut out: Vec<Body> = Vec::with_capacity(s.transport().len() + 8);
    // B188 stage 4: the sets standing in the depot yard and the rakes in the
    // freight sidings.
    for m in s.yard_trains() {
        train_units(&mut out, s, &m, night);
    }
    for m in s.transport() {
        // B94c: buses are handled by traffic (rendered as traffic bodies)
        if m.kind == MoverKind::Bus && s.traffic.vehicles.iter().any(|v| v.kind == sim::traffic::VehicleKind::Bus) {
            continue;
        }
        // B182: a train is drawn as its units, each on the curve of the rails.
        if m.kind == MoverKind::Train {
            train_units(&mut out, s, m, night);
            continue;
        }
        let ((mut x, mut y), mut dir) = if m.kind == MoverKind::Tram {
            // B202: a tram on its own track of the double-track avenue.
            m.tram_pose_at(m.travelled)
        } else if m.kind == MoverKind::Bus {
            // B182: the exact heading (`Mover::pose` turns a run along y into a
            // diagonal, which drew a tram across its own street).
            m.boat_pose_at(m.travelled, 0.0)
        } else {
            m.boat_pose()
        };
        if let Some(h) = s.rest_heading(m) {
            dir = h;
            let (sx, sy) = s.rest_shift(m);
            x += sx;
            y += sy;
        }
        // Trains and buses are longer than the four-car trail the sprite layer
        // used to carry: eight units follow the head (B58).
        // B126 r2: an aircraft is drawn on its smoothed path at its own
        // attitude (`sim::airmotion`); a cruising airliner along its line.
        let mut air = render::aircraft_model::AirPose::default();
        let mut lift = m.lift;
        if m.kind == MoverKind::Aircraft {
            let a = sim::airmotion::attitude(m);
            x = a.x;
            y = a.y;
            dir = a.heading;
            // Heights are above the airfield's level (the runway the
            // planner measured everything from); the body carries the screen
            // height.
            lift = (air_base(s) + a.lift).round() as i32;
            air = air_pose(m.set, m.cars & 3, &a);
        } else if m.kind == MoverKind::Plane {
            if let (Some(a), Some(b)) = (m.route.first(), m.route.last()) {
                let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
                let n = (dx * dx + dy * dy).sqrt().max(1e-3);
                dir = (dx / n, dy / n);
            }
            air = render::aircraft_model::AirPose {
                kind: 0,
                livery: (m.lift.rem_euclid(4)) as u8,
                era: s.air_era().max(1),
                heading: dir,
                ground: false,
                gear: 0.0,
                valid: true,
                ..Default::default()
            };
        }
        let mut trail = [(x, y); 8];
        for (i, slot) in trail.iter_mut().enumerate() {
            *slot = match m.kind {
                MoverKind::Tram => m.tram_pose_at((m.travelled - (i as f32 + 1.0) * 0.62).max(0.0)).0,
                MoverKind::Ferry | MoverKind::Bus => m.car_pose((i as f32 + 1.0) * 0.9),
                MoverKind::Boat if m.cars > 0 => m.car_pose((i as f32 + 1.0) * 1.9),
                _ => m.car_pose((i as f32 + 1.0) * 0.62),
            };
        }
        // B215 r2: a boat that tows nothing leaves its wake along its own track
        // (round the corners, at its lane), and is drawn on its real heading.
        let is_water = matches!(m.kind, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship);
        if is_water && m.cars == 0 {
            trail = s.boat_trail(m);
        }
        if is_water && s.rest_heading(m).is_none() {
            dir = s.boat_heading(m);
        }
        out.push(Body {
            x,
            y,
            dir,
            kind: match m.kind {
                MoverKind::Train => Kind::Train,
                MoverKind::Tram => Kind::Tram,
                MoverKind::Bus => Kind::Bus,
                MoverKind::Boat => Kind::Boat,
                MoverKind::Ferry => Kind::Ferry,
                MoverKind::Ship => Kind::Ship,
                MoverKind::Plane => Kind::Plane,
                MoverKind::Aircraft => Kind::Aircraft,
                MoverKind::Crane => Kind::Crane,
            },
            cars: m.cars,
            trail,
            lift,
            night,
            age: (s.time % 1000.0) as f32,
            set: m.set,
            // B215 r2: for a boat the phase carries its sails and signals.
            phase: if is_water { s.boat_code(m) } else { m.phase },
            hidden: m.hidden_units(&s.rail.portals),
            car: Default::default(),
            air,
        });
    }
    // B216: the working airport's aircraft and ground vehicles.
    airside_bodies(&mut out, s, night);
    // B124: the police helicopter over a chase (`render::copter`).
    if let Some(h) = s.police_copter() {
        let mut trail = [(0.0, 0.0); 8];
        trail[0] = h.light;
        trail[1].0 = s.map.ground_px(h.light.0, h.light.1) as f32;
        out.push(Body {
            x: h.pos.0,
            y: h.pos.1,
            dir: (if h.left { -1.0 } else { 1.0 }, 0.0),
            kind: Kind::Aircraft,
            cars: 0,
            trail,
            lift: s.map.ground_px(h.pos.0, h.pos.1) + h.lift as i32,
            night,
            age: (s.traffic.clock % 1000.0) as f32,
            set: render::copter::CODE | (s.police_livery() << 4),
            phase: h.lamp,
            hidden: 0,
            car: Default::default(),
            air: Default::default(),
        });
    }
    // B79: boats lying at the jetties, and the life on the shore.
    let mut moored = Vec::new();
    s.moored_boats(&mut moored);
    for m in moored {
        out.push(Body {
            x: m.x,
            y: m.y,
            dir: m.dir,
            kind: Kind::Boat,
            cars: 0,
            trail: [(m.x, m.y); 8],
            lift: 1,
            night,
            age: (s.time % 1000.0) as f32,
            set: m.set,
            // Sails furled at the berth (B215 r2).
            phase: 3.0,
            hidden: 0,
            car: Default::default(),
            air: Default::default(),
        });
    }
    let mut shore = Vec::new();
    s.shore_items(&mut shore);
    for it in shore {
        out.push(Body {
            x: it.x,
            y: it.y,
            dir: (it.dir.0 as f32, it.dir.1 as f32),
            kind: Kind::Shore,
            cars: 0,
            trail: [(it.x, it.y); 8],
            lift: it.lift,
            night,
            age: 0.0,
            set: it.kind as u8 | (it.var << 4),
            phase: it.phase,
            hidden: 0,
            car: Default::default(),
            air: Default::default(),
        });
    }
    // The barriers: a body only while a crossing is closing, shut or opening, so
    // an open crossing costs nothing at all.
    for ((cx, cy), phase) in s.crossings_live() {
        if phase < 0.02 {
            continue;
        }
        out.push(Body {
            x: cx as f32 + 0.5,
            y: cy as f32 + 0.5,
            dir: (1.0, 0.0),
            kind: Kind::Crossing,
            cars: 0,
            trail: [(cx as f32, cy as f32); 8],
            lift: 0,
            night,
            age: (s.time % 100.0) as f32,
            set: 0,
            phase,
            hidden: 0,
            car: Default::default(),
            air: Default::default(),
        });
    }
    // B188: the block signals along the main line. A signal that keeps its
    // aspect costs no repaint (the scene skips still bodies); `phase` carries
    // the night so the glow is repainted when the lamps come on.
    for ((x, y), dir, aspect) in s.signals_live() {
        out.push(Body {
            air: Default::default(),
            x,
            y,
            dir,
            kind: Kind::Signal,
            cars: 0,
            trail: [(x, y); 8],
            lift: 0,
            night,
            age: 0.0,
            set: aspect,
            phase: if night { 1.0 } else { 0.0 },
            hidden: 0,
            car: Default::default(),
        });
    }
    // The subway's crews: they walk the cut while it is open (B58).
    if let (Some(w), Some((stage, _))) = (&s.rail.subway, s.subway_works()) {
        if (1..=2).contains(&stage) && w.line.len() > 4 {
            for k in 0..3 {
                let span = w.line.len() as f32;
                let t = ((s.time * 0.02 + k as f64 * 0.31) as f32).rem_euclid(1.0);
                let i = (t * span) as usize;
                let (x, y) = w.line[i.min(w.line.len() - 1)];
                let (nx, ny) = w.line[(i + 1).min(w.line.len() - 1)];
                out.push(Body {
                    x: x as f32 + 0.5,
                    y: y as f32 + 0.35,
                    dir: ((nx - x).signum() as f32, (ny - y).signum() as f32),
                    kind: Kind::Crew,
                    cars: 0,
                    trail: [(x as f32, y as f32); 8],
                    lift: 0,
                    night,
                    age: (s.time % 10.0) as f32,
                    set: 0,
                    phase: 0.0,
                    hidden: 0,
                    car: Default::default(),
                    air: Default::default(),
                });
            }
        }
    }
    // B185: track crews at work on a bend rebuild.
    if let Some((site, _, true)) = s.bend_site() {
        if !site.is_empty() {
            for k in 0..2 {
                let span = site.len() as f32;
                let t = ((s.time * 0.04 + k as f64 * 0.47) as f32).rem_euclid(1.0);
                let i = (t * span) as usize;
                let (x, y) = site[i.min(site.len() - 1)];
                let (nx, ny) = site[(i + 1).min(site.len() - 1)];
                out.push(Body {
                    x: x as f32 + 0.45 + k as f32 * 0.12,
                    y: y as f32 + 0.45,
                    dir: ((nx - x).signum() as f32, (ny - y).signum() as f32),
                    kind: Kind::Crew,
                    cars: 0,
                    trail: [(x as f32, y as f32); 8],
                    lift: 0,
                    night,
                    age: (s.time % 10.0) as f32,
                    set: 0,
                    phase: 0.0,
                    hidden: 0,
                    car: Default::default(),
                    air: Default::default(),
                });
            }
        }
    }
    out
}

/// B182: the units of one train, each its own body: its centre and heading
/// from the two bogies it stands on along the line (bends are the quarter
/// circles the track is drawn with), its model from the train's set, the era it
/// was built in and its livery. Back to front, so a nearer car is drawn last.
pub fn train_units(out: &mut Vec<Body>, s: &sim::Sim, m: &sim::rail::Mover, night: bool) {
    let platforms: Vec<(i32, i32)> = s
        .rail
        .station_build
        .as_ref()
        .map(|b| b.platforms.iter().map(|p| (p.0, p.1)).collect())
        .unwrap_or_default();
    train_units_of(out, m, s.rail.electrified, &s.rail.portals, s.rail.clock, night, &platforms);
}

/// `train_units` without a whole sim (the shot tools build movers by hand).
pub fn train_units_of(
    out: &mut Vec<Body>,
    m: &sim::rail::Mover,
    electrified: bool,
    portals: &[sim::rail::Portal],
    clock: f64,
    night: bool,
    platforms: &[(i32, i32)],
) {
    use render::trains::{consist, flag, TrackPath, PITCH};
    let path = TrackPath::new(&m.route);
    let head = path.true_of(m.travelled);
    let units = (m.cars as usize + 1).min(9);
    let era = m.mode & 7;
    let livery = (m.mode >> 3) & 7;
    let hidden = m.hidden_units(portals);
    // The doors open a second after the train stops and shut before it leaves.
    let doors = if m.dwell > 0.0 {
        let since = sim::rail::TRAIN_DWELL - m.dwell;
        ((since - 1.0) / 0.5).clamp(0.0, 1.0) * ((m.dwell - 1.5) / 0.5).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let moving = m.dwell <= 0.0;
    let age = (clock % 1000.0) as f32;
    let start = out.len();
    for i in 0..units {
        let bit = if i == 0 { 1u16 << 8 } else { 1u16 << (i - 1) };
        if hidden & bit != 0 {
            continue;
        }
        // B188: a fleet train is drawn from its roster models, as built and as
        // worn; a hand-built mover (the shot tools) keeps the era consist.
        let mut look = if m.stock.is_fleet() {
            fleet_look(&m.stock, electrified, units, i)
        } else {
            consist(m.set, era, livery, electrified, units, i)
        };
        if moving {
            look.flags |= flag::MOVING;
        }
        let slot = head - i as f32 * PITCH + look.model.offset();
        let ((x, y), dir) = path.unit_pose_b(slot, look.model.bogie());
        // The doors open on the side the platform is, and only beside it.
        let mut phase = 0.0;
        if doors > 0.0 && look.model.carries_people() {
            let near = platforms
                .iter()
                .map(|&(px, py)| (px as f32 + 0.5 - x, py as f32 + 0.5 - y))
                .filter(|d| d.0.abs() <= 1.6 && d.1.abs() <= 1.6)
                .min_by(|a, b| (a.0 * a.0 + a.1 * a.1).partial_cmp(&(b.0 * b.0 + b.1 * b.1)).unwrap_or(std::cmp::Ordering::Equal));
            if let Some(d) = near {
                // The unit's left is (-dir.y, dir.x).
                let left = -dir.1 * d.0 + dir.0 * d.1;
                phase = if left > 0.0 { doors } else { -doors };
            }
        }
        out.push(Body {
            x,
            y,
            dir,
            kind: Kind::Train,
            cars: 0,
            trail: [(x, y); 8],
            lift: 0,
            night,
            age,
            set: m.set,
            phase,
            hidden: 0,
            car: look,
            air: Default::default(),
        });
    }
    out[start..].sort_by(|a, b| (a.x + a.y).partial_cmp(&(b.x + b.y)).unwrap_or(std::cmp::Ordering::Equal));
}

/// B188: the look of unit `i` (0 = the head) of a fleet train.
pub fn fleet_look(st: &sim::fleet::Stock, electrified: bool, units: usize, i: usize) -> render::trains::CarLook {
    use render::trains::{flag, livery_code, CarLook, Model};
    use sim::fleet::{spec, Art, NONE, TENDER};
    let last = units.saturating_sub(1);
    let code = if i == 0 { st.engine } else { st.cars.get(i - 1).copied().unwrap_or(NONE) };
    let mut flags = 0u8;
    if electrified {
        flags |= flag::WIRES;
    }
    if i == 0 {
        flags |= flag::HEAD;
    }
    if i == last {
        flags |= flag::TAIL;
    }
    let engine = spec(st.engine);
    let (model, variant, palette, colour) = if code == TENDER {
        (Model::Tender, 0, engine.map(|s| s.palette).unwrap_or(0), st.livery)
    } else if let Some(sp) = spec(code) {
        let model = match sp.art {
            Art::Steam => Model::SteamLoco,
            Art::WoodCoach => Model::WoodCoach,
            Art::WoodVan => Model::WoodVan,
            Art::WoodOpen => Model::WoodOpen,
            Art::Diesel => Model::DieselLoco,
            Art::Coach => Model::Coach,
            Art::BoxVan => Model::BoxVan,
            Art::Tank => Model::Tank,
            Art::Flat => Model::Flat,
            Art::Hopper => Model::Hopper,
            Art::Electric => Model::ElecLoco,
            Art::Emu => {
                if i == 0 {
                    Model::EmuCab
                } else if i == last {
                    flags |= flag::REVERSED;
                    Model::EmuCab
                } else {
                    Model::EmuMid
                }
            }
        };
        // Passenger stock matches its engine; each freight wagon has its own
        // owner's colours (a mixed train).
        let wagon = matches!(sp.role, sim::fleet::Role::Wagon(_));
        let colour = if wagon { (hash(st.no as u32 * 7919 + i as u32 * 104_729) >> 7) as u8 & 3 } else { st.livery };
        (model, sp.variant, sp.palette, colour)
    } else {
        (Model::BoxVan, 0, 1, 0)
    };
    CarLook { model, livery: livery_code(colour, variant, palette, st.wear), flags }
}

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// B150 stage 2: what stands at the open emergency scenes — the cordon of
/// cones, tape and flares, the responders, the trolley with its covered
/// burden, the sweeper, the shattered glass and the town's memorials.
pub fn emergency(s: &sim::Sim) -> Vec<render::emergency::Item> {
    use render::emergency::Kind as K;
    use sim::emergency::ItemKind as I;
    // B123: the fireground's jets, steam and ladder work on the burning
    // building; the scene fits their heights to its drawn storeys.
    let bld = s.civics.fire.map(|f| (f.x, f.y));
    s.scene_items()
        .into_iter()
        .map(|i| render::emergency::Item {
            kind: match i.kind {
                I::Cone => K::Cone,
                I::Flare => K::Flare,
                I::Tape => K::Tape,
                I::Police => K::Police,
                I::Paramedic => K::Paramedic,
                I::Investigator => K::Investigator,
                I::Gurney => K::Gurney,
                I::Covered => K::Covered,
                I::Sweeper => K::Sweeper,
                I::Glass => K::Glass,
                I::Memorial => K::Memorial,
                I::Hydrant => K::Hydrant,
                I::Hose => K::Hose,
                I::Firefighter => K::Firefighter,
                I::FireOfficer => K::FireOfficer,
                I::Jet => K::Jet,
                I::Steam => K::Steam,
                I::Ladder => K::Ladder,
                I::Outrigger => K::Outrigger,
                I::Evacuee => K::Evacuee,
            },
            at: i.at,
            to: i.to,
            dir: i.dir,
            phase: i.phase,
            pose: i.pose,
            lift: i.lift,
            bld: if matches!(i.kind, I::Jet | I::Steam | I::Ladder | I::Evacuee) { bld } else { None },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_renderer_spaces_cars_as_the_sim_counts_them() {
        assert_eq!(render::trains::PITCH, sim::rail::UNIT_BACK);
    }

    /// B216: the renderer draws the airfield on the sim's rows.
    #[test]
    fn the_airfield_rows_agree() {
        use render::airfield as r;
        use sim::airfield as s;
        assert_eq!(r::TAXI_ROW, s::TAXI_ROW);
        assert_eq!(r::APRON_ROW, s::APRON_ROW);
        assert_eq!(r::STAND_TAIL, s::STAND_TAIL);
        assert_eq!(r::SERVICE_ROW, s::SERVICE_ROW);
        assert_eq!(r::TERMINAL_ROW, s::TERMINAL_ROW);
        assert_eq!(r::KERB_ROW, s::KERB_ROW);
        assert_eq!(r::PARK_ROW, s::PARK_ROW);
        assert_eq!(r::HOLD_NOSE, s::HOLD_NOSE);
    }
}
