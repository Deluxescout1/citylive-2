//! B121 (D118 section 2): an economy the city runs on.
//!
//! Every finished shop, store, office, tower and works is a **business** with
//! a health score. Each sim day it earns revenue (shops from the real shop
//! trips of the residents' day plans; offices and works from a demand index
//! off the mood and the cycle), pays its staff by wage band, and so makes a
//! profit or a loss. Sustained losses close it (the boarded-up look, its staff
//! back in the job pool); sustained profits expand it (a floor, more seats) and
//! a recovering town lets a new tenant in. Households have wages for income
//! and rent by home quality; a district (an 8x8-tile cell) whose households do
//! well renovates sooner and one that does badly weathers, through the ageing
//! pass's mood. The city has a treasury: property, sales and income tax and
//! fares in, payroll, upkeep and fleets out. A deficit defers new services and
//! road works first, then thins fleet growth; running services keep running and
//! the treasury never goes under its borrowing floor.
//!
//! Everything runs once a sim day (`Sim::econ_day`), deterministic from the
//! world seed, the lot or resident and the day. State is saved in one
//! version-gated block (save v20). Nothing here is per frame.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};

use map::rng::hash2;

use crate::dayplan::{self, Place, Purpose};
use crate::landmarks::LandmarkKind;
use crate::people::{self, AgeGroup};
use crate::{District, Era, Lot, LotKind, Sim};

/// Daily pay by wage band (before the wage price index): low .. high.
pub const WAGE: [f32; 4] = [40.0, 58.0, 84.0, 120.0];
/// A pension, as a share of the second band's wage.
pub const PENSION: f32 = 0.30;
/// The share of what a household has left after rent and tax that goes to the shops.
pub const BUDGET_SHARE: f32 = 0.60;
/// Daily rent of an average home (before quality and the rent index).
pub const RENT_BASE: f32 = 15.0;
/// Tax rates: income on wages, sales on shop revenue, property per day on a
/// lot's value.
pub const TAX_INCOME: f32 = 0.15;
pub const TAX_SALES: f32 = 0.07;
pub const TAX_PROPERTY: f32 = 0.0035;
/// Fare for one ride (before the fare index).
pub const FARE_BASE: f32 = 1.2;
/// The founding grant covers the first fortnight: no deferrals before this day.
pub const GRACE_DAYS: i32 = 14;
/// A district cell is this many tiles on a side.
pub const HOOD: i32 = 8;

/// Days of a business's life it must lose money before it can close.
pub const CLOSE_AFTER_LOSS_DAYS: u8 = 8;
/// Days of profit before it may expand.
pub const EXPAND_AFTER_GAIN_DAYS: u8 = 6;
/// A new business has this long to find its trade before losses can close it.
pub const START_UP_DAYS: i32 = 24;
/// Days a closed business stands empty before a new tenant may move in.
pub const EMPTY_DAYS: i32 = 6;
/// A building shut this long wears weeds and litter (B121b); a reopened one keeps its fresh sign this long.
pub const LONG_EMPTY_DAYS: i32 = 12;
pub const FRESH_DAYS: i32 = 4;

/// Ledger indices (money lines, whole credits per day; one credit is one sim
/// resident's money, shown x100 per D117).
pub const M_INCOME_TAX: usize = 0;
pub const M_SALES_TAX: usize = 1;
pub const M_PROPERTY_TAX: usize = 2;
pub const M_FARES: usize = 3;
pub const M_REVENUE: usize = 4;
pub const M_POLICE: usize = 5;
pub const M_FIRE: usize = 6;
pub const M_MEDICAL: usize = 7;
pub const M_TRANSIT: usize = 8;
pub const M_SCHOOLS: usize = 9;
pub const M_PARKS: usize = 10;
pub const M_ROADS: usize = 11;
pub const M_OTHER: usize = 12;
pub const M_EXPENSE: usize = 13;
pub const M_BAILOUT: usize = 14;
pub const M_SHOP_REVENUE: usize = 15;
pub const M_WAGES: usize = 16;
pub const M_RENT: usize = 17;
pub const M_N: usize = 18;

/// Count indices.
pub const C_OPENED: usize = 0;
pub const C_CLOSED: usize = 1;
pub const C_LAID_OFF: usize = 2;
pub const C_EXPANDED: usize = 3;
pub const C_SHOP_TRIPS: usize = 4;
pub const C_CUT_TRIPS: usize = 5;
pub const C_OPEN_SHOPS: usize = 6;
pub const C_OPEN_OFFICES: usize = 7;
pub const C_OPEN_WORKS: usize = 8;
pub const C_SHUT_SHOPS: usize = 9;
pub const C_SHUT_OFFICES: usize = 10;
pub const C_SHUT_WORKS: usize = 11;
pub const C_HOUSEHOLDS: usize = 12;
pub const C_N: usize = 13;

/// B242/D181: what fuel actually costs where this city is — the figures the
/// gas station boards paint, with the currency, the unit and the date the
/// source published them (EIA, the EU Oil Bulletin, the UK statistics, NRCan,
/// or the bundled table offline).
///
/// The [`Prices`] below are relative indices that drift with the era; this is
/// an absolute from the real world, so it is a hook and not a part of the
/// simulation: nothing prices fuel with it today. When fuel costs do enter the
/// economy, read this instead of inventing a number.
pub fn real_fuel_prices() -> fuelprice::Sign {
    fuelprice::current()
}

/// The prices that drift (D118: "a small set, shown, and used in household
/// choices, not a market solver"). 1.0 is the first settlement's level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prices {
    pub rent: f32,
    pub wage: f32,
    pub goods: f32,
    pub fare: f32,
}

impl Prices {
    fn level(era: Era) -> f32 {
        match era {
            Era::Settlement => 1.0,
            Era::Village => 1.12,
            Era::Town => 1.35,
            Era::City => 1.7,
            Era::Metropolis => 2.1,
        }
    }
}

/// One business: a shop, office or works on a finished lot. Keyed by the lot's
/// anchor tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Biz {
    pub x: i32,
    pub y: i32,
    /// 0..1: how well it is doing.
    pub health: f32,
    pub closed: bool,
    pub closed_day: i32,
    /// Expansions taken (0..=3): seats +25 % each, and a firm's lit floors.
    pub grown: u8,
    /// Consecutive days of loss and of profit.
    pub loss_days: u8,
    pub gain_days: u8,
    /// Yesterday's revenue and costs (whole credits).
    pub rev: i32,
    pub cost: i32,
    /// Yesterday's staff.
    pub staff: u16,
    /// The day the current tenant opened.
    pub opened_day: i32,
    /// B121b: a ground-floor shop in a tower or mid-rise block (the building's own
    /// business, if it has one, is the entry with `front == false`).
    pub front: bool,
}

/// A district cell: how its households are doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hood {
    pub i: i32,
    pub j: i32,
    /// -1 (hard up) .. +1 (flourishing); the ageing pass reads it.
    pub prosper: f32,
    /// Income per resident per day (smoothed), and the mean household rent.
    pub income: f32,
    pub rent: f32,
    /// Share of those seeking work who have none.
    pub jobless: f32,
    pub residents: u16,
}

/// One day's books.
#[derive(Clone, Debug, PartialEq)]
pub struct Ledger {
    pub day: i32,
    pub money: [i64; M_N],
    pub counts: [i32; C_N],
    pub unemployment: f32,
    pub median_rent: f32,
    pub median_income: f32,
}

