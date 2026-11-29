//! The city's name and its story feed (B48a/D65/D68).
//!
//! Two things the city *says* about itself: its name, chosen by the founders
//! when the camp is struck, from a table that fits the land (D66/D68), and a
//! bounded ring of short human lines, each with its sim time — the founding,
//! the first cabin, the first paved road, the population milestones, the new
//! landmarks, the street crews, the families moving in. The tray reads the
//! ring newest first (D65); nothing here draws, and nothing here costs per
//! frame.
//!
//! The name is a pure function of `(seed, biome)`, so a save keeps it, a
//! reload regenerates the same one, and two machines playing the same seed
//! settle on the same place.

use map::Biome;
use std::collections::VecDeque;

use crate::{District, LotKind, Sim};

/// How many story lines the ring holds (D65: the *recent* story, bounded).
pub const STORY_CAP: usize = 200;

/// One line of the feed.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Sim seconds since the founding.
    pub time: f64,
    /// The line, in the voice of the place ("the first street is paved").
    pub text: String,
}

/// How many milestone lines the feed keeps for good (B48 follow-up).
pub const KEPT_CAP: usize = 120;

/// The feed: two bounded lists. The *kept* list holds the milestones and
/// firsts (the founding, the naming, the first road, the population marks) and
/// is never pushed out by gossip; the *ring* holds the rolling life lines
/// (births, weddings, funerals, moves), the 200 most recent. The tray reads
/// both, newest first, so the mix is by time.
#[derive(Clone, Debug, Default)]
pub struct Story {
    lines: VecDeque<Line>,
    kept: Vec<Line>,
}

impl Story {
    /// B84: the bytes this feed holds (the rolling ring and the kept lines).
    pub fn bytes(&self) -> usize {
        let line = std::mem::size_of::<Line>();
        self.lines.capacity() * line
            + self.kept.capacity() * line
            + self
                .lines
                .iter()
                .chain(self.kept.iter())
                .map(|l| l.text.capacity())
                .sum::<usize>()
    }

    /// A rolling line (life events): the ring keeps the newest `STORY_CAP`.
    pub fn push(&mut self, time: f64, text: impl Into<String>) {
        self.lines.push_back(Line {
            time,
            text: text.into(),
        });
        if self.lines.len() > STORY_CAP {
            self.lines.pop_front();
        }
    }

    /// A milestone or a first: kept until the list passes `KEPT_CAP`, which a
    /// world's worth of firsts never does.
    pub fn push_kept(&mut self, time: f64, text: impl Into<String>) {
        self.kept.push(Line {
            time,
            text: text.into(),
        });
        if self.kept.len() > KEPT_CAP {
            self.kept.remove(0);
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len() + self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.kept.is_empty()
    }

    /// The `n` newest lines of either kind, newest first — the tray's order.
    pub fn latest(&self, n: usize) -> Vec<Line> {
        let mut a = self.lines.iter().rev().peekable();
        let mut b = self.kept.iter().rev().peekable();
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let take_a = match (a.peek(), b.peek()) {
                (Some(x), Some(y)) => x.time >= y.time,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            out.push(if take_a { a.next() } else { b.next() }.unwrap().clone());
        }
        out
    }

    /// Every line oldest first, each with whether it is a kept one (the save).
    /// A merge by time that never reorders lines *within* either list: a line
    /// may be told with an earlier time than the one before it (an ending's
    /// warning is dated to its start), and a save must give back each list in
    /// the order it was told, or a reload changes the world's hash.
    pub fn iter_flagged(&self) -> Vec<(&Line, bool)> {
        let mut out = Vec::with_capacity(self.len());
        let mut a = self.kept.iter().peekable();
        let mut b = self.lines.iter().peekable();
        loop {
            let take_kept = match (a.peek(), b.peek()) {
                (Some(x), Some(y)) => x.time <= y.time,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            if take_kept {
                out.push((a.next().unwrap(), true));
            } else {
                out.push((b.next().unwrap(), false));
            }
        }
        out
    }

    /// All lines, oldest first.
    pub fn iter(&self) -> std::vec::IntoIter<&Line> {
        self.iter_flagged().into_iter().map(|(l, _)| l).collect::<Vec<_>>().into_iter()
    }

    /// Rebuild from saved rows and their kept flags.
    pub fn from_flagged(rows: Vec<(Line, bool)>) -> Story {
        let mut s = Story::default();
        for (l, kept) in rows {
            if kept {
                s.push_kept(l.time, l.text);
            } else {
                s.push(l.time, l.text);
            }
        }
        s
    }

    /// The feed as part of the sim's deterministic hash (B45-style FNV mix).
    pub fn hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x1000_0000_01b3);
        };
        mix(self.lines.len() as u64);
        mix(self.kept.len() as u64);
        for l in self.lines.iter().chain(self.kept.iter()) {
            mix(l.time.to_bits());
            for b in l.text.as_bytes() {
                mix(*b as u64);
            }
        }
        h
    }
}

