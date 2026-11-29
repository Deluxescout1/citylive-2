//! B230 (D185, D191): which style set, parent city and era each building was
//! built in. The world's choice is `Sim::arch` (saved); a lot's answer is
//! derived from where it stands and when it went up, so nothing per lot is
//! saved and a rebuilt lot takes the era it is rebuilt in (era-true growth:
//! the older layers survive as the historic city).

use crate::chronicle::Topic;
use crate::Sim;

/// The historic core's radius, as a share of the world's half-span: the
/// founders' set keeps building inside it whatever comes later.
pub const CORE_SHARE: f32 = 0.28;

impl Sim {
    /// The era (0 settlement … 4 metropolis) the city was in at sim time `t`,
    /// from the chronicle's era entries (written once per era as it is
    /// reached); the calendar floors (D47) for a time before any entry.
    pub fn era_at(&self, t: f64) -> u8 {
        let logged = self
            .chronicle
            .entries
            .iter()
            .filter(|e| e.topic == Topic::Era && e.time <= t + 1e-6)
            .map(|e| e.n)
            .max();
        if let Some(n) = logged {
            return n.clamp(0, 4) as u8;
        }
        let d = t / 86_400.0;
        let by_time = if d >= 20.0 {
            3
        } else if d >= 7.0 {
            2
        } else if d >= 2.0 {
            1
        } else {
            0
        };
        by_time.min(self.era().index())
    }

    /// Lot `i`'s packed `map::arch::LotArch` (0 for a legacy world).
    pub fn lot_arch(&self, i: usize) -> u16 {
        let Some(l) = self.lots.get(i) else { return 0 };
        if self.arch.is_legacy() {
            return 0;
        }
        let cx = l.x as f32 + l.w as f32 * 0.5 - self.founding.0 as f32;
        let cy = l.y as f32 + l.h as f32 * 0.5 - self.founding.1 as f32;
        let dist = (cx * cx + cy * cy).sqrt();
        let core_r = self.span() * CORE_SHARE;
        self.arch.lot(l.x, l.y, dist, core_r, self.era_at(l.started)).pack()
    }
}

#[cfg(test)]
mod tests {
    use crate::{Pace, Sim};
    use map::arch::{LotArch, StyleSet, WorldArch};

    #[test]
    fn a_new_world_has_a_set_and_lots_carry_it() {
        let mut s = Sim::with_focus_in(41, Pace::Month, 96, 96, (48.0, 48.0), Some(map::Biome::Desert));
        assert!(!s.arch.is_legacy());
        assert!(matches!(
            s.arch.core,
            StyleSet::Adobe | StyleSet::MiddleEastern | StyleSet::Mediterranean | StyleSet::Modern
        ) || s.arch.surprise);
        s.run_to(9.0 * 86_400.0);
        assert!(!s.lots.is_empty());
        let mut eras = std::collections::BTreeSet::new();
        for i in 0..s.lots.len() {
            let a = LotArch::unpack(s.lot_arch(i));
            assert!(a.set == s.arch.core || a.set == s.arch.later);
            eras.insert(a.era);
        }
        // A city grown past its village has lots from more than one era.
        assert!(eras.len() >= 2, "{eras:?}");
        // Deterministic.
        let t = Sim::with_focus_in(41, Pace::Month, 96, 96, (48.0, 48.0), Some(map::Biome::Desert));
        assert_eq!(t.arch, WorldArch::pick(41, map::Biome::Desert));
    }

    #[test]
    fn a_legacy_world_codes_every_lot_zero() {
        let mut s = Sim::with_focus_in(5, Pace::Month, 80, 80, (40.0, 40.0), None);
        s.run_to(3.0 * 86_400.0);
        s.arch = WorldArch::LEGACY;
        assert!((0..s.lots.len()).all(|i| s.lot_arch(i) == 0));
    }
}