impl Default for Ledger {
    fn default() -> Self {
        Ledger { day: -1, money: [0; M_N], counts: [0; C_N], unemployment: 0.0, median_rent: 0.0, median_income: 0.0 }
    }
}

/// The economy's saved state.
#[derive(Clone, Debug, PartialEq)]
pub struct Econ {
    pub treasury: i64,
    pub prices: Prices,
    /// 0 fine, 1 new services and road works deferred, 2 fleet growth thinned too.
    pub defer: u8,
    pub day: i32,
    /// Smoothed daily spending (for the borrowing floor).
    pub exp_ema: f32,
    pub biz: Vec<Biz>,
    pub hoods: Vec<Hood>,
    pub ledger: Ledger,
    /// Totals since the city began.
    pub opened_total: u32,
    pub closed_total: u32,
    pub laid_off_total: u32,
    pub bailed_total: i64,
    pub last_shop_day: i32,
    pub last_office_day: i32,
}

impl Default for Econ {
    fn default() -> Self {
        Econ {
            treasury: 0,
            prices: Prices { rent: 1.0, wage: 1.0, goods: 1.0, fare: 1.0 },
            defer: 0,
            day: -1,
            exp_ema: 0.0,
            biz: Vec::new(),
            hoods: Vec::new(),
            ledger: Ledger::default(),
            opened_total: 0,
            closed_total: 0,
            laid_off_total: 0,
            bailed_total: 0,
            last_shop_day: -99,
            last_office_day: -99,
        }
    }
}

/// The trade a business is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trade {
    Shop,
    Office,
    Works,
}

/// B121b: towers and mid-rise blocks (four storeys or more) have a shop on the
/// ground floor, which real shop trips use and the books count.
pub fn has_front(l: &Lot) -> bool {
    if !l.finished() {
        return false;
    }
    // Every other tower and one block in five: a shop on every ground floor would
    // be a sea of shop units and not a high street.
    let h = hash2(l.x, l.y, 0xF40_17E5u64);
    (l.kind == LotKind::Tower && h < 0.5) || (l.kind == LotKind::Apartment && l.storeys >= 4 && h < 0.2)
}

/// The trade of a business entry (a ground-floor shop is a shop whatever the building).
pub fn biz_trade(b: &Biz, k: LotKind) -> Option<Trade> {
    if b.front {
        Some(Trade::Shop)
    } else {
        trade_of(k)
    }
}

/// A shop's name: the family and the trade, fixed by the tenant (lot and the day it
/// opened) so the feed and the chronicle can call it the same thing every time.
pub fn shop_name(seed: u64, x: i32, y: i32, opened_day: i32) -> String {
    const FAMILIES: [&str; 24] = [
        "Marlow", "Hartley", "Quinn", "Okafor", "Brandt", "Castellan", "Dunmore", "Ellery", "Fenwick", "Greaves", "Halloran",
        "Ismay", "Jarrow", "Kowalski", "Lindqvist", "Moreau", "Nakamura", "Ortega", "Pemberton", "Rasmussen", "Sorensen",
        "Tennant", "Vasquez", "Whitlock",
    ];
    const TRADES: [&str; 14] = [
        "bakery", "grocer", "chemist", "cafe", "bookshop", "hardware", "florist", "tailor", "butcher", "cobbler",
        "fishmonger", "newsagent", "haberdasher", "greengrocer",
    ];
    let h = hash2(x, y, seed ^ 0x5409_2B1D ^ (opened_day as u64).wrapping_mul(0x9E37_79B9));
    let h2 = hash2(y, x, seed ^ 0x77AA ^ (opened_day as u64));
    format!("{}'s {}", FAMILIES[(h * 24.0) as usize % 24], TRADES[(h2 * 14.0) as usize % 14])
}

pub fn trade_of(k: LotKind) -> Option<Trade> {
    match k {
        LotKind::Shop | LotKind::Store => Some(Trade::Shop),
        LotKind::Office | LotKind::Tower => Some(Trade::Office),
        LotKind::Industry => Some(Trade::Works),
        _ => None,
    }
}

/// A district cell's key for a tile.
pub fn hood_key(x: i32, y: i32) -> (i32, i32) {
    (x.div_euclid(HOOD), y.div_euclid(HOOD))
}

impl Econ {
    pub fn biz_at(&self, x: i32, y: i32) -> Option<&Biz> {
        self.biz.binary_search_by_key(&(x, y, false), |b| (b.x, b.y, b.front)).ok().map(|i| &self.biz[i])
    }

    /// The ground-floor shop of a tower or mid-rise block (B121b).
    pub fn front_at(&self, x: i32, y: i32) -> Option<&Biz> {
        self.biz.binary_search_by_key(&(x, y, true), |b| (b.x, b.y, b.front)).ok().map(|i| &self.biz[i])
    }

    pub fn is_closed(&self, x: i32, y: i32) -> bool {
        self.biz_at(x, y).is_some_and(|b| b.closed)
    }

    /// Seats added by expansion, as a multiplier in quarters.
    pub fn grown_at(&self, x: i32, y: i32) -> u8 {
        self.biz_at(x, y).map_or(0, |b| b.grown)
    }

    pub fn hood_at(&self, x: i32, y: i32) -> Option<&Hood> {
        let k = hood_key(x, y);
        self.hoods.binary_search_by_key(&k, |h| (h.i, h.j)).ok().map(|i| &self.hoods[i])
    }

    /// How the district round (x, y) is doing, -1 .. +1 (0 where nobody lives).
    pub fn prosper_at(&self, x: i32, y: i32) -> f32 {
        self.hood_at(x, y).map_or(0.0, |h| h.prosper)
    }

    /// The mood the ageing pass uses for a lot: the town's, pulled by its
    /// district's fortunes.
    pub fn local_mood(&self, x: i32, y: i32, mood: f32) -> f32 {
        if self.hoods.is_empty() {
            return mood;
        }
        (0.55 * mood + 1.1 * self.prosper_at(x, y)).clamp(-1.0, 1.0)
    }

    /// The lowest the treasury may go (a month of spending, never under 4 000).
    pub fn floor(&self) -> i64 {
        -((self.exp_ema as i64) * 30).max(4_000)
    }

    /// A number that changes when the picture of the city has to be redrawn
    /// for an economic reason.
    pub fn epoch(&self) -> u64 {
        let mut h = 0u64;
        for b in &self.biz {
            let look = self.look_of(b, true);
            h = h.wrapping_mul(31).wrapping_add(b.closed as u64 + 2 * b.grown as u64 + 8 * look as u64);
        }
        h
    }

    /// B121b: the ruin code a business's building wears for economic reasons.
    /// 12 shut, 14 shut a long time (weeds, litter), 15 reopened within a few
    /// days (fresh sign, lit panes), 16 a shop front doing well (awning,
    /// planters), 0 nothing. `retail` says the building has shop fronts
    /// (a shop, a store, or a tower/block with a ground-floor shop).
    pub fn look_of(&self, b: &Biz, retail: bool) -> u8 {
        if b.closed {
            return if self.day - b.closed_day >= LONG_EMPTY_DAYS { 14 } else { 12 };
        }
        if b.closed_day > 0 && self.day - b.opened_day <= FRESH_DAYS {
            return 15;
        }
        if retail && b.health > 0.72 && b.rev as f32 > b.cost as f32 * 1.05 {
            return 16;
        }
        0
    }

    pub fn look_at(&self, x: i32, y: i32, retail: bool) -> u8 {
        self.biz_at(x, y).map_or(0, |b| self.look_of(b, retail))
    }

