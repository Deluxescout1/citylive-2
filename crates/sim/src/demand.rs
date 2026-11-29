//! B188 stage 3 (D173): what the railway carries, so trains are sized by
//! demand instead of by era.
//!
//! - **Passengers** follow the town's people (finished buildings' occupants),
//!   the hour (a morning and an evening rush, a quiet night) and the riders
//!   actually standing on the platform (T88). The demand sets how often a
//!   passenger train runs and how many sets are out (stage 4: the rest stand
//!   in the yard). A set always fills its platform (B58), so a village halt
//!   gets a short train now and then, a metropolis terminal a long set every
//!   minute at the rush.
//! - **Freight** is a list of flows between real places on the map: the farms'
//!   grain and their dairy/orchard produce, the works' goods and the coal they
//!   burn, the filling stations' fuel, the woods' timber, the port's
//!   containers and the town's mail. A freight train carries one flow, so its
//!   wagons match what it carries and where it is going.
//!
//! Time on the wallpaper: trains run on the transport clock (seconds of the
//! picture), not the city clock, which may run a month a day. One **service
//! hour** is [`SERVICE_HOUR`] seconds of transport clock: a train's load is the
//! demand per hour times its headway in service hours.
//!
//! Everything here is derived from the city (never saved): `Sim::refresh_demand`
//! rebuilds it once a sim day.

use crate::fleet::Cargo;
use crate::{Era, LotKind, Sim};
use map::{Crop, Kind, Prop};

/// Transport-clock seconds that stand for one hour of service.
pub const SERVICE_HOUR: f64 = 120.0;
/// Riders an hour per resident at the base hour (before the hour factor).
pub const RIDE_SHARE: f32 = 0.065;
/// Shortest and longest gaps between passenger trains (transport seconds).
pub const PAX_HEADWAY: (f64, f64) = (60.0, 480.0);
/// Shortest and longest gaps between freight trains.
pub const FREIGHT_HEADWAY: (f64, f64) = (90.0, 600.0);
/// Time a set spends off the picture between runs (turning round up the line,
/// crew change), in transport seconds: with the run itself it decides how many
/// sets a headway needs.
pub const LAYOVER: f64 = 180.0;
/// A flow smaller than this (tonnes per service hour) does not get a train.
pub const MIN_FLOW: f32 = 2.0;
/// Most sets of a kind the operator keeps.
pub const MAX_PAX_SETS: usize = 6;
pub const MAX_FREIGHT_SETS: usize = 4;

/// A freight flow: what, how much, from where to where.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    pub cargo: Cargo,
    /// Tonnes per service hour.
    pub tons: f32,
    /// The tile at the heart of the source (a field, the works, the port).
    pub at: (i32, i32),
    /// The source and the destination, for the feed and the report.
    pub from: &'static str,
    pub to: &'static str,
}

/// The railway's demand, rebuilt once a sim day.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Demand {
    /// The sim day it was built for (`None` = never).
    pub day: Option<i64>,
    /// Residents and workers in finished buildings.
    pub pop: u32,
    /// Freight flows, biggest first.
    pub flows: Vec<Flow>,
}

/// How busy an hour of the day is against the base hour: the two rush hours
/// (as the riders keep them, B186), the working day, the evening and the night.
pub fn hour_factor(hod: f64) -> f32 {
    let h = hod.rem_euclid(24.0);
    if (7.2..9.4).contains(&h) || (16.4..18.6).contains(&h) {
        2.2
    } else if (6.0..19.5).contains(&h) {
        1.0
    } else if (19.5..23.0).contains(&h) || (5.0..6.0).contains(&h) {
        0.5
    } else {
        0.15
    }
}

/// Riders an hour wanting the train: the town's share at this hour, plus the
/// people already waiting on the platform (each one is a rider the timetable
/// has not yet carried).
pub fn pax_per_hour(pop: u32, hod: f64, waiting: usize) -> f32 {
    pop as f32 * RIDE_SHARE * hour_factor(hod) + waiting as f32 * 3.0
}

/// Gap between passenger trains for a demand (transport seconds): a quiet line
/// runs a train every few minutes of the picture, a busy one every minute.
pub fn pax_headway(pax_h: f32) -> f64 {
    (1000.0 / (pax_h.max(0.5) as f64).sqrt()).clamp(PAX_HEADWAY.0, PAX_HEADWAY.1)
}

