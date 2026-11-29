//! B298 (D238): colour-and-light looks.
//!
//! Round 2: the owner picked "B + a little of A" ([`Look::Final`]); it is the
//! default. `CITYLIVE_LOOK=today` keeps the pre-B298 look (every hook below
//! returns early for it, so that frame is byte for byte the old one), and
//! `a|b|c` keep the round-1 candidates for comparison.
//!
//! A look acts only where the light is already baked, never per frame:
//!
//! * [`crate::light::lut`]: a per-channel lift / gamma / gain grade folded into
//!   the ambient LUT, blended between a day, a golden-hour and a night grade
//!   by the tint the LUT is built for. Everything that is tinted (the static
//!   layer, the movers, the people) takes the same grade for free.
//! * the static layer's night grade (`scene::retint_px`/`night_pixel`): how much
//!   of its material and brightness a wall keeps at night (the ambient floor).
//! * the kit's sprite bake (`buildkit::color::surf`): the night sky colour on
//!   the walls, a cool rim on the lit face and the roofs, the city's warm
//!   street-light spill on the other face, and the strength of the low sun.
//! * the distance haze, scaled.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The pre-B298 look (`CITYLIVE_LOOK=today`): nothing changes.
    Today,
    /// B298 r2, the default: B's cool clean night with A's warm street spill
    /// on the lower floors only, and the sky band graded with the land.
    Final,
    /// Warm cinematic: amber light against teal shadow, deep contrast.
    A,
    /// Cool clean: neutral daylight, crisp edges, blue moonlit night.
    B,
    /// Soft painterly: lifted, pastel, rosy dusk and violet night.
    C,
}

impl Look {
    pub fn parse(s: &str) -> Look {
        match s.trim().to_ascii_lowercase().as_str() {
            "a" => Look::A,
            "b" => Look::B,
            "c" => Look::C,
            "today" | "old" => Look::Today,
            _ => Look::Final,
        }
    }
}

/// The look this process runs with (`CITYLIVE_LOOK`, read once).
pub fn current() -> Look {
    static L: OnceLock<Look> = OnceLock::new();
    *L.get_or_init(|| std::env::var("CITYLIVE_LOOK").map(|v| Look::parse(&v)).unwrap_or(Look::Final))
}

/// A per-channel colour grade (in 0..1 light): `y = ((x * gain) + lift * (1 - x)) ^ (1 / gamma)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grade {
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
}

impl Grade {
    pub const NONE: Grade = Grade { lift: [0.0; 3], gamma: [1.0; 3], gain: [1.0; 3] };

    fn lerp(a: &Grade, b: &Grade, t: f32) -> Grade {
        let l = |x: [f32; 3], y: [f32; 3]| [x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t, x[2] + (y[2] - x[2]) * t];
        Grade { lift: l(a.lift, b.lift), gamma: l(a.gamma, b.gamma), gain: l(a.gain, b.gain) }
    }

    #[inline]
    pub fn apply(&self, c: usize, x: f32) -> f32 {
        let y = (x * self.gain[c] + self.lift[c] * (1.0 - x)).clamp(0.0, 1.0);
        if self.gamma[c] == 1.0 {
            y
        } else {
            y.powf(1.0 / self.gamma[c])
        }
    }
}

/// Everything a look changes. [`Params::TODAY`] is the identity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// The frame grade at noon, at the golden hour and at night.
    pub day: Grade,
    pub gold: Grade,
    pub night: Grade,
    /// Night: share of the ground's night grade a wall or roof takes (today 1).
    pub wall_grade: f32,
    /// Night: extra share of its own material a wall keeps under the night LUT (today 0).
    pub wall_keep: f32,
    /// Night: how much of their brightness pale walls give back (today 0.5).
    pub pale_give: f32,
    /// Kit bake, night: the sky colour the walls take and how much (today #18223e, 0.36).
    pub night_sky: [u8; 3],
    pub night_cool: f32,
    /// Kit bake, night: added light (0..255 before the frame's LUT) on the
    /// face that catches the sky / moon, on the other face (the street's warm
    /// spill from below) and on the roofs (the sky's rim).
    pub rim_face: [f32; 3],
    pub spill_face: [f32; 3],
    pub rim_roof: [f32; 3],
    /// The spill's height fade in kit pixels above the ground (30 px a
    /// storey): full below `[0]`, gone at `[1]`. `[0.0, 0.0]` puts the spill
    /// on the whole face as a flat colour (round 1's A and C).
    pub spill_fade: [f32; 2],
    /// Grade the sky band with the same frame grade, so land and sky stay in
    /// one palette.
    pub grade_sky: bool,
    /// Kit bake: the low sun's warmth on the wall that faces it (today 1).
    pub sun_warm: f32,
    /// The distance haze, scaled (today 1).
    pub haze: f32,
}