    pub fn write(&self, w: &mut impl Write) -> io::Result<()> {
        let f = |w: &mut dyn Write, v: f32| w.write_all(&v.to_le_bytes());
        w.write_all(&self.treasury.to_le_bytes())?;
        for v in [self.prices.rent, self.prices.wage, self.prices.goods, self.prices.fare, self.exp_ema] {
            f(w, v)?;
        }
        w.write_all(&[self.defer])?;
        for v in [self.day, self.last_shop_day, self.last_office_day] {
            w.write_all(&v.to_le_bytes())?;
        }
        for v in [self.opened_total, self.closed_total, self.laid_off_total] {
            w.write_all(&v.to_le_bytes())?;
        }
        w.write_all(&self.bailed_total.to_le_bytes())?;
        w.write_all(&(self.biz.len() as u32).to_le_bytes())?;
        for b in &self.biz {
            w.write_all(&b.x.to_le_bytes())?;
            w.write_all(&b.y.to_le_bytes())?;
            f(w, b.health)?;
            w.write_all(&[b.closed as u8 | (b.front as u8) << 1, b.grown, b.loss_days, b.gain_days])?;
            w.write_all(&b.closed_day.to_le_bytes())?;
            w.write_all(&b.rev.to_le_bytes())?;
            w.write_all(&b.cost.to_le_bytes())?;
            w.write_all(&b.staff.to_le_bytes())?;
            w.write_all(&b.opened_day.to_le_bytes())?;
        }
        w.write_all(&(self.hoods.len() as u32).to_le_bytes())?;
        for h in &self.hoods {
            w.write_all(&h.i.to_le_bytes())?;
            w.write_all(&h.j.to_le_bytes())?;
            for v in [h.prosper, h.income, h.rent, h.jobless] {
                f(w, v)?;
            }
            w.write_all(&h.residents.to_le_bytes())?;
        }
        let l = &self.ledger;
        w.write_all(&l.day.to_le_bytes())?;
        for v in l.money {
            w.write_all(&v.to_le_bytes())?;
        }
        for v in l.counts {
            w.write_all(&v.to_le_bytes())?;
        }
        for v in [l.unemployment, l.median_rent, l.median_income] {
            f(w, v)?;
        }
        Ok(())
    }

    pub fn read(r: &mut impl Read) -> io::Result<Econ> {
        fn b8(r: &mut impl Read) -> io::Result<[u8; 8]> {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            Ok(b)
        }
        fn b4(r: &mut impl Read) -> io::Result<[u8; 4]> {
            let mut b = [0u8; 4];
            r.read_exact(&mut b)?;
            Ok(b)
        }
        fn b2(r: &mut impl Read) -> io::Result<[u8; 2]> {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            Ok(b)
        }
        let i64r = |r: &mut dyn Read| -> io::Result<i64> {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            Ok(i64::from_le_bytes(b))
        };
        let bad = |m: &'static str| io::Error::new(io::ErrorKind::InvalidData, m);
        let mut e = Econ::default();
        e.treasury = i64::from_le_bytes(b8(r)?);
        let fl = |r: &mut dyn Read| -> io::Result<f32> {
            let mut b = [0u8; 4];
            r.read_exact(&mut b)?;
            Ok(f32::from_le_bytes(b))
        };
        e.prices = Prices { rent: fl(r)?, wage: fl(r)?, goods: fl(r)?, fare: fl(r)? };
        e.exp_ema = fl(r)?;
        let mut d = [0u8; 1];
        r.read_exact(&mut d)?;
        e.defer = d[0];
        e.day = i32::from_le_bytes(b4(r)?);
        e.last_shop_day = i32::from_le_bytes(b4(r)?);
        e.last_office_day = i32::from_le_bytes(b4(r)?);
        e.opened_total = u32::from_le_bytes(b4(r)?);
        e.closed_total = u32::from_le_bytes(b4(r)?);
        e.laid_off_total = u32::from_le_bytes(b4(r)?);
        e.bailed_total = i64r(r)?;
        let n = u32::from_le_bytes(b4(r)?) as usize;
        if n > 200_000 {
            return Err(bad("too many businesses"));
        }
        for _ in 0..n {
            let x = i32::from_le_bytes(b4(r)?);
            let y = i32::from_le_bytes(b4(r)?);
            let health = fl(r)?;
            let mut fl4 = [0u8; 4];
            r.read_exact(&mut fl4)?;
            let closed_day = i32::from_le_bytes(b4(r)?);
            let rev = i32::from_le_bytes(b4(r)?);
            let cost = i32::from_le_bytes(b4(r)?);
            let staff = u16::from_le_bytes(b2(r)?);
            let opened_day = i32::from_le_bytes(b4(r)?);
            e.biz.push(Biz {
                x,
                y,
                health,
                closed: fl4[0] & 1 != 0,
                front: fl4[0] & 2 != 0,
                grown: fl4[1],
                loss_days: fl4[2],
                gain_days: fl4[3],
                closed_day,
                rev,
                cost,
                staff,
                opened_day,
            });
        }
        let n = u32::from_le_bytes(b4(r)?) as usize;
        if n > 100_000 {
            return Err(bad("too many districts"));
        }
        for _ in 0..n {
            let i = i32::from_le_bytes(b4(r)?);
            let j = i32::from_le_bytes(b4(r)?);
            let (prosper, income, rent, jobless) = (fl(r)?, fl(r)?, fl(r)?, fl(r)?);
            let residents = u16::from_le_bytes(b2(r)?);
            e.hoods.push(Hood { i, j, prosper, income, rent, jobless, residents });
        }
        e.ledger.day = i32::from_le_bytes(b4(r)?);
        for k in 0..M_N {
            e.ledger.money[k] = i64r(r)?;
        }
        for k in 0..C_N {
            e.ledger.counts[k] = i32::from_le_bytes(b4(r)?);
        }
        e.ledger.unemployment = fl(r)?;
        e.ledger.median_rent = fl(r)?;
        e.ledger.median_income = fl(r)?;
        Ok(e)
    }
}

/// What the stats page needs (T21 builds on it): one day's books and the state
/// of the town's money. Money is in sim credits; the page multiplies by 100.
#[derive(Clone, Debug, PartialEq)]
pub struct EconomySnapshot {
    pub day: i32,
    pub treasury: i64,
    pub floor: i64,
    pub defer: u8,
    pub prices: Prices,
    pub income_tax: i64,
    pub sales_tax: i64,
    pub property_tax: i64,
    pub fares: i64,
    pub revenue: i64,
    pub expense: i64,
    /// Police, fire, medical, transit, schools, parks, roads, other.
    pub expense_lines: [i64; 8],
    pub bailout_today: i64,
    pub bailed_total: i64,
    pub wages_paid: i64,
    pub shop_revenue: i64,
    pub households: i32,
    pub shop_trips: i32,
    /// Shop trips the unemployed gave up.
    pub shop_trips_cut: i32,
    pub open: [i32; 3],
    pub shut: [i32; 3],
    pub opened_today: i32,
    pub closed_today: i32,
    pub laid_off_today: i32,
    pub expanded_today: i32,
    pub opened_total: u32,
    pub closed_total: u32,
    pub unemployment: f32,
    pub median_rent: f32,
    pub median_income: f32,
    pub hoods: Vec<Hood>,
}

fn district_rent(d: District) -> f32 {
    match d {
        District::HighEnd => 1.7,
        District::Downtown => 1.25,
        District::European => 1.1,
        District::Core => 1.0,
        District::Suburb => 0.95,
        District::Industrial => 0.7,
    }
}