/// Gap between freight trains for the total of the flows.
pub fn freight_headway(tons_h: f32) -> f64 {
    (1400.0 / (tons_h.max(0.5) as f64).sqrt()).clamp(FREIGHT_HEADWAY.0, FREIGHT_HEADWAY.1)
}

/// Wagons for one freight run of a flow (3 to 8: the renderer carries eight
/// trailing units).
pub fn wagons_for(tons_h: f32, headway: f64, cap: u16) -> u8 {
    let load = tons_h as f64 * headway / SERVICE_HOUR;
    ((load / cap.max(1) as f64).ceil() as i64).clamp(3, 8) as u8
}

/// Sets needed to keep a headway: a set's run across the picture, its dwell
/// and its layover, over the gap between trains.
pub fn sets_needed(headway: f64, run: f64, max: usize) -> usize {
    (((run + LAYOVER) / headway.max(1.0)).ceil() as usize).clamp(1, max)
}

impl Demand {
    pub fn tons(&self) -> f32 {
        self.flows.iter().map(|f| f.tons).sum()
    }

    /// Pick a flow for a run, weighted by its size (`roll` in 0..1).
    pub fn pick(&self, roll: f32) -> Option<&Flow> {
        let total = self.tons();
        if total <= 0.0 {
            return None;
        }
        let mut acc = 0.0;
        for f in &self.flows {
            acc += f.tons / total;
            if roll < acc {
                return Some(f);
            }
        }
        self.flows.last()
    }
}

/// The phrase for the first train of a flow ("The first grain train left the
/// farms for the mills.").
pub fn first_flow_line(f: &Flow) -> String {
    let what = match f.cargo {
        Cargo::Goods => "goods train",
        Cargo::Mail => "mail train",
        Cargo::Coal => "coal train",
        Cargo::Grain => "grain train",
        Cargo::Oil => "fuel train",
        Cargo::Timber => "timber train",
        Cargo::Containers => "container train",
        Cargo::Chilled => "refrigerated train",
    };
    format!("The first {what} ran: loaded at {}, bound for {}.", f.from, f.to)
}

/// The bit in `Fleet::told` that marks a cargo's first train as told (above the
/// roster's bits).
pub fn told_bit(c: Cargo) -> u64 {
    1u64 << (48 + c as u32)
}