/// A city name, from what the land calls it and what it has. The first part
/// is the thing, the second the place: `Mill` + `brook`, `Frost` + `holm`,
/// `Palm` + `Haven` (D68: the name fits the biome).
pub fn city_name(seed: u64, biome: Biome) -> String {
    let (things, places) = tables(biome);
    // `Rng::new` mixes its state, so the seed and the land can never collide
    // into one stream.
    let mut rng = map::rng::Rng::new(seed ^ (0xC177_8A9B_E76C_B48A | biome.id() as u64));
    let a = things[rng.usize(things.len())];
    let b = places[rng.usize(places.len())];
    format!("{a}{b}")
}

/// One line of the feed, formatted for the tray ("day 3 — the first cabin is
/// staked") (B48a item 3).
///
/// B65: the day is `chronicle::day_number`'s, the same one the chronicle prints,
/// so the menu and the history never disagree about what day it is.
pub fn tray_line(l: &Line) -> String {
    format!("day {} — {}", crate::chronicle::day_number(l.time), l.text)
}

// ---------------------------------------------------------------------------
// B147/D127: the newsroom — the city's dispatches, their priorities, their pace
// ---------------------------------------------------------------------------

/// How many bulletins the newsroom keeps (B147: the last 50).
pub const BULLETIN_CAP: usize = 50;

/// The least real time between two bulletins (B147/D121): 45 s, so the feed
/// never bursts. In sim seconds this is `PACING_SECS * pace.scale()`.
pub const PACING_SECS: f64 = 45.0;

/// How many bulletins the tray popup shows (newest first).
pub const TRAY_NEWEST: usize = 10;

/// How many waiting bulletins the pacing queue holds before the soft ones
/// start being dropped (an urgent one is never dropped).
const HOLD_CAP: usize = 24;

/// What a bulletin is worth (B147 item 2, D121): an emergency outranks a
/// notice, and a notice outranks the weather of a Saturday.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    /// Priority 1: a fire, a blackout, a crash with injuries. Never dropped.
    Urgent = 1,
    /// Priority 2: transit delays, a firm opening or closing, an election.
    Notice = 2,
    /// Priority 3: the market, a festival, a sighting.
    Atmosphere = 3,
}

impl Urgency {
    pub fn word(self) -> &'static str {
        match self {
            Urgency::Urgent => "urgent",
            Urgency::Notice => "notice",
            Urgency::Atmosphere => "atmosphere",
        }
    }
}

/// One dispatch of the live feed (B147): what happened, where, and how urgent.
#[derive(Clone, Debug, PartialEq)]
pub struct Bulletin {
    /// Sim seconds since the founding.
    pub time: f64,
    /// The line as the tray prints it ("Fire on Oak St: 3 trucks responding").
    pub text: String,
    pub urgency: Urgency,
    /// The tile the incident is at (the tray's click marks it on the wallpaper).
    pub at: Option<(i32, i32)>,
}

