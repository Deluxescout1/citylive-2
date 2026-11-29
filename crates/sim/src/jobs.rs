//! Employers, assignment and the labour count (B120/D118).
//!
//! Every finished non-residential lot (and every civic landmark that exists) is
//! an [`Employer`] with a capacity worked out from its floor area and trade.
//! A working-age resident who wants work takes the **nearest employer with a
//! free slot** (Manhattan tiles stand for walking/driving time on this grid),
//! with a seeded spread so a whole street does not queue at one door. When
//! there is no free slot they are unemployed, and the count is real.
//!
//! Nothing here is saved: the assignment lives in `Person::job` /
//! `Person::job_kind` (already in the save), the employers are derived from
//! the lots on every sync, and "who wants work" is a hash of the resident.

use std::collections::{BTreeMap, BTreeSet};

use crate::people::{AgeGroup, JobKind, JobSlot, People, World, SCHOOL_AGE};
use crate::{Lot, LotKind};

/// Per cent of working-age adults who look for a job (the rest keep house, are
/// between things, or are unwell).
pub const WORK_RATE: u64 = 85;

/// How far (in tiles of travel) a seeded spread may push the pick away from the
/// strictly nearest employer. Zero would put every resident of a street in the
/// same office.
pub const SPREAD: u64 = 9;

/// Does this resident look for work? A hash of the id it joined the roster
/// with (`People::wants_work` looks that up): stable across saves and
/// compactions, no stored flag.
pub fn wants_work(id: u32) -> bool {
    ((id as u64).wrapping_mul(2_654_435_761) >> 8) % 100 < WORK_RATE
}

/// Staff a lot can hold, from its floor area, storeys and trade.
pub fn capacity_of(l: &Lot, kind: JobKind) -> u32 {
    let area = (l.w * l.h).max(1) as u32;
    let storeys = l.storeys.max(1) as u32;
    let floor = area * storeys;
    // One sim resident is a hundred people (D117), so a workplace of a few
    // tiles holds a good many: generous enough that a growing town is not
    // out of work the day a block of flats opens, tight enough that a city
    // that builds only homes has unemployment.
    let c = match kind {
        JobKind::Shop => 4 + floor,
        JobKind::Office => 4 + floor,
        JobKind::Factory => 4 + floor * 2,
        JobKind::School => 6 + floor * 7 / 10,
        JobKind::Police | JobKind::Firefighter => 6 + floor,
        JobKind::Medical => 8 + floor * 3 / 2,
        JobKind::TransitDriver | JobKind::Airport => 6 + floor,
        JobKind::Sanitation | JobKind::Funeral | JobKind::Construction => 4 + floor * 7 / 10,
        JobKind::Farm | JobKind::None => 6,
    };
    c.clamp(2, 600)
}

/// The pay a trade offers, 0 (low) to 3 (high).
pub fn wage_band_of(l: &Lot, kind: JobKind) -> u8 {
    match kind {
        JobKind::Farm | JobKind::Sanitation => 0,
        JobKind::Shop | JobKind::School | JobKind::Factory | JobKind::TransitDriver | JobKind::Funeral | JobKind::Construction => 1,
        JobKind::Police | JobKind::Firefighter | JobKind::Airport => 2,
        JobKind::Medical => 3,
        JobKind::Office => {
            if l.kind == LotKind::Tower {
                3
            } else {
                2
            }
        }
        JobKind::None => 0,
    }
}

/// What kind of work a lot offers, if any.
pub fn kind_of_lot(k: LotKind) -> Option<JobKind> {
    use crate::landmarks::LandmarkKind as L;
    Some(match k {
        LotKind::Office | LotKind::Tower => JobKind::Office,
        LotKind::Industry => JobKind::Factory,
        LotKind::Shop | LotKind::Store => JobKind::Shop,
        LotKind::Landmark(L::School) => JobKind::School,
        LotKind::Landmark(L::PoliceStation) => JobKind::Police,
        LotKind::Landmark(L::FireStation | L::FireShed) => JobKind::Firefighter,
        LotKind::Landmark(L::Hospital) => JobKind::Medical,
        LotKind::Landmark(L::Station) => JobKind::TransitDriver,
        LotKind::Landmark(L::Plaza) => return None,
        LotKind::Landmark(_) => JobKind::Office,
        _ => return None,
    })
}

