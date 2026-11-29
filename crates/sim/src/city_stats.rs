//! The city statistics feed (B128, D118 §7, T21).
//!
//! One [`Sim`]-built snapshot every reader shows, so the settings page can
//! never drift from the sim's own books: `Sim::stats_snapshot()` builds
//! [`CityStats`] from the live state, and a small saved history
//! (`DaySample`, the last 30 sim days) feeds the trend charts.
//!
//! People counts stay sim counts here; a caller turns them into what a reader
//! is shown with [`crate::display_population`] (D117: ×100) and
//! [`crate::format_people`].

use crate::econ;
use crate::people::JobKind;
use crate::{LotKind, Sim};

/// One saved sim day of the town's vitals (B128). Written at the daily civic
/// step, right after the books settle, so a reload carries its own history and
/// the trend charts show the days the city actually lived.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DaySample {
    /// The sim day the sample was taken at.
    pub day: i32,
    /// The city's whole census that day: [`Sim::population`].
    pub population: u32,
    /// Homes capacity that day: [`Sim::residents`].
    pub residents: u32,
    /// The treasury after that day's books (sim credits).
    pub treasury: i64,
    /// The economy mood after that day (-1..1).
    pub mood: f32,
}

impl Default for DaySample {
    fn default() -> Self {
        DaySample { day: 0, population: 0, residents: 0, treasury: 0, mood: 0.0 }
    }
}

/// How many sim days the history window keeps (B128: 30-day trend charts; a
/// margin above 30 so a caller can chart `history.len()` directly).
pub const HISTORY_DAYS: usize = 30;

/// One employer of the town's census: who, what trade, and how many residents
/// hold jobs there.
#[derive(Clone, Debug, PartialEq)]
pub struct Employer {
    pub name: String,
    pub kind: JobKind,
    /// Residents of the roster working here.
    pub staff: u32,
    /// Seats the place holds (its `JobSlot` capacity).
    pub capacity: u32,
}

/// What the stats page (B128) renders, in the sim's own numbers. The settings
/// app displays exactly this — the parity test in `city_stats_tests.rs` reads
/// every field back against the live `Sim`, so the page cannot drift.
#[derive(Clone, Debug, PartialEq)]
pub struct CityStats {
    pub day: i32,
    /// The sim day of the last daily books (`econ.ledger`).
    pub books_day: i32,
    pub city_name: String,
    pub era_name: &'static str,

    // ---- demography ------------------------------------------------------
    /// Whole-city census ([`Sim::population`]); shown ×100 (D117).
    pub population: u32,
    /// Census of the homes ([`Sim::residents`]).
    pub residents: u32,
    /// Living roster by age group.
    pub children: u32,
    pub adults: u32,
    pub elders: u32,
    /// Working-age adults with a job, and the adults who want one.
    pub employed: u32,
    pub seeking: u32,
    /// Unemployment share of those who seek work (0..1).
    pub unemployment: f32,
    /// Seats the town's employers hold, and how many stand open.
    pub job_capacity: u32,
    pub job_free: u32,
    /// The largest employers, by staff on the roster (top eight).
    pub employers: Vec<Employer>,
    /// Households the books saw yesterday, and their medians.
    pub households: i32,
    pub median_income: f32,
    pub median_rent: f32,

    // ---- treasury: the books of the last day -----------------------------
    pub treasury: i64,
    /// The borrowing floor ([`econ::Econ::floor`]).
    pub floor: i64,
    /// 0 fine, 1 services deferred, 2 fleet growth thinned too.
    pub defer: u8,
    pub income_tax: i64,
    pub sales_tax: i64,
    pub property_tax: i64,
    pub fares: i64,
    pub revenue: i64,
    pub expense: i64,
    /// Police, fire, medical, transit, schools, parks, roads, other.
    pub expense_lines: [i64; 8],
    pub bailout_today: i64,
    pub wages_paid: i64,
    pub shop_revenue: i64,
    /// Rent, wage, goods and fare indices (1 = the founding's level).
    pub prices: econ::Prices,
    /// Economy mood (-1..1) and the few words it reads as.
    pub mood: f32,
    pub mood_word: &'static str,

    // ---- emergency services and public works -----------------------------
    /// Fires the city has fought since founding (saturating at the sim's own
    /// `u8` counter: a century-old city's total reads "over 250").
    pub fires_total: u32,
    /// Is a fire burning now (its crews fight it within the half hour, and it
    /// is always contained within three hours of the alarm).
    pub fire_now: bool,
    /// Minutes from alarm to the first engine out: the sim's own dispatch
    /// standard (600 s), quoted from the same constants the incident step
    /// runs on ([`crate::civics::FIRE_DISPATCH_SECS`]).
    pub fire_dispatch_minutes: u32,
    /// Hours from alarm to containment: the sim's [`crate::civics::FIRE_OUT`].
    pub fire_containment_hours: u32,
    /// Blackouts the grid has had since founding (same `u8` rule).
    pub blackouts_total: u32,
    pub blackout_now: bool,
    /// Crash scenes the police have attended since founding, and today's.
    pub crashes_total: u32,
    pub crashes_today: u32,