/// The live feed and its pacing queue (B147 item 2).
///
/// Events are *filed* (pushed onto the hold queue, highest urgency first) and
/// *pumped* (released into the ring one at a time, at least [`PACING_SECS`]
/// real seconds apart). A queued urgent item waits for the gap but is never
/// dropped; the soft ones are dropped oldest-first when the queue is full,
/// which is how a quiet street keeps its place in the feed while a burst of
/// atmosphere lines after a rainy day does not.
#[derive(Clone, Debug)]
pub struct Newsroom {
    ring: VecDeque<Bulletin>,
    hold: Vec<Bulletin>,
    /// Sim time of the last release.
    last_emit: Option<f64>,
    /// Sim seconds per real second (the wallpaper's pace).
    scale: f64,
    /// When each soft family last went out (`once_per`).
    told: Vec<(&'static str, f64)>,
}

impl Default for Newsroom {
    fn default() -> Self {
        Newsroom {
            ring: VecDeque::new(),
            hold: Vec::new(),
            last_emit: None,
            scale: 1.0,
            told: Vec::new(),
        }
    }
}

impl Newsroom {
    /// The pace: how many sim seconds pass per real second.
    pub fn set_scale(&mut self, scale: f64) {
        self.scale = if scale > 0.0 { scale } else { 1.0 };
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// File a dispatch. The queue is bounded; an urgent one always stays.
    pub fn file(&mut self, b: Bulletin) {
        self.hold.push(b);
        while self.hold.len() > HOLD_CAP {
            match self.hold.iter().position(|b| b.urgency != Urgency::Urgent) {
                Some(i) => {
                    self.hold.remove(i);
                }
                None => break,
            }
        }
    }

    /// One soft dispatch per family per `secs` of sim time (B147: the market
    /// is not news every twenty seconds). The memory is deliberately *not*
    /// saved: a reload may re-tell an atmosphere line once, and nothing
    /// important depends on it.
    pub fn once_per(&mut self, key: &'static str, now: f64, secs: f64) -> bool {
        if let Some(i) = self.told.iter().position(|(k, _)| *k == key) {
            if now - self.told[i].1 < secs {
                return false;
            }
            self.told[i].1 = now;
            return true;
        }
        self.told.push((key, now));
        true
    }

    /// Is a dispatch due at `now`?
    pub fn due(&self, now: f64) -> bool {
        if self.hold.is_empty() {
            return false;
        }
        match self.last_emit {
            Some(t) => now - t >= PACING_SECS * self.scale,
            None => true,
        }
    }

    /// Release every dispatch that is due (at most four a step), highest
    /// priority first and oldest first within a priority. Returns how many.
    pub fn pump(&mut self, now: f64) -> usize {
        let mut n = 0;
        while self.due(now) && n < 4 {
            let mut best = 0;
            for i in 1..self.hold.len() {
                let (a, b) = (&self.hold[i], &self.hold[best]);
                if a.urgency < b.urgency || (a.urgency == b.urgency && a.time < b.time) {
                    best = i;
                }
            }
            let b = self.hold.remove(best);
            self.ring.push_back(b);
            if self.ring.len() > BULLETIN_CAP {
                self.ring.pop_front();
            }
            self.last_emit = Some(now);
            n += 1;
        }
        n
    }

    /// The `n` newest released bulletins, newest first.
    pub fn latest(&self, n: usize) -> Vec<&Bulletin> {
        self.ring.iter().rev().take(n).collect()
    }

    pub fn len(&self) -> usize {
        self.ring.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// The waiting lines (the pacing queue), for the tests and the handback.
    pub fn waiting(&self) -> &[Bulletin] {
        &self.hold
    }

    /// The bytes this feed holds (B84's budget).
    pub fn bytes(&self) -> usize {
        let line = std::mem::size_of::<Bulletin>();
        self.ring.capacity() * line
            + self.hold.capacity() * line
            + self.ring.iter().chain(self.hold.iter()).map(|b| b.text.capacity()).sum::<usize>()
    }
}

/// A dispatch as the tray popup paints it: the line, and the tile its click
/// marks on the wallpaper (B147 item 3).
#[derive(Clone, Debug, PartialEq)]
pub struct TrayItem {
    pub text: String,
    pub at: Option<(i32, i32)>,
    pub urgent: bool,
}

/// A dispatch with its time of day in front ("14:20 — Fire on Oak St…").
pub fn bulletin_line(b: &Bulletin) -> String {
    let secs = b.time.rem_euclid(86_400.0);
    let h = (secs / 3600.0).floor() as u32;
    let m = ((secs % 3600.0) / 60.0).floor() as u32;
    // The firms' news is settled at the day's rollover, so it would otherwise
    // always read "00:00": a day stamp is what the story feed uses for those.
    if h == 0 && m == 0 {
        return format!("day {} — {}", crate::chronicle::day_number(b.time), b.text);
    }
    format!("{:02}:{:02} — {}", h, m, b.text)
}

/// The district as a dispatch names it (B147): "the old town", "Downtown".
pub fn district_label(d: District) -> &'static str {
    match d {
        District::Core => "the old town",
        District::European => "the old quarter",
        District::Suburb => "the suburbs",
        District::Downtown => "Downtown",
        District::HighEnd => "the Heights",
        District::Industrial => "Industrial Row",
    }
}

/// A holiday's name with its first letter up ("christmas" -> "Christmas"):
/// they are stored lower case for mid-sentence use in the story feed.
fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Pick one of three wordings from a 0..1 hash.
/// B207 r3: [`pick3`] for the rest of the crate.
pub(crate) fn story_pick3(h: f32, a: &str, b: &str, c: &str) -> String {
    pick3(h, a, b, c)
}

fn pick3(h: f32, a: &str, b: &str, c: &str) -> String {
    if h < 1.0 / 3.0 {
        a.to_string()
    } else if h < 2.0 / 3.0 {
        b.to_string()
    } else {
        c.to_string()
    }
}

impl Sim {
    /// The street a tile stands on, in the city's own names (B147). The axis
    /// comes from the lane the tile touches.
    pub(crate) fn street_at(&self, x: i32, y: i32) -> String {
        let w = crate::people::World {
            map: &self.map,
            lots: &self.lots,
            fields: &self.fields,
            seed: self.seed,
            motor: false,
        };
        let mut axis = 0u8;
        for (dx, dy, a) in [(1, 0, 0u8), (0, 1, 1), (-1, 0, 0), (0, -1, 1)] {
            let (nx, ny) = (x + dx, y + dy);
            if self.map.in_bounds(nx, ny) && self.map.at(nx, ny).kind.is_lane() {
                axis = a;
                break;
            }
        }
        crate::life::street_name(&w, (x, y), axis)
    }