impl Params {
    pub const TODAY: Params = Params {
        day: Grade::NONE,
        gold: Grade::NONE,
        night: Grade::NONE,
        wall_grade: 1.0,
        wall_keep: 0.0,
        pale_give: 0.5,
        night_sky: [0x18, 0x22, 0x3e],
        night_cool: 0.36,
        rim_face: [0.0; 3],
        spill_face: [0.0; 3],
        rim_roof: [0.0; 3],
        spill_fade: [0.0, 0.0],
        grade_sky: false,
        sun_warm: 1.0,
        haze: 1.0,
    };

    /// A, warm cinematic: teal in the shadows, amber in the light, a deep but
    /// lifted night where the walls are teal-blue and the street's sodium light
    /// climbs one face.
    pub const A: Params = Params {
        day: Grade { lift: [0.00, 0.015, 0.03], gamma: [1.0, 1.0, 1.0], gain: [1.05, 1.01, 0.94] },
        gold: Grade { lift: [0.01, 0.02, 0.05], gamma: [1.06, 1.0, 0.96], gain: [1.12, 1.0, 0.84] },
        night: Grade { lift: [0.008, 0.02, 0.03], gamma: [1.06, 1.10, 1.08], gain: [1.12, 1.06, 0.96] },
        wall_grade: 0.45,
        wall_keep: 0.12,
        pale_give: 0.25,
        night_sky: [0x14, 0x30, 0x40],
        night_cool: 0.40,
        rim_face: [8.0, 30.0, 44.0],
        spill_face: [70.0, 36.0, 6.0],
        rim_roof: [12.0, 36.0, 48.0],
        spill_fade: [0.0, 0.0],
        grade_sky: false,
        sun_warm: 1.45,
        haze: 0.9,
    };

    /// B, cool clean: neutral day with a crisp curve and little haze; a clear
    /// blue-white moonlit night, faces split light and dark, bright roof rims.
    pub const B: Params = Params {
        day: Grade { lift: [0.0, 0.0, 0.01], gamma: [0.96, 0.96, 0.97], gain: [1.02, 1.03, 1.05] },
        gold: Grade { lift: [0.0, 0.0, 0.015], gamma: [0.98, 0.98, 1.0], gain: [1.0, 1.0, 1.02] },
        night: Grade { lift: [0.004, 0.012, 0.04], gamma: [1.08, 1.12, 1.12], gain: [1.04, 1.10, 1.16] },
        wall_grade: 0.5,
        wall_keep: 0.14,
        pale_give: 0.2,
        night_sky: [0x26, 0x34, 0x5e],
        night_cool: 0.32,
        rim_face: [44.0, 60.0, 86.0],
        spill_face: [0.0, 0.0, 0.0],
        rim_roof: [56.0, 70.0, 96.0],
        spill_fade: [0.0, 0.0],
        grade_sky: false,
        sun_warm: 0.8,
        haze: 0.6,
    };

    /// B298 r2, the owner's pick "B + a little of A": B throughout, plus A's warm
    /// street spill at about half strength (red +38 before the LUT) on the
    /// face away from the sky, full on the ground floor and a half, fading
    /// out by ~10 m (100 px); the sky band takes the same grade.
    pub const FINAL: Params = Params {
        spill_face: [38.0, 20.0, 4.0],
        spill_fade: [45.0, 100.0],
        grade_sky: true,
        ..Params::B
    };

    /// C, soft painterly: low contrast, lifted pastel shadows, rosy evening,
    /// violet night where the walls keep most of their colour.
    pub const C: Params = Params {
        day: Grade { lift: [0.05, 0.045, 0.06], gamma: [1.04, 1.04, 1.03], gain: [0.98, 0.97, 0.97] },
        gold: Grade { lift: [0.07, 0.04, 0.07], gamma: [1.08, 1.02, 1.04], gain: [1.08, 0.98, 0.94] },
        night: Grade { lift: [0.035, 0.03, 0.06], gamma: [1.14, 1.12, 1.10], gain: [1.06, 1.0, 1.04] },
        wall_grade: 0.4,
        wall_keep: 0.18,
        pale_give: 0.15,
        night_sky: [0x2a, 0x26, 0x50],
        night_cool: 0.30,
        rim_face: [20.0, 18.0, 38.0],
        spill_face: [56.0, 32.0, 18.0],
        rim_roof: [26.0, 24.0, 44.0],
        spill_fade: [0.0, 0.0],
        grade_sky: false,
        sun_warm: 1.15,
        haze: 1.35,
    };

    pub fn of(look: Look) -> &'static Params {
        match look {
            Look::Today => &Params::TODAY,
            Look::Final => &Params::FINAL,
            Look::A => &Params::A,
            Look::B => &Params::B,
            Look::C => &Params::C,
        }
    }

    pub fn is_today(&self) -> bool {
        *self == Params::TODAY
    }

    /// B298 r3: the look's wall rules (less of the ground's night grade, more
    /// material, less pale give-back) are for walls only: a lot's flat ground
    /// (a square's paving, a park's lawn, a fountain's water) is drawn as
    /// ground so it takes the ground's grade.
    pub fn walls_only(&self) -> bool {
        !self.is_today() && self.wall_grade < 1.0
    }

    /// The frame grade for an ambient tint: noon, golden hour and night
    /// blended by the tint's brightness and warmth (the same night ramp as the
    /// ground grade's, `scene::ground_night_of`).
    pub fn grade_for(&self, tint: [f32; 3]) -> Grade {
        let lum = 0.2126 * tint[0] + 0.7152 * tint[1] + 0.0722 * tint[2];
        let night = ((0.62 - lum) / 0.36).clamp(0.0, 1.0);
        let warm = ((tint[0] - tint[2]) / 0.22).clamp(0.0, 1.0) * (1.0 - night);
        let g = Grade::lerp(&self.day, &self.gold, warm);
        Grade::lerp(&g, &self.night, night)
    }
}