    // ---- transit ----------------------------------------------------------
    /// Train boardings since founding, today's, and in the rush hours.
    pub boardings_total: u32,
    pub boardings_today: u32,
    pub boardings_rush: u32,
    /// Out-of-town visitors the trains brought (total).
    pub visitors_total: u32,
    /// Services the city keeps: bus lines and their stops, tram stops.
    pub bus_lines: usize,
    pub bus_stops: usize,
    pub tram_stops: usize,
    /// The subway: open, and which stage the works stand at (0..4).
    pub subway_open: bool,
    pub subway_stage: u8,
    pub subway_stations: usize,
    /// The station building's tier (None = the town has no station yet).
    pub station_tier: Option<&'static str>,
    /// The main line runs electric (metro era).
    pub electrified: bool,

    // ---- history ----------------------------------------------------------
    /// The last [`HISTORY_DAYS`] sim days, oldest first.
    pub history: Vec<DaySample>,
}

/// The bases the "today" figures read against (B128): the cumulative counters
/// as they stood at the last sim-day roll-over. Saved (v25) with the history
/// so a reload mid-day keeps its day's books straight.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StatsBase {
    /// Train boardings at the roll-over (`rail.riders.stats.boarded`).
    pub boardings: u32,
    /// Crash scenes at the roll-over (`traffic.crashed`).
    pub crashes: u32,
}

/// The most history the save carries (the window plus the oldest sample).
const HISTORY_MAX: usize = HISTORY_DAYS;

/// The trade a place holds, in the plain noun the employers table reads
/// (B128).
fn job_word(k: JobKind) -> &'static str {
    match k {
        JobKind::None => "idle",
        JobKind::Office => "offices",
        JobKind::Factory => "factory",
        JobKind::Shop => "shops",
        JobKind::School => "school",
        JobKind::Farm => "farms",
        JobKind::Police => "police",
        JobKind::Firefighter => "fire",
        JobKind::Medical => "medical",
        JobKind::TransitDriver => "transit",
        JobKind::Sanitation => "sanitation",
        JobKind::Funeral => "funeral",
        JobKind::Airport => "airport",
        JobKind::Construction => "building crews",
    }
}

/// The employer's name, said the way the feed already says it: a firm by its
/// name, a shop by its founder's, a civic place by kind, a works by district.
fn employer_name(s: &Sim, lot: usize) -> Option<String> {
    let l = &s.lots[lot];
    if let Some(c) = s.company_at(l.x, l.y) {
        if !c.closed {
            return Some(c.name());
        }
    }
    match l.kind {
        LotKind::Landmark(k) => Some(format!("the {}", k.name())),
        LotKind::Shop | LotKind::Store => {
            let opened = s.econ.biz_at(l.x, l.y).map_or(0, |b| b.opened_day);
            Some(econ::shop_name(s.seed, l.x, l.y, opened))
        }
        LotKind::Industry => Some(format!(
            "a works in the {} district",
            s.district_at(l.x, l.y).name()
        )),
        LotKind::Office | LotKind::Tower => Some("an office block".into()),
        _ => None,
    }
}

impl Sim {
    /// Today's vitals, appended to the history at the daily civic step (B128).
    /// Runs right after the books settle, so a sample never reads a half-taken
    /// day. Keeps only the last [`HISTORY_MAX`] days, and rolls the "today"
    /// bases over with the day.
    pub(crate) fn stats_day(&mut self, day: i32) {
        // "Today" rolls over with the day: the bases catch the totals.
        self.stats_base.boardings = self.rail.riders.stats.boarded;
        self.stats_base.crashes = self.traffic.crashed;
        // One sample per sim day (a reload into a day already sampled keeps it).
        if let Some(last) = self.stats_history.last() {
            if last.day >= day {
                return;
            }
        }
        let sample = DaySample {
            day,
            population: self.population(),
            residents: self.residents(),
            treasury: self.econ.treasury,
            mood: self.civics.mood,
        };
        self.stats_history.push(sample);
        let excess = self.stats_history.len().saturating_sub(HISTORY_MAX);
        self.stats_history.drain(0..excess);
    }