    /// What the building at a lot is called in a dispatch (B147): the firm
    /// that holds it, the shop's own name, or what the kind is.
    pub(crate) fn place_name(&self, x: i32, y: i32) -> String {
        let Some(l) = self.lots.iter().find(|l| l.x == x && l.y == y) else {
            return "a building".into();
        };
        if let Some(c) = self.company_at(x, y) {
            return c.name();
        }
        if let Some(b) = self.econ.biz_at(x, y) {
            if crate::econ::trade_of(l.kind) == Some(crate::econ::Trade::Shop) {
                return crate::econ::shop_name(self.seed, x, y, b.opened_day);
            }
        }
        match l.kind {
            LotKind::House | LotKind::Townhouse => "a house".into(),
            LotKind::Apartment => "an apartment block".into(),
            LotKind::Shop => "a shop".into(),
            LotKind::Store => "a store".into(),
            LotKind::Industry => "the works".into(),
            LotKind::Office | LotKind::Tower => "an office block".into(),
            LotKind::Barn => "a barn".into(),
            LotKind::Landmark(k) => format!("the {}", k.name()),
            _ => "a building".into(),
        }
    }

    /// The district a tile is in, named for a dispatch.
    pub(crate) fn district_label_at(&self, x: i32, y: i32) -> &'static str {
        district_label(self.district_at(x, y))
    }