/// The sky band's grade for this ambient tint (the band is already lit, so
/// this is the grade alone, no multiply), or `None` when the look leaves the
/// sky alone. Built once per sky bake.
pub fn sky_lut(tint: [f32; 3], p: &Params) -> Option<Box<crate::light::Lut>> {
    if !p.grade_sky {
        return None;
    }
    let g = p.grade_for(tint);
    if g == Grade::NONE {
        return None;
    }
    let mut l = Box::new([[0u8; 256]; 3]);
    for c in 0..3 {
        for v in 0..256 {
            l[c][v] = if v == 0 { 0 } else { (g.apply(c, v as f32 / 255.0) * 255.0).round().clamp(0.0, 255.0) as u8 };
        }
    }
    Some(l)
}

/// Grade a freshly painted sky band for the ambient tint it was painted
/// with (the caller pairs them, so the order the band and the light reach the
/// scene does not matter). No-op for a look that leaves the sky alone.
pub fn grade_band(px: &mut [crate::palette::Color], tint: [f32; 3]) {
    let Some(l) = sky_lut(tint, params()) else { return };
    for p in px.iter_mut() {
        let c = *p;
        *p = (c & 0xFF00_0000)
            | ((l[0][((c >> 16) & 0xFF) as usize] as u32) << 16)
            | ((l[1][((c >> 8) & 0xFF) as usize] as u32) << 8)
            | l[2][(c & 0xFF) as usize] as u32;
    }
}

/// The parameters this process runs with.
pub fn params() -> &'static Params {
    #[cfg(test)]
    {
        // render's own unit tests pin rules of the pre-B298 look (an untinted
        // noon, an untouched sky, nothing brighter than the lawn at night), so
        // they run under `today` unless a test picks a look with [`testing::with`].
        return Params::of(testing::LOOK.with(|c| c.get()));
    }
    #[allow(unreachable_code)]
    Params::of(current())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::Look;
    use std::cell::Cell;
    thread_local! {
        pub(crate) static LOOK: Cell<Look> = const { Cell::new(Look::Today) };
    }
    /// Run `f` with this thread on `look`.
    pub(crate) fn with<R>(look: Look, f: impl FnOnce() -> R) -> R {
        let old = LOOK.with(|c| c.replace(look));
        let r = f();
        LOOK.with(|c| c.set(old));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_is_the_identity() {
        assert!(Params::TODAY.is_today());
        assert_eq!(Look::parse("today"), Look::Today);
        assert_eq!(Look::parse(""), Look::Final);
        assert_eq!(Look::parse("x"), Look::Final);
        assert_eq!(Look::parse("B"), Look::B);
        for t in [[1.0, 1.0, 1.0], [0.9, 0.7, 0.5], [0.16, 0.22, 0.57]] {
            let g = Params::TODAY.grade_for(t);
            assert_eq!(g, Grade::NONE);
        }
    }

    #[test]
    fn final_is_b_plus_a_low_spill() {
        let f = Params::FINAL;
        let b = Params::B;
        // B's night floor exactly as in the samples the owner picked from.
        assert_eq!((f.night, f.wall_grade, f.wall_keep, f.pale_give), (b.night, b.wall_grade, b.wall_keep, b.pale_give));
        assert_eq!((f.night_sky, f.night_cool, f.rim_face, f.rim_roof), (b.night_sky, b.night_cool, b.rim_face, b.rim_roof));
        assert!((30.0..=40.0).contains(&f.spill_face[0]));
        assert!(f.spill_fade[0] < f.spill_fade[1] && f.spill_fade[1] <= 105.0);
        assert!(f.grade_sky && sky_lut([0.16, 0.22, 0.57], &f).is_some());
        assert!(sky_lut([0.16, 0.22, 0.57], &Params::TODAY).is_none());
    }

    #[test]
    fn the_looks_lift_the_night_floor() {
        for p in [&Params::A, &Params::B, &Params::C, &Params::FINAL] {
            assert!(!p.is_today());
            let g = p.grade_for([0.16, 0.22, 0.57]);
            for c in 0..3 {
                // A dark wall (40 of 255 under the night tint) comes up.
                let x = 40.0 * 0.2 / 255.0;
                assert!(g.apply(c, x) > x * 1.4, "{c}: {} vs {x}", g.apply(c, x));
            }
        }
    }
}