fn home_quality(l: &Lot) -> f32 {
    match l.kind {
        LotKind::LogCabin => 0.6,
        LotKind::House => 1.0,
        LotKind::Townhouse => 1.12,
        LotKind::Apartment => 0.82 + 0.02 * l.storeys.min(8) as f32,
        _ => 1.0,
    }
}

/// What a lot is worth (property tax base), before district and prices.
fn lot_value(l: &Lot) -> f32 {
    let area = (l.w * l.h).max(1) as f32;
    let s = l.storeys.max(1) as f32;
    match l.kind {
        LotKind::House | LotKind::LogCabin => 170.0 * area.sqrt() * 3.0,
        LotKind::Townhouse => 130.0 * area * s.min(3.0),
        LotKind::Apartment => 70.0 * area * s,
        LotKind::Shop | LotKind::Store => 115.0 * area * s,
        LotKind::Office => 125.0 * area * s,
        LotKind::Tower => 150.0 * area * s,
        LotKind::Industry => 60.0 * area * s,
        LotKind::Church | LotKind::Hall | LotKind::Landmark(_) | LotKind::Park | LotKind::Cemetery => 0.0,
        _ => 40.0 * area,
    }
}

fn district_value(d: District) -> f32 {
    match d {
        District::HighEnd => 1.6,
        District::Downtown => 1.3,
        District::European => 1.05,
        District::Core => 1.0,
        District::Suburb => 0.9,
        District::Industrial => 0.7,
    }
}

#[derive(Default, Clone, Copy)]
struct HoodAcc {
    residents: u32,
    income: f32,
    seekers: u32,
    jobless: u32,
    rent: f32,
    households: u32,
}

struct Household {
    home: (i32, i32),
    members: Vec<u32>,
    income: f32,
    rent: f32,
}

impl Sim {
    /// The books of the last day, for the stats page and the tests.
    pub fn economy_snapshot(&self) -> EconomySnapshot {
        let e = &self.econ;
        let l = &e.ledger;
        let m = &l.money;
        let c = &l.counts;
        EconomySnapshot {
            day: l.day,
            treasury: e.treasury,
            floor: e.floor(),
            defer: e.defer,
            prices: e.prices,
            income_tax: m[M_INCOME_TAX],
            sales_tax: m[M_SALES_TAX],
            property_tax: m[M_PROPERTY_TAX],
            fares: m[M_FARES],
            revenue: m[M_REVENUE],
            expense: m[M_EXPENSE],
            expense_lines: [m[M_POLICE], m[M_FIRE], m[M_MEDICAL], m[M_TRANSIT], m[M_SCHOOLS], m[M_PARKS], m[M_ROADS], m[M_OTHER]],
            bailout_today: m[M_BAILOUT],
            bailed_total: e.bailed_total,
            wages_paid: m[M_WAGES],
            shop_revenue: m[M_SHOP_REVENUE],
            households: c[C_HOUSEHOLDS],
            shop_trips: c[C_SHOP_TRIPS],
            shop_trips_cut: c[C_CUT_TRIPS],
            open: [c[C_OPEN_SHOPS], c[C_OPEN_OFFICES], c[C_OPEN_WORKS]],
            shut: [c[C_SHUT_SHOPS], c[C_SHUT_OFFICES], c[C_SHUT_WORKS]],
            opened_today: c[C_OPENED],
            closed_today: c[C_CLOSED],
            laid_off_today: c[C_LAID_OFF],
            expanded_today: c[C_EXPANDED],
            opened_total: e.opened_total,
            closed_total: e.closed_total,
            unemployment: l.unemployment,
            median_rent: l.median_rent,
            median_income: l.median_income,
            hoods: e.hoods.clone(),
        }
    }

    /// New services (a school, a station, a hospital) and road works wait while
    /// the treasury is in deficit.
    pub fn defers_services(&self) -> bool {
        self.econ.defer >= 1
    }

    /// The share of the street's traffic cap the fleet may grow to: thinned only
    /// in a deep deficit.
    pub fn fleet_growth_factor(&self) -> f32 {
        if self.econ.defer >= 2 {
            0.85
        } else {
            1.0
        }
    }

    /// Keep one business record per finished shop, office and works, and one
    /// ground-floor shop per tower or mid-rise block (B121b).
    fn econ_sync_biz(&mut self, day: i32) {
        let seed = self.seed;
        let mut want: Vec<(i32, i32, bool)> = Vec::new();
        for l in self.lots.iter().filter(|l| l.finished()) {
            if trade_of(l.kind).is_some() {
                want.push((l.x, l.y, false));
            }
            if has_front(l) {
                want.push((l.x, l.y, true));
            }
        }
        want.sort_unstable();
        want.dedup();
        let old = std::mem::take(&mut self.econ.biz);
        let mut oi = 0usize;
        let mut out: Vec<Biz> = Vec::with_capacity(want.len());
        for &(x, y, front) in &want {
            while oi < old.len() && (old[oi].x, old[oi].y, old[oi].front) < (x, y, front) {
                oi += 1;
            }
            if oi < old.len() && (old[oi].x, old[oi].y, old[oi].front) == (x, y, front) {
                out.push(old[oi].clone());
            } else {
                // A new building: a tenant with a start in life that depends on
                // the lot (some places are just better placed).
                let h = hash2(x, y, seed ^ 0xB121 ^ front as u64 * 0x51);
                out.push(Biz {
                    x,
                    y,
                    health: 0.55 + 0.25 * h,
                    closed: false,
                    closed_day: 0,
                    grown: 0,
                    loss_days: 0,
                    gain_days: 0,
                    rev: 0,
                    cost: 0,
                    staff: 0,
                    opened_day: day,
                    front,
                });
            }
        }
        self.econ.biz = out;
    }

    /// The day's economy: prices, revenue, wages, profit and loss, households,
    /// districts, the budget. Called once a sim day from `civics_day`, after the
    /// mood has moved.
    pub(crate) fn econ_day(&mut self, day: i32) {
        if self.lots.len() < 12 {
            return;
        }
        let t0 = std::time::Instant::now();
        self.econ_day_inner(day);
        self.econ_last_us = t0.elapsed().as_micros() as u64;
    }