    /// File a dispatch at the current sim time (B147 item 1).
    pub fn file_bulletin(&mut self, text: String, urgency: Urgency, at: Option<(i32, i32)>) {
        let time = self.time;
        self.newsroom.file(Bulletin {
            time,
            text,
            urgency,
            at,
        });
    }

    /// A fire at `(x, y)`: the two engines that answer it (B52's
    /// `spawn_fire_engines`) and the street it is on.
    pub fn bulletin_fire(&mut self, x: i32, y: i32) {
        let street = self.street_at(x, y);
        let place = self.place_name(x, y);
        let district = self.district_label_at(x, y);
        let h = map::rng::hash2(x, y, self.seed ^ 0x147_F12E);
        let (e1, e2) = (2 + (h * 3.0) as u8, 1 + (h * 2.0) as u8);
        let text = pick3(
            h,
            &format!("fire on {street}: 3 trucks responding to {place}"),
            &format!("two-alarm fire at {place} on {street}; Engines {e1} and {e2} on scene"),
            &format!("crews battle a blaze at {place}, {street}; smoke over {district}"),
        );
        let at = self
            .lots
            .iter()
            .find(|l| l.x == x && l.y == y)
            .map(crate::people::door_tile)
            .or(Some((x, y)));
        self.file_bulletin(text.clone(), Urgency::Urgent, at);
        self.chron(crate::chronicle::Topic::Fire, 0, &text);
    }

    /// A crash (B164's scenes): the street, and the crews that answer it.
    pub fn bulletin_crash(&mut self, x: i32, y: i32) {
        let street = self.street_at(x, y);
        let district = self.district_label_at(x, y);
        let h = map::rng::hash2(x, y, self.seed ^ 0x147_C2A5);
        let text = pick3(
            h,
            &format!("collision on {street}: police and an ambulance responding"),
            &format!("wreck on {street}; traffic backed up through {district}"),
            &format!("two vehicles tangled on {street}; a tow truck is on its way"),
        );
        self.file_bulletin(text.clone(), Urgency::Urgent, Some((x, y)));
        self.chron(crate::chronicle::Topic::Note, 94, &text);
    }

    /// A blackout over `(cx, cy)` with radius `r`.
    pub fn bulletin_blackout(&mut self, cx: i32, cy: i32, r: i32) {
        let district = self.district_label_at(cx, cy);
        let street = self.street_at(cx, cy);
        let h = map::rng::hash2(cx, cy, self.seed ^ 0x147_B10C);
        let blocks = 3 + r.max(1);
        let text = pick3(
            h,
            &format!("power out across {district}: {blocks} blocks dark, crews at the substation"),
            &format!("blackout in {district}; utility crews working the lines on {street}"),
            &format!("lights out in {district}: traffic signals down, crews dispatched from {street}"),
        );
        self.file_bulletin(text.clone(), Urgency::Urgent, Some((cx, cy)));
        self.chron(crate::chronicle::Topic::Blackout, 0, &text);
    }

    /// A firm opening or closing its offices (B52's companies).
    pub fn bulletin_company(&mut self, name: &str, x: i32, y: i32, opened: bool) {
        let district = self.district_label_at(x, y);
        let street = self.street_at(x, y);
        let h = map::rng::hash2(x, y, self.seed ^ 0x147_C0);
        let text = if opened {
            pick3(
                h,
                &format!("{name} opens a corporate branch in {district}"),
                &format!("{name} takes the top floors of a tower in {district}"),
                &format!("{name} opens its doors on {street}"),
            )
        } else {
            let jobs = 6 + (h * 30.0) as u32;
            pick3(
                h,
                &format!("{name} closes its {district} offices; {jobs} jobs go with them"),
                &format!("hard times at {name}: the {district} branch closes"),
                &format!("{name} boards up on {street} as orders dry up"),
            )
        };
        let urgency = Urgency::Notice;
        self.file_bulletin(text.clone(), urgency, Some((x, y)));
        self.chron(crate::chronicle::Topic::Company, 0, &text);
    }