    /// Everything the stats page renders (B128), from the live state.
    pub fn stats_snapshot(&self) -> CityStats {
        use crate::people::AgeGroup;

        // ---- the roster's census ----------------------------------------
        let mut children = 0u32;
        let mut adults = 0u32;
        let mut elders = 0u32;
        for p in self.people.list.iter().filter(|p| p.alive()) {
            match p.kind {
                AgeGroup::Child => children += 1,
                AgeGroup::Adult => adults += 1,
                AgeGroup::Elder => elders += 1,
            }
        }
        // ---- jobs ---------------------------------------------------------
        let (_homes, jobs) = self.people_slots();
        let js = self.people.job_stats(&jobs);
        // staff per employer (roster who works where), for the largest list.
        let mut staff_at: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
        for p in self.people.list.iter().filter(|p| p.alive() && p.kind == AgeGroup::Adult) {
            if let Some(door) = p.job {
                if let Some(slot) = jobs.iter().find(|j| j.door == door) {
                    *staff_at.entry(slot.lot).or_default() += 1;
                }
            }
        }
        let mut ranked: Vec<(u32, u32)> = staff_at.into_iter().collect();
        ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.truncate(8);
        let employers = ranked
            .into_iter()
            .filter_map(|(lot, staff)| {
                // The farms share one entry (u32::MAX): their seats are the
                // sum of every farm's slots.
                let (kind, capacity) = if lot == u32::MAX {
                    let kinds = jobs.iter().filter(|j| j.lot == u32::MAX).map(|j| j.kind).collect::<Vec<_>>();
                    let cap = jobs.iter().filter(|j| j.lot == u32::MAX).map(|j| j.capacity).sum();
                    (*kinds.first().unwrap_or(&crate::people::JobKind::Farm), cap)
                } else {
                    let j = jobs.iter().find(|j| j.lot == lot)?;
                    (j.kind, j.capacity)
                };
                Some(Employer {
                    name: if lot == u32::MAX {
                        "the surrounding farms".to_string()
                    } else {
                        employer_name(self, lot as usize)?
                    },
                    kind,
                    staff,
                    capacity,
                })
            })
            .collect();

        // ---- the books ------------------------------------------------------
        let e = self.economy_snapshot();
        // ---- the fire standard, from the incident step's own timings --------
        let (dispatch_min, contain_h) = self.fire_standards();
        // ---- transit --------------------------------------------------------
        let works = self.subway_works();
        let subway_open = works.map_or(false, |(st, _)| st >= 4);
        let subway_stage = works.map_or(0, |(st, _)| st);

        CityStats {
            day: self.days().floor() as i32,
            books_day: e.day,
            city_name: self.city_name.clone(),
            era_name: self.era().name(),

            population: self.population(),
            residents: self.residents(),
            children,
            adults,
            elders,
            employed: js.employed,
            seeking: js.seeking,
            unemployment: js.unemployment_rate(),
            job_capacity: js.capacity,
            job_free: js.free,
            employers,
            households: e.households,
            median_income: e.median_income,
            median_rent: e.median_rent,

            treasury: e.treasury,
            floor: e.floor,
            defer: e.defer,
            income_tax: e.income_tax,
            sales_tax: e.sales_tax,
            property_tax: e.property_tax,
            fares: e.fares,
            revenue: e.revenue,
            expense: e.expense,
            expense_lines: e.expense_lines,
            bailout_today: e.bailout_today,
            wages_paid: e.wages_paid,
            shop_revenue: e.shop_revenue,
            prices: e.prices,
            mood: self.civics.mood,
            mood_word: self.mood_word(),

            fires_total: self.civics.fires_seen as u32,
            fire_now: self.civics.fire.is_some(),
            fire_dispatch_minutes: dispatch_min,
            fire_containment_hours: contain_h,
            blackouts_total: self.civics.blackouts_seen as u32,
            blackout_now: self.civics.blackout.is_some(),
            crashes_total: self.traffic.crashed,
            crashes_today: self.traffic.crashed.saturating_sub(self.stats_base.crashes),

            boardings_total: self.rail.riders.stats.boarded,
            boardings_today: self
                .rail
                .riders
                .stats
                .boarded
                .saturating_sub(self.stats_base.boardings),
            boardings_rush: self.rail.riders.stats.rush_boarded,
            visitors_total: self.rail.riders.stats.visitors,
            bus_lines: self.rail.bus_lines.len(),
            bus_stops: self.rail.bus_lines.iter().map(|b| b.stops.len()).sum(),
            tram_stops: self.rail.tram_stops.len(),
            subway_open,
            subway_stage,
            subway_stations: self.rail.subway.as_ref().map_or(0, |s| s.stations.len()),
            station_tier: self.rail.station_build.as_ref().map(|b| b.kind.name()),
            electrified: self.rail.electrified,

            history: self.stats_history.clone(),
        }
    }
}

/// The B128 fields ride on [`Sim`](crate::Sim): `stats_base` (the day bases)
/// and `stats_history` (the daily samples). Both are saved (v25); the
/// cumulative counters live where the events are counted (the riders' and the
/// traffic counters, merged with the saved totals on load).

/// The job a trade reads as, for the jobs table (B128).
pub fn job_label(k: JobKind) -> &'static str {
    job_word(k)
}