impl Sim {
    /// Rebuild the railway's demand (once a sim day; cheap: one pass over the
    /// lots and one over the map).
    pub(crate) fn refresh_demand(&mut self) {
        let day = (self.time / crate::fleet::DAY).floor() as i64;
        if self.rail.demand.day == Some(day) {
            return;
        }
        let era = self.era();
        let mut d = Demand { day: Some(day), pop: self.population(), flows: Vec::new() };
        // Sources on the map: fields by what they grow, and the woods.
        let (mut grain, mut chilled, mut trees) = ((0u32, 0i64, 0i64), (0u32, 0i64, 0i64), (0u32, 0i64, 0i64));
        for y in 0..self.map.h {
            for x in 0..self.map.w {
                let t = self.map.at(x, y);
                let bucket = match (t.kind, t.prop) {
                    (Kind::Field, _) => match map::crop_of(&t) {
                        Crop::Cereal | Crop::Maize | Crop::Paddy => Some(&mut grain),
                        Crop::Veg | Crop::Orchard | Crop::Vineyard | Crop::Pasture => Some(&mut chilled),
                        Crop::Track => None,
                    },
                    (_, Prop::Tree { .. }) => Some(&mut trees),
                    _ => None,
                };
                if let Some(b) = bucket {
                    b.0 += 1;
                    b.1 += x as i64;
                    b.2 += y as i64;
                }
            }
        }
        let centre = |b: (u32, i64, i64)| ((b.1 / b.0.max(1) as i64) as i32, (b.2 / b.0.max(1) as i64) as i32);
        if grain.0 > 0 {
            d.flows.push(Flow { cargo: Cargo::Grain, tons: grain.0 as f32 * 1.0, at: centre(grain), from: "the farms", to: "the mills" });
        }
        if chilled.0 > 0 {
            d.flows.push(Flow {
                cargo: Cargo::Chilled,
                tons: chilled.0 as f32 * 0.6,
                at: centre(chilled),
                from: "the dairies and orchards",
                to: "the city markets",
            });
        }
        // Timber comes out of the woods while the town is still building in
        // wood; a city buys its timber in, so the flow thins.
        if trees.0 > 0 {
            let share = if era <= Era::Town { 1.0 / 40.0 } else { 1.0 / 160.0 };
            d.flows.push(Flow { cargo: Cargo::Timber, tons: trees.0 as f32 * share, at: centre(trees), from: "the woods", to: "the sawmills" });
        }
        // The works make goods and burn coal (less coal once the grid is
        // electric); filling stations take fuel in; shops take goods in.
        let (mut works, mut works_at, mut fuel, mut shops) = (0f32, None, 0f32, 0f32);
        for l in self.lots.iter().filter(|l| l.finished()) {
            match l.kind {
                LotKind::Industry => {
                    works += (l.w * l.h) as f32 * l.storeys.max(1) as f32;
                    works_at.get_or_insert((l.x + l.w / 2, l.y + l.h / 2));
                }
                LotKind::GasStation => fuel += 1.0,
                LotKind::Store | LotKind::Shop | LotKind::Dealership => shops += 1.0,
                _ => {}
            }
        }
        let works_at = works_at.unwrap_or(self.founding);
        if works + shops > 0.0 {
            d.flows.push(Flow { cargo: Cargo::Goods, tons: works * 0.3 + shops * 0.5, at: works_at, from: "the works", to: "the shops and the country beyond" });
        }
        if works > 0.0 {
            let coal = if self.rail.electrified { 0.08 } else { 0.25 };
            d.flows.push(Flow { cargo: Cargo::Coal, tons: works * coal, at: works_at, from: "the collieries up the line", to: "the works" });
        }
        if fuel > 0.0 {
            d.flows.push(Flow { cargo: Cargo::Oil, tons: fuel * 8.0, at: self.founding, from: "the refinery", to: "the filling stations" });
        }
        if let Some(p) = self.rail.port {
            d.flows.push(Flow {
                cargo: Cargo::Containers,
                tons: (p.w * p.h) as f32 * 1.5,
                at: (p.x + p.w / 2, p.y + p.h / 2),
                from: "the port",
                to: "the inland depots",
            });
        }
        if d.pop >= 400 {
            d.flows.push(Flow { cargo: Cargo::Mail, tons: d.pop as f32 / 400.0, at: self.founding, from: "the post office", to: "the sorting office up the line" });
        }
        d.flows.retain(|f| f.tons >= MIN_FLOW);
        d.flows.sort_by(|a, b| b.tons.total_cmp(&a.tons));
        self.rail.demand = d;
    }

    /// Riders waiting on the platform now (T88).
    pub fn riders_waiting(&self) -> usize {
        self.rail.riders.list.iter().filter(|r| matches!(r.phase, crate::riders::Phase::Wait)).count()
    }

    /// Passenger demand now (riders an hour).
    pub fn pax_demand(&self) -> f32 {
        pax_per_hour(self.rail.demand.pop, self.hod(), self.riders_waiting())
    }

    /// Transport seconds for a set to cross the picture: the line at its
    /// speed and the platform dwell.
    pub(crate) fn line_run_secs(&self, speed: f32) -> f64 {
        let len: f32 = self.rail.line.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum();
        (len / speed.max(1.0)) as f64 + crate::rail::TRAIN_DWELL as f64
    }

    /// Sets the operator wants, by the day's peak demand: (passenger, freight).
    pub(crate) fn fleet_want(&self) -> (usize, usize) {
        let peak = pax_per_hour(self.rail.demand.pop, 8.0, 0);
        let pax = sets_needed(pax_headway(peak), self.line_run_secs(3.5), MAX_PAX_SETS);
        let tons = self.rail.demand.tons();
        let freight = if self.rail.demand.flows.is_empty() {
            0
        } else {
            sets_needed(freight_headway(tons), self.line_run_secs(2.8), MAX_FREIGHT_SETS)
        };
        (pax, freight)
    }
}