    /// The square the town's civic life happens on (B147: the rally, the
    /// market): the plaza if there is one, else the market's own place, else
    /// the founding.
    pub fn square_tile(&self) -> (i32, i32) {
        if let Some(l) = self
            .lots
            .iter()
            .find(|l| l.finished() && matches!(l.kind, LotKind::Landmark(crate::landmarks::LandmarkKind::Plaza)))
        {
            return (l.x + l.w / 2, l.y + l.h / 2);
        }
        if let Some(l) = self.market_place() {
            return (l.x + l.w / 2, l.y + l.h / 2);
        }
        self.founding
    }

    /// A campaign beat: the posters going up, the rally, the result.
    pub fn bulletin_election(&mut self, beat: u8, a: &str, b: &str, extra: &str) {
        let h = map::rng::hash2(beat as i32, 7, self.seed ^ 0x147_E1EC);
        let text = match beat {
            0 => pick3(
                h,
                &format!("campaign posters go up: {a} and {b} open their bids for mayor"),
                &format!("mayoral race under way: {a} against {b}"),
                &format!("the mayoral campaign begins in the square: {a} and {b}"),
            ),
            1 => pick3(
                h,
                &format!("campaign rally in the square tonight: {a} and {b} trade blows over {extra}"),
                &format!("both campaigns rally in the square: {a} and {b} make their last case"),
                &format!("rally night in the square: {a} and {b} work the crowd"),
            ),
            _ => pick3(
                h,
                &format!("{extra}"),
                &format!("election night in the square: {extra}"),
                &format!("the count is in: {extra}"),
            ),
        };
        let at = Some(self.square_tile());
        self.file_bulletin(text, Urgency::Notice, at);
    }

    /// The market going up on a Saturday morning (week.rs keeps the stalls).
    pub fn bulletin_market(&mut self) {
        let n = self.market_stalls(10.0);
        if n < 3 {
            return;
        }
        // The wording turns over with the day, not just with the stall count:
        // a market Saturday should not print the same sentence every week.
        let day = crate::chronicle::day_number(self.time) as i32;
        let h = map::rng::hash2(n as i32, day, self.seed ^ 0x147_4A2);
        let text = pick3(
            h,
            &format!("Saturday market on the square: {n} stalls, and the whole street smells of bread"),
            &format!("market day: {n} stalls up before nine, and the square is filling"),
            &format!("the market is on: {n} stalls trading around the square"),
        );
        let at = Some(self.square_tile());
        self.file_bulletin(text, Urgency::Atmosphere, at);
    }

    /// A holiday in the square (B48a's calendar): the town is out for it.
    pub fn bulletin_holiday(&mut self, i: usize) {
        let name = Self::HOLIDAYS.get(i).copied().unwrap_or("a holiday");
        let named = capitalise(name);
        let h = map::rng::hash2(i as i32, 21, self.seed ^ 0x147_40);
        let text = pick3(
            h,
            &format!("{named} in the square: stalls, bunting and half the town out"),
            &format!("{named} comes round again: the square fills and the shops shut early"),
            &format!("the square is dressed for {name}: lanterns up and the first crowd in"),
        );
        let at = Some(self.square_tile());
        self.file_bulletin(text, Urgency::Atmosphere, at);
    }