    fn econ_day_inner(&mut self, day: i32) {
        let seed = self.seed;
        let mood = self.civics.mood;
        let era = self.era();
        let first = self.econ.day < 0;
        // ---- prices -----------------------------------------------------
        {
            let lvl = Prices::level(era);
            let mean_p = if self.econ.hoods.is_empty() {
                0.0
            } else {
                self.econ.hoods.iter().map(|h| h.prosper).sum::<f32>() / self.econ.hoods.len() as f32
            };
            let t = Prices {
                wage: lvl * (1.0 + 0.07 * mood),
                goods: lvl * (1.0 + 0.05 * mood),
                fare: lvl * 0.92,
                rent: lvl * (1.0 + 0.10 * mood + 0.10 * mean_p),
            };
            let p = &mut self.econ.prices;
            if first {
                *p = t;
            } else {
                p.wage += (t.wage - p.wage) * 0.05;
                p.goods += (t.goods - p.goods) * 0.05;
                p.fare += (t.fare - p.fare) * 0.03;
                p.rent += (t.rent - p.rent) * 0.05;
            }
        }
        let prices = self.econ.prices;
        self.econ_sync_biz(day);
        if first {
            self.econ.treasury = 1_500;
        }
        self.econ.day = day;

        let (_homes, jobs) = self.people_slots();
        // ---- lookups ----------------------------------------------------
        let mut band_at: BTreeMap<(i32, i32), (u8, people::JobKind, u32)> = BTreeMap::new();
        for j in &jobs {
            band_at.insert(j.door, (j.wage_band, j.kind, j.lot));
        }
        let mut home_lot: BTreeMap<(i32, i32), usize> = BTreeMap::new();
        for (i, l) in self.lots.iter().enumerate() {
            if l.finished()
                && matches!(l.kind, LotKind::House | LotKind::LogCabin | LotKind::Townhouse | LotKind::Apartment)
            {
                home_lot.insert(people::door_tile(l), i);
            }
        }
        let mut biz_of_door: BTreeMap<(i32, i32), usize> = BTreeMap::new();
        let mut biz_lot: Vec<usize> = Vec::with_capacity(self.econ.biz.len());
        {
            let by_anchor: BTreeMap<(i32, i32), usize> =
                self.lots.iter().enumerate().filter(|(_, l)| l.finished()).map(|(i, l)| ((l.x, l.y), i)).collect();
            for (bi, b) in self.econ.biz.iter().enumerate() {
                let li = by_anchor.get(&(b.x, b.y)).copied().unwrap_or(0);
                biz_lot.push(li);
                if !b.front {
                    biz_of_door.insert(people::door_tile(&self.lots[li]), bi);
                }
            }
        }
        // ---- the households and their pay -----------------------------------
        let nb = self.econ.biz.len();
        let mut staff = vec![0u32; nb];
        let mut wage_bill = vec![0f32; nb];
        let mut hh_index: BTreeMap<((i32, i32), u8), usize> = BTreeMap::new();
        let mut hhs: Vec<Household> = Vec::new();
        let mut civic_payroll = 0f32;
        let mut payroll_by_lot: BTreeMap<u32, (f32, u32)> = BTreeMap::new();
        let mut wages_total = 0f32;
        let mut seekers = 0u32;
        let mut jobless_n = 0u32;
        let mut who_jobless = vec![false; self.people.list.len()];
        let mut riders = 0u32;
        let has_bus = !self.rail.bus_lines.is_empty() || self.has_landmark(LandmarkKind::Station);
        for (id, p) in self.people.list.iter().enumerate() {
            if !p.alive() {
                continue;
            }
            let Some(home) = p.home else { continue };
            let hk = (home, p.last);
            let hi = *hh_index.entry(hk).or_insert_with(|| {
                hhs.push(Household { home, members: Vec::new(), income: 0.0, rent: 0.0 });
                hhs.len() - 1
            });
            hhs[hi].members.push(id as u32);
            let mut pay = 0f32;
            if p.kind == AgeGroup::Adult {
                let seeks = self.people.wants_work(id as u32);
                if seeks {
                    seekers += 1;
                }
                match p.job.and_then(|d| band_at.get(&d).map(|v| (d, *v))) {
                    Some((d, (band, _k, lot))) => {
                        pay = WAGE[band as usize & 3] * prices.wage;
                        wages_total += pay;
                        if lot == u32::MAX {
                            // farm hands are paid by nobody we track
                        } else if let Some(&bi) = biz_of_door.get(&d) {
                            staff[bi] += 1;
                            wage_bill[bi] += pay;
                        } else {
                            civic_payroll += pay;
                            {
                                let e = payroll_by_lot.entry(lot).or_insert((0.0, 0));
                                e.0 += pay;
                                e.1 += 1;
                            }
                        }
                        // The way to work: transit for the long walk without a car.
                        if has_bus {
                            let far = ((home.0 - d.0).abs() + (home.1 - d.1).abs()) >= 12;
                            let car = self.people.car_mode.get(id).copied().unwrap_or(false);
                            if far && !car {
                                riders += 1;
                            }
                        }
                    }
                    None => {
                        if seeks && !self.people.walkers.contains(&(id as u32)) {
                            jobless_n += 1;
                            who_jobless[id] = true;
                        }
                    }
                }
            } else if p.kind == AgeGroup::Elder {
                pay = WAGE[1] * PENSION * prices.wage;
            }
            hhs[hi].income += pay;
        }
        let unemployment = if seekers == 0 { 0.0 } else { jobless_n as f32 / seekers as f32 };

        // ---- rent -------------------------------------------------------------
        let mut rents: Vec<f32> = Vec::with_capacity(hhs.len());
        let mut incomes: Vec<f32> = Vec::with_capacity(hhs.len());
        let mut rent_total = 0f64;
        for h in hhs.iter_mut() {
            let (q, d) = match home_lot.get(&h.home) {
                Some(&li) => {
                    let l = &self.lots[li];
                    (home_quality(l), self.district_at(l.x, l.y))
                }
                None => (0.8, District::Core),
            };
            let hp = self.econ.prosper_at(h.home.0, h.home.1);
            h.rent = RENT_BASE * q * district_rent(d) * (1.0 + 0.25 * hp) * prices.rent;
            rents.push(h.rent);
            incomes.push(h.income / h.members.len().max(1) as f32);
            rent_total += h.rent as f64;
        }
        let median = |v: &mut Vec<f32>| -> f32 {
            if v.is_empty() {
                return 0.0;
            }
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            v[v.len() / 2]
        };
        let median_rent = median(&mut rents);
        let median_income = median(&mut incomes);

        // ---- shop trips -> shop revenue -----------------------------------------
        let shops: Vec<(usize, (i32, i32))> = self
            .econ
            .biz
            .iter()
            .enumerate()
            .filter(|(bi, b)| !b.closed && biz_trade(b, self.lots[biz_lot[*bi]].kind) == Some(Trade::Shop))
            .map(|(bi, _)| (bi, people::door_tile(&self.lots[biz_lot[bi]])))
            .collect();
        let mut near: BTreeMap<(i32, i32), [Option<usize>; 3]> = BTreeMap::new();
        let mut shop_rev = vec![0f32; nb];
        let mut shop_trips = 0i32;
        let mut cut_trips = 0i32;
        let plan_day = self.plan_day() - 1;
        let weekday = (plan_day + 3).rem_euclid(7) as u32;
        let mut sales_total = 0f32;
        for h in hhs.iter() {
            let inc_tax = TAX_INCOME * h.income;
            // The household's shop money for the day: a share of what is left
            // after rent and tax, spread over the shop trips its members plan.
            let budget = BUDGET_SHARE * (h.income - h.rent - inc_tax).max(0.0);
            let cell = hood_key(h.home.0, h.home.1);
            let pick = *near.entry(cell).or_insert_with(|| {
                let mut v: Vec<(i32, usize)> = shops
                    .iter()
                    .map(|&(bi, d)| ((d.0 - h.home.0).abs() + (d.1 - h.home.1).abs(), bi))
                    .filter(|&(dist, _)| dist <= 70)
                    .collect();
                v.sort_unstable();
                let mut a = [None; 3];
                for (k, &(_, bi)) in v.iter().take(3).enumerate() {
                    a[k] = Some(bi);
                }
                a
            });
            let mut trips: Vec<u32> = Vec::new();
            for &id in &h.members {
                let p = &self.people.list[id as usize];
                if p.age < 3 {
                    continue;
                }
                let car = self.people.car_mode.get(id as usize).copied().unwrap_or(false);
                let pl = dayplan::plan(seed, id, plan_day, p, weekday, car, true);
                for t in pl.as_slice() {
                    if t.purpose == Purpose::Shop && t.from == Place::Home {
                        trips.push(id);
                    }
                }
            }
            if trips.is_empty() {
                continue;
            }
            let per_trip = budget / trips.len() as f32;
            for (k, &id) in trips.iter().enumerate() {
                // An unemployed household shops less.
                if who_jobless[id as usize] && dayplan::roll(seed, id, plan_day, 0xEC0 + k as u32) < 0.6 {
                    cut_trips += 1;
                    continue;
                }
                shop_trips += 1;
                let r = dayplan::roll(seed, id, plan_day, 0xEC1 + k as u32);
                let order = if r < 0.55 { [0, 1, 2] } else if r < 0.85 { [1, 0, 2] } else { [2, 1, 0] };
                if let Some(bi) = order.iter().filter_map(|&k| pick[k]).next() {
                    shop_rev[bi] += per_trip;
                    sales_total += per_trip;
                }
            }
        }

        // ---- each business's day -------------------------------------------------
        let smog = self.civics.smog;
        let mut lines: Vec<String> = Vec::new();
        let mut opened = 0i32;
        let mut closed_n = 0i32;
        let mut laid = 0i32;
        let mut expanded = 0i32;
        let mut ev: Vec<(usize, u8)> = Vec::new(); // (biz, 1 closed 2 expanded 3 reopened)
        let mut crowded = 0f32;
        let mut crowd_n = 0f32;
        for bi in 0..nb {
            let li = biz_lot[bi];
            let l = &self.lots[li];
            let Some(trade) = biz_trade(&self.econ.biz[bi], l.kind) else { continue };
            let b = &self.econ.biz[bi];
            if b.closed {
                // The empty building: a new tenant may come in a recovery.
                let p = self.econ.prosper_at(b.x, b.y);
                if day - b.closed_day >= if trade == Trade::Shop { EMPTY_DAYS / 2 } else { EMPTY_DAYS }
                    && mood > 0.0
                    && p > -0.5
                    && dayplan::roll(seed, (b.x * 31 + b.y) as u32, day as i64, 0xEC2) < 0.10 * (1.0 + 2.0 * unemployment)
                {
                    ev.push((bi, 3));
                }
                continue;
            }
            let area = (l.w * l.h).max(1) as f32;
            let overhead = if b.front {
                // A shop unit on the ground floor: a small shop's rent and its clerks.
                (20.0 + 2.0 * WAGE[0] * prices.wage / prices.rent.max(0.1)) * prices.rent
            } else {
                (8.0 + 2.2 * area + 1.0 * l.storeys as f32) * prices.rent
            };
            let wages = wage_bill[bi];
            let cost = wages + overhead;
            let edge = (hash2(b.x, b.y, seed ^ 0xED6E) - 0.45) * 0.5;
            let local = self.econ.prosper_at(b.x, b.y);
            let dem = (mood * 0.8 + 0.3 * local + edge).clamp(-1.0, 1.0);
            let bank = self.company_at(b.x, b.y).is_some_and(|c| c.is_bank());
            let rev = match trade {
                // A shop's takings, by where it stands and how it is kept: some
                // of the same street's shops take more than their neighbours.
                Trade::Shop => shop_rev[bi] * (0.72 + 0.56 * hash2(b.x, b.y, seed ^ 0x5409)),
                Trade::Office => cost * (1.02 + 0.62 * if bank { dem * 0.5 } else { dem }),
                Trade::Works => cost * (1.06 + 0.66 * dem - 0.08 * smog),
            };
            if trade == Trade::Shop && cost > 0.0 {
                crowded += rev / cost;
                crowd_n += 1.0;
            }
            let margin = ((rev - cost) / cost.max(1.0)).clamp(-0.5, 0.5);
            let b = &mut self.econ.biz[bi];
            b.rev = rev as i32;
            b.cost = cost as i32;
            b.staff = staff[bi] as u16;
            b.health = (b.health + margin * if margin < 0.0 { 0.24 } else { 0.12 }).clamp(0.0, 1.0);
            if margin < 0.0 {
                b.loss_days = b.loss_days.saturating_add(1);
                b.gain_days = 0;
            } else {
                b.gain_days = b.gain_days.saturating_add(1);
                b.loss_days = 0;
            }
            if b.loss_days >= CLOSE_AFTER_LOSS_DAYS && b.health < 0.15 && day - b.opened_day >= START_UP_DAYS {
                ev.push((bi, 1));
            } else if b.gain_days >= EXPAND_AFTER_GAIN_DAYS
                && b.health > 0.8
                && b.grown < 3
                && dayplan::roll(seed, (b.x * 31 + b.y) as u32, day as i64, 0xEC3) < 0.3
            {
                ev.push((bi, 2));
            } else if b.health < 0.45 && b.grown > 0 && b.loss_days >= 3 {
                b.grown -= 1;
            }
        }
        // A town does not shut its doors all in one day: at most about one in
        // sixteen of the businesses still trading may close on a day, the
        // weakest first.
        {
            let open_now = self.econ.biz.iter().filter(|b| !b.closed).count();
            let cap = (open_now / 16).max(1);
            let mut closers: Vec<(f32, usize)> =
                ev.iter().filter(|e| e.1 == 1).map(|e| (self.econ.biz[e.0].health, e.0)).collect();
            if closers.len() > cap {
                closers.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
                let keep: Vec<usize> = closers.iter().take(cap).map(|c| c.1).collect();
                ev.retain(|e| e.1 != 1 || keep.contains(&e.0));
            }
        }
        for (bi, what) in ev {
            let (x, y, lk, st) = {
                let b = &self.econ.biz[bi];
                (b.x, b.y, self.lots[biz_lot[bi]].kind, b.staff)
            };
            let trade = biz_trade(&self.econ.biz[bi], lk);
            match what {
                1 => {
                    let b = &mut self.econ.biz[bi];
                    b.closed = true;
                    b.closed_day = day;
                    b.grown = 0;
                    b.loss_days = 0;
                    b.gain_days = 0;
                    closed_n += 1;
                    laid += st as i32;
                    self.econ.closed_total += 1;
                    self.econ.laid_off_total += st as u32;
                    lines.push(match (trade, self.company_at(x, y)) {
                        (_, Some(c)) if c.is_bank() => format!("the {} has failed; its doors are shut", c.name()),
                        (_, Some(c)) => format!("{} closes its offices", c.name()),
                        (Some(Trade::Shop), _) => format!(
                            "{} closes: the shutters stay down",
                            shop_name(self.seed, x, y, self.econ.biz[bi].opened_day)
                        ),
                        (Some(Trade::Works), _) => "a works closes its gates and lays off its hands".to_string(),
                        _ => "an office closes".to_string(),
                    });
                }
                2 => {
                    let b = &mut self.econ.biz[bi];
                    b.grown += 1;
                    b.gain_days = 0;
                    expanded += 1;
                    if let Some(c) = self.civics.companies.iter().find(|c| c.hq == (x, y)) {
                        lines.push(format!("{} takes another floor: business is good", c.name()));
                    }
                }
                _ => {
                    let b = &mut self.econ.biz[bi];
                    b.closed = false;
                    b.health = 0.5;
                    b.loss_days = 0;
                    b.gain_days = 0;
                    b.opened_day = day;
                    opened += 1;
                    self.econ.opened_total += 1;
                    if trade == Some(Trade::Shop) {
                        let nm = shop_name(self.seed, x, y, day);
                        lines.push(if self.econ.biz[bi].front {
                            format!("{nm} opens on the ground floor of a new block")
                        } else {
                            format!("{nm} opens its shutters on the high street")
                        });
                    } else if trade == Some(Trade::Works) {
                        lines.push("a works under new owners opens its gates".to_string());
                    }
                }
            }
        }
        // The feed is not a ledger: a named firm's news always goes out, the
        // anonymous shops' and works' only now and then, one line a day.
        let named: Vec<String> = lines.iter().filter(|l| !l.starts_with("a works") && !l.starts_with("an office")).cloned().collect();
        let generic = day % 4 == 0;
        for l in lines.into_iter().filter(|l| named.contains(l) || generic).take(1) {
            self.civic_line(l);
        }
        // Offices and towers carry a named firm: its fortunes are the business's.
        self.econ_sync_companies(day);

        // ---- new businesses on free lots -----------------------------------------------
        let shop_heat = if crowd_n > 0.0 { crowded / crowd_n } else { 0.0 };
        let open_shops = shops.len() as i32;
        let residents = self.residents() as i32;
        if self.lots.len() >= 40 && mood > 0.0 && era >= Era::Village {
            let e = &self.econ;
            if (shop_heat > 1.12 || (open_shops as u32) * crate::forever::SHOP_RESIDENTS < residents as u32) && day - e.last_shop_day >= 5 && open_shops < residents / 18 + 3 && self.place_civic(LotKind::Shop) {
                self.econ.last_shop_day = day;
                opened += 1;
                self.econ.opened_total += 1;
            }
            let e = &self.econ;
            if mood > 0.2 && era >= Era::Town && day - e.last_office_day >= 8 && wages_total > 0.0 {
                let offices_ok = e.biz.iter().filter(|b| !b.front && !b.closed && b.health > 0.7).count();
                let offices = e.biz.iter().filter(|b| !b.front && !b.closed).count().max(1);
                if offices_ok * 10 >= offices * 7 && self.place_civic(LotKind::Office) {
                    self.econ.last_office_day = day;
                    opened += 1;
                    self.econ.opened_total += 1;
                }
            }
        }

        // ---- districts ---------------------------------------------------------------------
        let mut acc: BTreeMap<(i32, i32), HoodAcc> = BTreeMap::new();
        for h in hhs.iter() {
            let a = acc.entry(hood_key(h.home.0, h.home.1)).or_default();
            a.households += 1;
            a.residents += h.members.len() as u32;
            a.income += h.income;
            a.rent += h.rent;
            for &id in &h.members {
                let p = &self.people.list[id as usize];
                if p.kind == AgeGroup::Adult && self.people.wants_work(id) {
                    a.seekers += 1;
                    if who_jobless[id as usize] {
                        a.jobless += 1;
                    }
                }
            }
        }
        // A district does well or badly against the town it is in: its income per
        // resident against the town's, its joblessness against the town's.
        let (all_inc, all_res) = acc.values().fold((0f32, 0u32), |(i, r), a| (i + a.income, r + a.residents));
        let ref_pc = (all_inc / all_res.max(1) as f32).max(1.0);
        let ref_jobless = unemployment;
        let old: BTreeMap<(i32, i32), Hood> = self.econ.hoods.iter().map(|h| ((h.i, h.j), *h)).collect();
        let mut hoods: Vec<Hood> = Vec::with_capacity(acc.len());
        for (&(i, j), a) in acc.iter() {
            let prev = old.get(&(i, j)).copied();
            let inc_pc = a.income / a.residents.max(1) as f32;
            let jobless = if a.seekers == 0 { 0.0 } else { a.jobless as f32 / a.seekers as f32 };
            let burden = (a.rent / a.income.max(1.0)).clamp(0.0, 2.0);
            let target = if a.residents < 3 {
                0.0
            } else {
                (1.5 * (inc_pc / ref_pc - 1.0) - 1.5 * (jobless - ref_jobless - 0.02) - 0.8 * (burden - 0.4).max(0.0)).clamp(-1.0, 1.0)
            };
            let (p0, i0, r0, j0) = prev.map_or((0.0, inc_pc, a.rent / a.households.max(1) as f32, jobless), |h| (h.prosper, h.income, h.rent, h.jobless));
            let k = if prev.is_some() { 0.12 } else { 1.0 };
            hoods.push(Hood {
                i,
                j,
                prosper: p0 + (target - p0) * k,
                income: i0 + (inc_pc - i0) * 0.3,
                rent: r0 + (a.rent / a.households.max(1) as f32 - r0) * 0.3,
                jobless: j0 + (jobless - j0) * 0.3,
                residents: a.residents.min(65_535) as u16,
            });
        }
        self.econ.hoods = hoods;

        // ---- the city's budget --------------------------------------------------------------
        let mut m = [0i64; M_N];
        let price_lvl = prices.wage;
        let mut property = 0f32;
        let mut parks = 0f32;
        let mut cemeteries = 0f32;
        for l in self.lots.iter().filter(|l| l.finished()) {
            let v = lot_value(l);
            if v > 0.0 {
                let d = self.district_at(l.x, l.y);
                property += v * district_value(d) * (1.0 + 0.3 * self.econ.prosper_at(l.x, l.y)) * prices.rent;
            }
            match l.kind {
                LotKind::Park => parks += 1.0,
                LotKind::Cemetery => cemeteries += 1.0,
                _ => {}
            }
        }
        m[M_PROPERTY_TAX] = (property * TAX_PROPERTY) as i64;
        m[M_INCOME_TAX] = (wages_total * TAX_INCOME) as i64;
        m[M_SALES_TAX] = (sales_total * TAX_SALES) as i64;
        m[M_FARES] = (riders as f32 * 0.4 * 2.0 * FARE_BASE * prices.fare) as i64;
        m[M_REVENUE] = m[M_INCOME_TAX] + m[M_SALES_TAX] + m[M_PROPERTY_TAX] + m[M_FARES];
        // Expenses: the staffed buildings' payroll and upkeep, the fleets.
        let mut line = [0f32; 8];
        let res = self.people.living() as f32;
        for (lot, &(pay, n)) in payroll_by_lot.iter() {
            // The city funds each building's working complement; a stadium's or
            // a museum's other hands are paid out of its own takings.
            let kind = self.lots.get(*lot as usize).map(|l| l.kind);
            let complement = match kind {
                Some(LotKind::Landmark(LandmarkKind::PoliceStation)) => 4.0 + res / 40.0,
                Some(LotKind::Landmark(LandmarkKind::FireStation)) => 4.0 + res / 50.0,
                // B123: a volunteer company is paid a retainer, not a wage.
                Some(LotKind::Landmark(LandmarkKind::FireShed)) => 1.0,
                Some(LotKind::Landmark(LandmarkKind::Hospital)) => 8.0 + res / 25.0,
                Some(LotKind::Landmark(LandmarkKind::School)) => 5.0 + res / 35.0,
                Some(LotKind::Landmark(LandmarkKind::Station)) => 3.0 + res / 90.0,
                _ => 2.0 + res / 250.0,
            };
            let pay = pay * (complement / n.max(1) as f32).min(1.0);
            let k = match kind {
                Some(LotKind::Landmark(LandmarkKind::PoliceStation)) => 0,
                Some(LotKind::Landmark(LandmarkKind::FireStation | LandmarkKind::FireShed)) => 1,
                Some(LotKind::Landmark(LandmarkKind::Hospital)) => 2,
                Some(LotKind::Landmark(LandmarkKind::Station)) => 3,
                Some(LotKind::Landmark(LandmarkKind::School)) => 4,
                _ => 7,
            };
            line[k] += pay;
        }
        for l in self.lots.iter().filter(|l| l.finished()) {
            let (k, upkeep, fleet) = match l.kind {
                LotKind::Landmark(LandmarkKind::PoliceStation) => (0, 38.0, 3.0 * 7.0),
                LotKind::Landmark(LandmarkKind::FireStation) => (1, 40.0, 3.0 * 8.0),
                LotKind::Landmark(LandmarkKind::FireShed) => (1, 8.0, 3.0),
                LotKind::Landmark(LandmarkKind::Hospital) => (2, 110.0, 3.0 * 7.0),
                LotKind::Landmark(LandmarkKind::Station) => (3, 45.0, 0.0),
                LotKind::Landmark(LandmarkKind::School) => (4, 42.0, 2.0 * 5.0),
                LotKind::Landmark(_) | LotKind::Hall | LotKind::Church => (7, 14.0, 0.0),
                _ => continue,
            };
            line[k] += (upkeep + fleet) * price_lvl;
        }
        // The town hall's own running costs, and the dole: a slump costs the
        // treasury twice (taxes fall, benefits rise), which is what makes a
        // deficit.
        line[7] += 0.6 * res * prices.wage + jobless_n as f32 * WAGE[0] * 0.5 * prices.wage;
        let bus_fleet = self.rail.bus_lines.len() as f32 * 3.0 * 6.0;
        line[3] += bus_fleet * price_lvl;
        line[5] += (parks * 9.0 + cemeteries * 7.0) * price_lvl;
        let lanes = self.lane_tiles().len() as f32;
        line[6] += (lanes * 0.55 + if self.streetworks.busy() { 25.0 } else { 0.0 }) * price_lvl;
        for k in 0..8 {
            m[M_POLICE + k] = line[k] as i64;
        }
        // M_POLICE..M_OTHER are 5..=12, in the order of `line`.
        m[M_EXPENSE] = (0..8).map(|k| m[M_POLICE + k]).sum();
        m[M_SHOP_REVENUE] = sales_total as i64;
        m[M_WAGES] = wages_total as i64;
        m[M_RENT] = rent_total as i64;
        let _ = civic_payroll;
        // The treasury moves; the floor is the borrowing limit (running
        // services never stop for want of money: the shortfall is a bailout).
        let net = m[M_REVENUE] - m[M_EXPENSE];
        let e = &mut self.econ;
        e.treasury += net;
        e.exp_ema = if e.exp_ema <= 0.0 { m[M_EXPENSE] as f32 } else { e.exp_ema + (m[M_EXPENSE] as f32 - e.exp_ema) * 0.1 };
        let floor = e.floor();
        if e.treasury < floor {
            m[M_BAILOUT] = floor - e.treasury;
            e.bailed_total += m[M_BAILOUT];
            e.treasury = floor;
        }
        // Deferral with hysteresis: new services and road works wait while the
        // treasury is under water; the fleet thins only when it is far under.
        // A few days' spending under water starts the deferral (a young town's
        // first lean week is not a crisis); it lasts until the treasury is back
        // above water.
        let slack = (e.exp_ema as i64 * 5).max(800);
        let was = e.defer;
        e.defer = if day < GRACE_DAYS {
            0
        } else if e.treasury < floor / 2 {
            2
        } else if e.treasury < -slack {
            1
        } else if was >= 1 && e.treasury < 0 {
            1
        } else {
            0
        };
        // ---- the day's ledger --------------------------------------------------------------------
        let mut counts = [0i32; C_N];
        counts[C_OPENED] = opened;
        counts[C_CLOSED] = closed_n;
        counts[C_LAID_OFF] = laid;
        counts[C_EXPANDED] = expanded;
        counts[C_SHOP_TRIPS] = shop_trips;
        counts[C_CUT_TRIPS] = cut_trips;
        counts[C_HOUSEHOLDS] = hhs.len() as i32;
        for (bi, b) in self.econ.biz.iter().enumerate() {
            let k = match biz_trade(b, self.lots[biz_lot[bi]].kind) {
                Some(Trade::Shop) => 0,
                Some(Trade::Office) => 1,
                _ => 2,
            };
            if b.closed {
                counts[C_SHUT_SHOPS + k] += 1;
            } else {
                counts[C_OPEN_SHOPS + k] += 1;
            }
        }
        self.econ.ledger = Ledger { day, money: m, counts, unemployment, median_rent, median_income };
        // The older vacancy figure follows the shops that stand shut.
        let shut = (counts[C_SHUT_SHOPS] + counts[C_SHUT_OFFICES] + counts[C_SHUT_WORKS]) as f32;
        let all = shut + (counts[C_OPEN_SHOPS] + counts[C_OPEN_OFFICES] + counts[C_OPEN_WORKS]) as f32;
        self.civics.vacancy = if all > 0.0 { shut / all } else { 0.0 };
    }