/// The labour picture, for the economy and the stats page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobStats {
    /// Living working-age residents.
    pub adults: u32,
    /// Of them, those who look for work.
    pub seeking: u32,
    /// Working-age residents with a job.
    pub employed: u32,
    /// Seekers without one.
    pub unemployed: u32,
    /// Total staff the employers can hold, and how many seats are free.
    pub capacity: u32,
    pub free: u32,
    /// Per [`JobKind::index`]: employers, capacity, staff.
    pub employers: [u32; 14],
    pub cap_by_kind: [u32; 14],
    pub staff_by_kind: [u32; 14],
}

impl JobStats {
    pub fn unemployment_rate(&self) -> f32 {
        if self.seeking == 0 {
            0.0
        } else {
            self.unemployed as f32 / self.seeking as f32
        }
    }
}

impl People {
    /// Give every working-age resident who wants work the nearest employer with
    /// a free slot; take the job from anyone whose employer is over capacity.
    /// Runs on the hourly sync, after `repair` has dropped jobs that vanished.
    pub(crate) fn assign_jobs(&mut self, w: &World, jobs: &[JobSlot], fresh_from: usize) {
        if jobs.is_empty() {
            return;
        }
        let door_idx: BTreeMap<(i32, i32), usize> =
            jobs.iter().enumerate().map(|(i, j)| (j.door, i)).collect();
        // Who holds each employer's slots now.
        let mut staff: Vec<Vec<u32>> = vec![Vec::new(); jobs.len()];
        for (id, p) in self.list.iter().enumerate() {
            if !p.alive() || p.kind != AgeGroup::Adult {
                continue;
            }
            if let Some(d) = p.job {
                if let Some(&e) = door_idx.get(&d) {
                    if jobs[e].kind == p.job_kind {
                        staff[e].push(id as u32);
                    }
                }
            }
        }
        // An employer that shrank (a shop rebuilt smaller) lets its newest
        // hands go: the highest ids, deterministic.
        for (e, s) in staff.iter_mut().enumerate() {
            let cap = jobs[e].capacity as usize;
            if s.len() > cap {
                s.sort_unstable();
                for &id in &s[cap..] {
                    let p = &mut self.list[id as usize];
                    p.job = None;
                    p.job_kind = JobKind::None;
                }
                s.truncate(cap);
            }
        }
        // In a slump nobody who has been here is hired; a household that has
        // only just moved in still finds work (as it always did: the old pick
        // happened at arrival, whatever the economy was doing).
        let slump = self.slump;
        let mut free: Vec<(usize, u32)> = jobs
            .iter()
            .enumerate()
            .map(|(e, j)| (e, j.capacity.saturating_sub(staff[e].len() as u32)))
            .filter(|&(_, f)| f > 0)
            .collect();
        // B172: the real employers hire first; the city's own works (building
        // crews, woodcutters, gardeners, street crews) take whoever is left.
        // B252 stage C: a neighbourhood or central park's gardeners are the
        // parks department's staff, hired like any employer (as the city's
        // leftovers a grown city had nobody to spare and its big parks were
        // never mown).
        let park_posts: BTreeSet<(i32, i32)> = w
            .lots
            .iter()
            .filter(|l| l.kind == crate::LotKind::Park && map::parks::park_size(l.w, l.h) != map::parks::ParkSize::Pocket)
            .map(crate::people::door_tile)
            .collect();
        let is_city_e = |e: usize| {
            matches!(jobs[e].kind, JobKind::Construction | JobKind::Sanitation)
                && !(jobs[e].kind == JobKind::Sanitation && park_posts.contains(&jobs[e].door))
        };
        let all_free = free.clone();
        for pass in 0..2 {
        if pass == 1 {
            free = all_free.iter().copied().filter(|&(e, _)| is_city_e(e)).map(|(e, _)| (e, jobs[e].capacity.saturating_sub(self.list.iter().filter(|q| q.alive() && q.job == Some(jobs[e].door) && q.job_kind == jobs[e].kind).count() as u32))).filter(|&(_, f)| f > 0).collect();
        } else {
            free.retain(|&(e, _)| !is_city_e(e));
        }
        for id in 0..self.list.len() {
            if free.is_empty() {
                break;
            }
            let p = &self.list[id];
            if !p.alive() || p.kind != AgeGroup::Adult || p.job.is_some() {
                continue;
            }
            if !self.wants_work(id as u32) || self.walkers.contains(&(id as u32)) {
                continue;
            }
            if slump && id < fresh_from {
                continue;
            }
            let Some(home) = p.home else { continue };
            let mut best: Option<(u64, usize)> = None;
            for (k, &(e, _)) in free.iter().enumerate() {
                let d = jobs[e].door;
                let dist = ((d.0 - home.0).abs() + (d.1 - home.1).abs()) as u64;
                let jitter = (((id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    ^ (e as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
                    ^ w.seed)
                    >> 40)
                    % (SPREAD + 1);
                let score = dist + jitter;
                if best.map_or(true, |(b, _)| score < b) {
                    best = Some((score, k));
                }
            }
            if let Some((_, k)) = best {
                let (e, f) = free[k];
                let p = &mut self.list[id];
                p.job = Some(jobs[e].door);
                p.job_kind = jobs[e].kind;
                if f <= 1 {
                    free.swap_remove(k);
                } else {
                    free[k].1 = f - 1;
                }
            }
        }
        }
    }

    /// The labour count against the employers the city has now.
    pub fn job_stats(&self, jobs: &[JobSlot]) -> JobStats {
        let mut s = JobStats::default();
        let door_idx: BTreeMap<(i32, i32), usize> =
            jobs.iter().enumerate().map(|(i, j)| (j.door, i)).collect();
        for j in jobs {
            let k = j.kind.index();
            s.employers[k] += 1;
            s.cap_by_kind[k] += j.capacity;
            s.capacity += j.capacity;
        }
        for (id, p) in self.list.iter().enumerate() {
            if !p.alive() || p.kind != AgeGroup::Adult {
                continue;
            }
            s.adults += 1;
            let seeks = self.wants_work(id as u32) && !self.walkers.contains(&(id as u32));
            if seeks {
                s.seeking += 1;
            }
            let works = p.job.is_some_and(|d| door_idx.contains_key(&d));
            if works {
                s.employed += 1;
                s.staff_by_kind[p.job_kind.index()] += 1;
            } else if seeks {
                s.unemployed += 1;
            }
        }
        s.free = s.capacity.saturating_sub(s.employed);
        s
    }

    /// Mean walking distance (Manhattan tiles) from home to work over everyone
    /// with a job: the commute the assignment is judged by.
    pub fn mean_commute(&self) -> f32 {
        let mut n = 0u32;
        let mut sum = 0u64;
        for p in self.list.iter() {
            if !p.alive() || p.kind != AgeGroup::Adult {
                continue;
            }
            if let (Some(h), Some(j)) = (p.home, p.job) {
                sum += ((h.0 - j.0).abs() + (h.1 - j.1).abs()) as u64;
                n += 1;
            }
        }
        if n == 0 {
            0.0
        } else {
            sum as f32 / n as f32
        }
    }
}

/// The age a child starts school (re-exported for the day plan).
pub const SCHOOL_FROM: u16 = SCHOOL_AGE;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people::{Life, Person};

    fn adult(home: (i32, i32)) -> Person {
        Person {
            first: 0,
            last: 0,
            age: 30,
            kind: AgeGroup::Adult,
            home: Some(home),
            job: None,
            job_kind: JobKind::None,
            spouse: None,
            parent: None,
            tone: 0,
            jitter: 0,
            born: -10_000,
            life: Life::Alive,
        }
    }

    fn slot(door: (i32, i32), kind: JobKind, capacity: u32) -> JobSlot {
        JobSlot { x: door.0, y: door.1, door, kind, lot: 0, capacity, wage_band: 1 }
    }

    fn world<'a>(map: &'a map::TileMap) -> World<'a> {
        World { map, lots: &[], fields: &[], seed: 7, motor: false }
    }

    fn town(n: usize) -> People {
        let mut p = People::default();
        for i in 0..n {
            // A row of homes along y = 0, one every 2 tiles.
            p.list.push(adult(((i as i32) * 2, 0)));
        }
        p.recount();
        p
    }

    #[test]
    fn capacity_is_respected_and_nobody_works_where_there_is_no_employer() {
        let map = map::TileMap::fill(64, 64, map::Tile::flat(2), 1);
        let w = world(&map);
        let mut p = town(40);
        let jobs = vec![slot((10, 5), JobKind::Office, 6), slot((50, 5), JobKind::Shop, 4)];
        p.assign_jobs(&w, &jobs, 0);
        let st = p.job_stats(&jobs);
        assert_eq!(st.employed, 10, "ten seats, ten hired: {st:?}");
        for e in &jobs {
            let n = p.list.iter().filter(|q| q.job == Some(e.door)).count() as u32;
            assert!(n <= e.capacity, "{n} at a door with {} seats", e.capacity);
        }
        // Everyone with a job works at a real employer.
        for q in p.list.iter().filter(|q| q.job.is_some()) {
            assert!(jobs.iter().any(|e| Some(e.door) == q.job));
        }
        // An employer that closes leaves nobody employed there.
        let fewer = vec![jobs[1]];
        p.repair_for_test(&fewer);
        assert!(p.list.iter().all(|q| q.job.is_none() || q.job == Some((50, 5))));
    }

    #[test]
    fn unemployment_is_real_when_jobs_run_out() {
        let map = map::TileMap::fill(64, 64, map::Tile::flat(2), 1);
        let w = world(&map);
        let mut p = town(60);
        let jobs = vec![slot((10, 5), JobKind::Office, 10)];
        p.assign_jobs(&w, &jobs, 0);
        let st = p.job_stats(&jobs);
        assert!(st.unemployed > 0, "{st:?}");
        assert_eq!(st.employed, 10);
        assert_eq!(st.free, 0);
        // A new employer opens: the unemployed take it up.
        let more = vec![jobs[0], slot((20, 5), JobKind::Factory, 100)];
        p.assign_jobs(&w, &more, 0);
        let st2 = p.job_stats(&more);
        assert!(st2.employed > st.employed);
        assert_eq!(st2.unemployed, 0, "{st2:?}");
    }

    #[test]
    fn nearest_free_beats_random_on_the_commute() {
        let map = map::TileMap::fill(256, 64, map::Tile::flat(2), 1);
        let w = world(&map);
        let mut near = town(120);
        // Ten workplaces spread along the row, twelve seats each.
        let jobs: Vec<JobSlot> =
            (0..10).map(|i| slot((i * 24 + 6, 3), JobKind::Office, 14)).collect();
        near.assign_jobs(&w, &jobs, 0);
        let a = near.mean_commute();
        // The old way: a uniform pick from every employer, ignoring distance.
        let mut rnd = town(120);
        let mut rng = map::rng::Rng::new(99);
        for (id, p) in rnd.list.iter_mut().enumerate() {
            if wants_work(id as u32) {
                let j = &jobs[rng.usize(jobs.len())];
                p.job = Some(j.door);
                p.job_kind = j.kind;
            }
        }
        let b = rnd.mean_commute();
        eprintln!("mean commute: nearest-free {a:.1} tiles, random {b:.1} tiles");
        assert!(a < b * 0.6, "nearest-free {a} should clearly beat random {b}");
    }

    #[test]
    fn same_inputs_same_assignment() {
        let map = map::TileMap::fill(64, 64, map::Tile::flat(2), 1);
        let w = world(&map);
        let jobs = vec![slot((10, 5), JobKind::Office, 8), slot((30, 9), JobKind::Shop, 8)];
        let mut a = town(30);
        let mut b = town(30);
        a.assign_jobs(&w, &jobs, 0);
        b.assign_jobs(&w, &jobs, 0);
        let ja: Vec<_> = a.list.iter().map(|p| p.job).collect();
        let jb: Vec<_> = b.list.iter().map(|p| p.job).collect();
        assert_eq!(ja, jb);
    }

    impl People {
        fn repair_for_test(&mut self, jobs: &[JobSlot]) {
            let doors: std::collections::BTreeSet<_> = jobs.iter().map(|j| j.door).collect();
            for p in self.list.iter_mut() {
                if p.job.is_some_and(|d| !doors.contains(&d)) {
                    p.job = None;
                    p.job_kind = JobKind::None;
                }
            }
        }
    }
}