    /// The rail line's rush (riders.rs boards real residents).
    pub fn bulletin_transit(&mut self) {
        let Some(station) = self.rail.station else { return };
        let n = self.rail.riders.stats.rush_boarded;
        if n < 8 {
            return;
        }
        let street = self.street_at(station.0, station.1);
        let day = crate::chronicle::day_number(self.time) as i32;
        let h = map::rng::hash2(n as i32, day, self.seed ^ 0x147_7A1);
        let text = pick3(
            h,
            &format!("{n} rush-hour commuters through {street} station; extra cars put on"),
            &format!("heavy ridership at {street} station: the platform is standing room only"),
            &format!("{street} line braces for the rush: {n} boarded yesterday and more are coming"),
        );
        self.file_bulletin(text, Urgency::Notice, Some(station));
    }

    /// A weather extreme as a dispatch (B147 item 1): the crews that answer it.
    pub fn bulletin_weather(&mut self, kind: u8) {
        let (text, urgency) = match kind {
            1 => ("severe thunderstorm warning; DPW crews monitoring storm drains".to_string(), Urgency::Notice),
            7 => ("gale warning: harbour lines doubled and the cranes tied down".to_string(), Urgency::Notice),
            8 => ("blizzard warning: ploughs out on the ring road, and the schools close".to_string(), Urgency::Notice),
            5 => ("hail warning: crews on the roofs and the market packing up".to_string(), Urgency::Notice),
            6 => ("ice storm warning: gritters on every hill street".to_string(), Urgency::Notice),
            4 => ("heat warning: the fountains are on and the pools stay open late".to_string(), Urgency::Atmosphere),
            3 => ("cold snap: the town opens its warming rooms for the night".to_string(), Urgency::Atmosphere),
            _ => ("snow is settling over the town; the ploughs are out".to_string(), Urgency::Atmosphere),
        };
        self.file_bulletin(text, urgency, None);
    }
}

/// What the tray shows about the city (B48a): the name, the headcount and era
/// line, and the latest feed lines in the order the menu paints them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayStatus {
    /// The city's name (the tray's title).
    pub city: String,
    /// "N people · era · day D of about L", the ×100 census (D117), worded as
    /// the stats page (T21) words it.
    pub line: String,
    /// The latest feed lines, newest first (`just_watch` gives none).
    pub feed: Vec<String>,
    /// B147: the live dispatches, newest first (the "city now" section). Empty
    /// under "just watch", like the feed.
    pub bulletins: Vec<TrayItem>,
    /// B53: the Bills gameday line for the tray ("Bills 14 - 7 NE · 2nd 7:12").
    /// Empty when there is no game to show.
    pub gameday: String,
    /// B52: the mayor and the economy's mood in a few words ("Mayor Ada Fenn ·
    /// good times"). Empty before the town has either.
    pub civic: String,
}

impl TrayStatus {
    /// The menu model as plain lines, the way the tray would paint it (for the
    /// handback and the tests — the tray itself is not a terminal, B48a item 4).
    pub fn as_menu(&self) -> Vec<String> {
        let mut out = vec![self.city.clone(), self.line.clone()];
        if !self.civic.is_empty() {
            out.push(self.civic.clone());
        }
        if !self.gameday.is_empty() {
            out.push(self.gameday.clone());
        }
        if !self.bulletins.is_empty() {
            out.push("City now:".into());
            out.extend(self.bulletins.iter().map(|b| b.text.clone()));
        }
        if !self.feed.is_empty() {
            out.push("Recent:".into());
        }
        out.extend(self.feed.iter().cloned());
        out
    }
}