    /// Firms hold their office or tower: their health, floors and doors follow
    /// the business's; a new tenant gets a new name.
    fn econ_sync_companies(&mut self, day: i32) {
        use map::rng::Rng;
        let mut rng = Rng::new(self.seed ^ 0xEC05_0000 ^ (day as u64).wrapping_mul(0x9E37_79B9));
        let mut told: Vec<String> = Vec::new();
        // B147: which firms opened or closed, for the newsroom's dispatch.
        let mut news: Vec<(String, (i32, i32), bool)> = Vec::new();
        for i in 0..self.civics.companies.len() {
            let hq = self.civics.companies[i].hq;
            let Some(b) = self.econ.biz_at(hq.0, hq.1).cloned() else { continue };
            let era_city = self.era() >= Era::City;
            let c = &mut self.civics.companies[i];
            if c.closed && !b.closed {
                // A new tenant: a new name.
                let old = c.name();
                c.a = rng.usize(24) as u8;
                c.b = rng.usize(8) as u8;
                c.kind = if era_city && rng.chance(0.7) { 1 } else { 0 };
                c.closed = false;
                c.floors = 0;
                told.push(format!("{} takes over the empty offices of {old}", c.name()));
                news.push((c.name(), hq, true));
            }
            let was = c.closed;
            c.closed = b.closed;
            if !was && c.closed {
                news.push((c.name(), hq, false));
            }
            c.closed_day = if b.closed { b.closed_day } else { c.closed_day };
            c.health = b.health;
            c.floors = if b.closed { 0 } else { b.grown.min(3) };
        }
        for l in told.into_iter().take(1) {
            self.civic_line(l);
        }
        // B147: one firm's news at a time, and not every day: a city where
        // five companies open a week is a press release, not a live feed. A
        // closure is the bigger story, so it is the one that goes out.
        news.sort_by_key(|(_, _, opened)| *opened);
        if let Some((name, hq, opened)) = news.into_iter().next() {
            if self.newsroom.once_per("company", self.time, 3.0 * 86400.0) {
                self.bulletin_company(&name, hq.0, hq.1, opened);
            }
        }
    }

    /// The employer-side hook for the job count: a closed business hires nobody,
    /// and an expanded one has more seats.
    pub(crate) fn econ_job_capacity(&self, l: &Lot, cap: u32) -> Option<u32> {
        if trade_of(l.kind).is_none() {
            return Some(cap);
        }
        if self.econ.is_closed(l.x, l.y) {
            return None;
        }
        let g = self.econ.grown_at(l.x, l.y) as u32;
        Some(cap + cap * g / 4)
    }
}