/// The name tables per land (D66). The stub biomes have no name of their own
/// yet and borrow the temperate one, the same way their look borrows it.
fn tables(biome: Biome) -> (&'static [&'static str], &'static [&'static str]) {
    match biome {
        Biome::Temperate => (
            &[
                "Mill", "Elm", "Hawthorn", "Cedar", "Willow", "Oak", "Aspen", "Hazel", "Bramble",
                "Lark", "Heron", "Fox", "Stone", "Green", "Hill", "Aldermoor",
            ],
            &[
                "brook", "field", "ford", "grove", "creek", "hall", "mead", "ridge", "hollow",
                "springs", "cote", "haven",
            ],
        ),
        Biome::Desert => (
            &[
                "Red", "Sun", "Wind", "Cactus", "Sand", "Dune", "Arid", "Alamo", "Canyon",
                "Mesquite", "Sage", "Caliche", "Vega", "Rio", "Amber", "Caldera",
            ],
            &[
                "mesa", "dunes", "springs", "plains", "pass", "hollow", "rocks", "bend",
                "flats", "canyon", "wash", "bluffs",
            ],
        ),
        Biome::Tundra => (
            &[
                "Frost", "Snow", "Polar", "Kettle", "Aurora", "Birch", "Pine", "Ivory", "North",
                "Sable", "Hawk", "Iron", "Ice", "Winter", "Tundra", "Ember",
            ],
            &[
                "holm", "fjord", "bark", "pines", "falls", "gate", "cross", "hollow", "peak",
                "stead", "harbour", "sound",
            ],
        ),
        Biome::Tropical => (
            &[
                "Palm", "Coral", "Lagoon", "Ivy", "Monsoon", "Rainbow", "Coconut", "Parrot",
                "Isle", "Tropic", "Mango", "Sable", "Fern", "Sunbird", "Drift", "Cobalt",
            ],
            &[
                "haven", "cove", "reef", "bay", "isles", "shore", "water", "keys", "strand",
                "bloom", "roost", "falls",
            ],
        ),
        _ => (
            &[
                "Mill", "Elm", "Hawthorn", "Cedar", "Willow", "Oak", "Aspen", "Hazel", "Bramble",
                "Lark", "Heron", "Fox", "Stone", "Green", "Hill", "Aldermoor",
            ],
            &[
                "brook", "field", "ford", "grove", "creek", "hall", "mead", "ridge", "hollow",
                "springs", "cote", "haven",
            ],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// B48a item 4: the same seed and biome give the same name, for everyone.
    #[test]
    fn name_is_deterministic_per_seed_and_biome() {
        for seed in 0..8u64 {
            for b in Biome::ALL {
                assert_eq!(city_name(seed, b), city_name(seed, b));
            }
        }
    }

    /// Different seeds mostly give different names (a place is a place).
    #[test]
    fn seeds_mostly_give_different_names() {
        let names: Vec<String> = (0..16u64).map(|s| city_name(s, Biome::Temperate)).collect();
        let distinct = std::collections::BTreeSet::from_iter(names.iter());
        assert!(distinct.len() >= 12, "only {} distinct names in 16 seeds", distinct.len());
    }

    /// The name reads like a name, not like code: capital first part, lowercase
    /// place, both non-empty.
    #[test]
    fn names_read_like_names() {
        for b in Biome::ALL {
            for seed in 0..4u64 {
                let n = city_name(seed, b);
                let (a, rest) = n.split_at(1);
                assert!(!a.is_empty() && a.chars().next().unwrap().is_ascii_uppercase());
                assert!(!rest.is_empty() && rest.chars().next().unwrap().is_ascii_lowercase());
                assert!((3..=24).contains(&n.len()), "{n}");
            }
        }
    }

    /// B48a item 4: the ring is bounded and the tray's order is newest first.
    #[test]
    fn buffer_is_bounded_newest_first() {
        let mut s = Story::default();
        for i in 0..300u64 {
            s.push(i as f64, format!("line {i}"));
        }
        assert_eq!(s.lines.len(), STORY_CAP, "the ring must hold exactly {STORY_CAP}");
        let latest = s.latest(8);
        assert_eq!(latest.len(), 8);
        assert_eq!(latest[0].text, "line 299");
        assert_eq!(latest[7].text, "line 292");
        // The oldest kept line is the 101st.
        assert_eq!(s.lines.front().unwrap().text, "line 100");
    }
}
