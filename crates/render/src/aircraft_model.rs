//! B126 round 2 (D208): aircraft as real 3D-shaded models.
//!
//! the owner: "it is not that great to look at. It looks very flat they need to
//! have their own models and animation correction as well". Round 1 drew every
//! aircraft side-on, one flat sprite mirrored left or right. Now each kind is a
//! small triangle mesh built from its real dimensions (fuselage lofted from
//! elliptical sections, swept and tapered wings with dihedral and flaps, fin
//! and tailplane, nacelles and intakes, props and rotors, gear legs and
//! wheels, floats, an airship's envelope and gondola), drawn in the true
//! isometric projection at its own heading, pitch and bank, lit by the world's
//! sun ([`crate::light::LightState`], T107) with a sky ambient and a metal
//! highlight, painted in its operator's livery for the air era it flies in.
//! Its shadow is the same mesh projected along the sun onto the ground, offset
//! by the world's own shadow rule for its height.
//!
//! ## Scale (D205)
//!
//! Street things are real size; aircraft keep real ratios inside their class,
//! at one declared factor: **20 m a tile** ([`M_PER_TILE`], the same number
//! B216's airfield uses for footprints, so a drawn wing is the wing its
//! taxiway reserves). Street scale is 3.5 m a tile, so aircraft are drawn at
//! 0.175 of street scale. Heights follow the product view's own ratio of
//! vertical to horizontal pixels (10.29 : 9.14 px/m).
//!
//! ## Cost
//!
//! A sprite is rasterised (2x supersampled, z-buffered) the first time a pose
//! is needed and kept: the key is (kind, livery, era, heading in 64 steps,
//! pitch in 2° steps, bank in 5°, gear and flap settings, light bucket). A
//! frame pays a lookup and an alpha blit per aircraft, plus a few pixels of
//! lights. The cache is capped by bytes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::framebuffer::{Framebuffer, Sprite};
use crate::palette::{self, Color, TRANSPARENT};

/// The aircraft class factor (D205): metres a tile.
pub const M_PER_TILE: f32 = 20.0;
/// Headings a model is baked at.
pub const HEADINGS: usize = 64;
/// Supersampling of the bake (each axis).
const SS: f32 = 2.0;

type V3 = [f32; 3];

#[inline]
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
#[inline]
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn cross3(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
fn unit(a: V3) -> V3 {
    let n = dot(a, a).sqrt();
    if n < 1e-9 {
        [0.0, 0.0, 1.0]
    } else {
        mul(a, 1.0 / n)
    }
}

// ------------------------------------------------------------------ kinds

/// Every kind the city flies. The code is the sim's `AircraftKind::code`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Narrow,
    Wide,
    Turboprop,
    RegionalJet,
    Cessna,
    CropDuster,
    Seaplane,
    Banner,
    Cargo,
    Private,
    Helicopter,
    Airship,
    Military,
    Propliner,
}

pub const KINDS: [Kind; 14] = [
    Kind::Narrow,
    Kind::Wide,
    Kind::Turboprop,
    Kind::RegionalJet,
    Kind::Cessna,
    Kind::CropDuster,
    Kind::Seaplane,
    Kind::Banner,
    Kind::Cargo,
    Kind::Private,
    Kind::Helicopter,
    Kind::Airship,
    Kind::Military,
    Kind::Propliner,
];

impl Kind {
    pub fn from_code(c: u8) -> Kind {
        KINDS.get((c & 0x0f) as usize).copied().unwrap_or(Kind::Narrow)
    }
    pub fn code(self) -> u8 {
        KINDS.iter().position(|&k| k == self).unwrap_or(0) as u8
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Narrow => "narrow-body",
            Kind::Wide => "wide-body",
            Kind::Turboprop => "regional turboprop",
            Kind::RegionalJet => "regional jet",
            Kind::Cessna => "light single",
            Kind::CropDuster => "crop duster",
            Kind::Seaplane => "seaplane",
            Kind::Banner => "banner tug",
            Kind::Cargo => "cargo jet",
            Kind::Private => "business jet",
            Kind::Helicopter => "helicopter",
            Kind::Airship => "airship",
            Kind::Military => "military helicopter",
            Kind::Propliner => "propliner",
        }
    }
    pub fn liveries(self) -> u8 {
        match self {
            Kind::Narrow | Kind::Wide => 4,
            Kind::Turboprop | Kind::RegionalJet | Kind::Cargo | Kind::Banner | Kind::Helicopter | Kind::Propliner => 3,
            _ => 2,
        }
    }
    pub fn rotor(self) -> bool {
        matches!(self, Kind::Helicopter | Kind::Military)
    }
}

// ------------------------------------------------------------------ pose

/// How one aircraft is to be drawn this frame (filled from the sim's
/// `airmotion::Attitude`, or B216's planes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AirPose {
    pub kind: u8,
    pub livery: u8,
    /// Air era 0..3 (the vehicle ladder).
    pub era: u8,
    pub heading: (f32, f32),
    pub pitch: f32,
    pub bank: f32,
    pub gear: f32,
    pub flaps: f32,
    pub ground: bool,
    pub speed: f32,
    pub since_touch: f32,
    pub reverse: bool,
    pub landing_lights: bool,
    pub fade: f32,
    /// Set by the producer: this body carries a pose (old producers leave it
    /// false and the renderer falls back to the route heading).
    pub valid: bool,
    /// Set by the renderer: the ground under it is beyond the map (an
    /// approach from the backdrop): no beam pool, smoke or spray there.
    pub off_map: bool,
    /// B216 round 3: standing in an apron floodlight's pool (a parked
    /// aircraft at a lit stand): lit from the masts at night as well as by
    /// the sky.
    pub flood: bool,
}

impl Default for AirPose {
    fn default() -> Self {
        Self {
            kind: 0,
            livery: 0,
            era: 2,
            heading: (1.0, 0.0),
            pitch: 0.0,
            bank: 0.0,
            gear: 1.0,
            flaps: 0.0,
            ground: true,
            speed: 0.0,
            since_touch: -1.0,
            reverse: false,
            landing_lights: false,
            fade: 1.0,
            valid: false,
            off_map: false,
            flood: false,
        }
    }
}

/// The weather and light an aircraft is drawn in.
#[derive(Clone, Copy, Debug)]
pub struct AirEnv {
    pub light: crate::light::LightState,
    pub cloud: f32,
    pub temp_c: f32,
    pub rain: f32,
    pub wet: f32,
    pub fog: f32,
    /// 0..1 night (window glow).
    pub glow: f32,
    /// The first frame row of land (the sky band and its backdrop above):
    /// no shadow, pool, smoke or spray is drawn higher up (B126 r3).
    pub ground_top: f32,
}

impl Default for AirEnv {
    fn default() -> Self {
        let mut light = crate::light::LightState::from_sky(45.0, 160.0, -30.0, 0.0, 0.0);
        light.dir_strength = 0.85;
        Self { light, cloud: 0.1, temp_c: 15.0, rain: 0.0, wet: 0.0, fog: 0.0, glow: 0.0, ground_top: 0.0 }
    }
}

// ------------------------------------------------------------------ mesh

/// What a triangle is made of (its paint).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Part {
    Body,
    Hump,
    Wing,
    Flap,
    Fin,
    Tailplane,
    Nacelle,
    Intake,
    Spinner,
    Prop,
    Strut,
    Tyre,
    Float,
    Envelope,
    Gondola,
    Skid,
    Rotorhub,
    Glass,
    Banner,
}

impl Part {
    fn translucent(self) -> bool {
        matches!(self, Part::Prop)
    }
}

#[derive(Clone, Copy)]
struct Tri {
    p: [V3; 3],
    n: [V3; 3],
    part: Part,
}

#[derive(Default, Clone)]
struct Mesh {
    t: Vec<Tri>,
}

impl Mesh {
    fn tri(&mut self, p: [V3; 3], n: [V3; 3], part: Part) {
        self.t.push(Tri { p, n, part });
    }
    fn quad(&mut self, a: V3, b: V3, c: V3, d: V3, n: V3, part: Part) {
        self.tri([a, b, c], [n, n, n], part);
        self.tri([a, c, d], [n, n, n], part);
    }
    fn quad_n(&mut self, p: [V3; 4], n: [V3; 4], part: Part) {
        self.tri([p[0], p[1], p[2]], [n[0], n[1], n[2]], part);
        self.tri([p[0], p[2], p[3]], [n[0], n[2], n[3]], part);
    }

    /// A body lofted along x through superelliptical sections
    /// `(x, z_centre, half-width, half-height)`; `e` < 1 squares the section
    /// off (a cabin, a box body), 1 is an ellipse. Ends are capped.
    fn loft(&mut self, s: &[(f32, f32, f32, f32)], e: f32, segs: usize, part: Part) {
        let ring = |sec: (f32, f32, f32, f32), i: usize| -> (V3, V3) {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            let (c, sn) = (a.cos(), a.sin());
            let sc = c.signum() * c.abs().powf(e);
            let ss = sn.signum() * sn.abs().powf(e);
            let p = [sec.0, sec.2 * sc, sec.1 + sec.3 * ss];
            // The section's outward normal (an ellipse's gradient is a fair
            // stand-in for a superellipse at this size).
            let n = unit([0.0, sc / sec.2.max(0.01), ss / sec.3.max(0.01)]);
            (p, n)
        };
        for w in s.windows(2) {
            let (a, b) = (w[0], w[1]);
            let dx = (b.0 - a.0).abs().max(1e-3);
            let dr = ((b.2 + b.3) - (a.2 + a.3)) * 0.5;
            let dz = b.1 - a.1;
            let axial = -(dr + dz * 0.3) / dx * (b.0 - a.0).signum();
            for i in 0..segs {
                let (p0, mut n0) = ring(a, i);
                let (p1, mut n1) = ring(a, i + 1);
                let (p2, mut n2) = ring(b, i + 1);
                let (p3, mut n3) = ring(b, i);
                for n in [&mut n0, &mut n1, &mut n2, &mut n3] {
                    *n = unit([n[0] + axial, n[1], n[2]]);
                }
                self.quad_n([p0, p3, p2, p1], [n0, n3, n2, n1], part);
            }
        }
        for (sec, out) in [(s[0], -1.0f32), (s[s.len() - 1], 1.0)] {
            if sec.2 < 0.02 && sec.3 < 0.02 {
                continue;
            }
            let c = [sec.0, 0.0, sec.1];
            let n = [out, 0.0, 0.0];
            for i in 0..segs {
                let (p0, _) = ring(sec, i);
                let (p1, _) = ring(sec, i + 1);
                self.tri([c, p0, p1], [n, n, n], part);
            }
        }
    }

    /// A cylinder between two points (struts, wheels, rotor masts).
    fn cyl(&mut self, a: V3, b: V3, r: f32, segs: usize, part: Part, caps: bool) {
        let ax = unit(sub(b, a));
        let up = if ax[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let u = unit(cross3(ax, up));
        let v = cross3(ax, u);
        let at = |i: usize| -> V3 {
            let t = i as f32 / segs as f32 * std::f32::consts::TAU;
            add(mul(u, t.cos()), mul(v, t.sin()))
        };
        for i in 0..segs {
            let (d0, d1) = (at(i), at(i + 1));
            let (p0, p1) = (add(a, mul(d0, r)), add(a, mul(d1, r)));
            let (p2, p3) = (add(b, mul(d1, r)), add(b, mul(d0, r)));
            self.quad_n([p0, p1, p2, p3], [d0, d1, d1, d0], part);
            if caps {
                let nb = mul(ax, -1.0);
                self.tri([a, p1, p0], [nb, nb, nb], part);
                self.tri([b, p3, p2], [ax, ax, ax], part);
            }
        }
    }

    /// A flat disc (a prop's blur) centred at `c` with normal `n`.
    fn disc(&mut self, c: V3, n: V3, r: f32, part: Part) {
        let up = if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let u = unit(cross3(n, up));
        let v = cross3(n, u);
        let segs = 14;
        for i in 0..segs {
            let a0 = i as f32 / segs as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / segs as f32 * std::f32::consts::TAU;
            let p0 = add(c, add(mul(u, r * a0.cos()), mul(v, r * a0.sin())));
            let p1 = add(c, add(mul(u, r * a1.cos()), mul(v, r * a1.sin())));
            self.tri([c, p0, p1], [n, n, n], part);
        }
    }

    /// A lifting surface, both sides of the body: root leading edge at `x_le`,
    /// chords, half span from `y0` (the root, at the fuselage side) to `hs`,
    /// leading-edge sweep and dihedral in degrees, root height `z0`,
    /// thickness ratio `th`. `flap` (degrees) droops the inner trailing edge.
    #[allow(clippy::too_many_arguments)]
    fn wing(&mut self, x_le: f32, cr: f32, ct: f32, y0: f32, hs: f32, sweep: f32, dih: f32, z0: f32, th: f32, flap: f32, part: Part) {
        let tsw = sweep.to_radians().tan();
        let tdi = dih.to_radians().tan();
        // Planform at a span station y (positive): (x_le, chord, z).
        let at = |y: f32| -> (f32, f32, f32) {
            let f = ((y - y0) / (hs - y0).max(0.01)).clamp(0.0, 1.0);
            (x_le - tsw * (y - y0), cr + (ct - cr) * f, z0 + tdi * (y - y0))
        };
        let split = y0 + (hs - y0) * 0.62;
        let pieces: &[(f32, f32, bool)] = &[(y0, split, true), (split, hs, false)];
        for s in [1.0f32, -1.0] {
            for &(ya, yb, flapped) in pieces {
                let (la, ca, za) = at(ya);
                let (lb, cb, zb) = at(yb);
                let up = unit([0.0, -s * tdi, 1.0]);
                let dn = mul(up, -1.0);
                let hinge = if flapped && flap > 0.5 { 0.74 } else { 1.0 };
                let (ta, tb) = (th * ca * 0.5, th * cb * 0.5);
                // Main box: leading edge to the hinge.
                let p = |x: f32, y: f32, z: f32| [x, s * y, z];
                let a_le_t = p(la, ya, za + ta * 0.6);
                let b_le_t = p(lb, yb, zb + tb * 0.6);
                let a_h_t = p(la - ca * hinge, ya, za + ta * 0.3);
                let b_h_t = p(lb - cb * hinge, yb, zb + tb * 0.3);
                let a_le_b = p(la, ya, za - ta * 0.4);
                let b_le_b = p(lb, yb, zb - tb * 0.4);
                let a_h_b = p(la - ca * hinge, ya, za - ta * 0.2);
                let b_h_b = p(lb - cb * hinge, yb, zb - tb * 0.2);
                self.quad(a_le_t, b_le_t, b_h_t, a_h_t, up, part);
                self.quad(a_le_b, a_h_b, b_h_b, b_le_b, dn, part);
                let fwd = unit([1.0, s * tsw, 0.0]);
                self.quad(a_le_b, b_le_b, b_le_t, a_le_t, fwd, part);
                // The tip cap.
                if yb >= hs - 0.01 {
                    let out = [0.0, s, 0.0];
                    self.quad(b_le_b, b_h_b, b_h_t, b_le_t, out, part);
                }
                if hinge < 1.0 {
                    // The flap, drooped about the hinge line.
                    let fr = flap.to_radians();
                    let (fca, fcb) = (ca * (1.0 - hinge), cb * (1.0 - hinge));
                    let a_te = p(la - ca * hinge - fca * fr.cos(), ya, za - fca * fr.sin());
                    let b_te = p(lb - cb * hinge - fcb * fr.cos(), yb, zb - fcb * fr.sin());
                    let fn_up = unit([fr.sin(), -s * tdi, fr.cos()]);
                    self.quad(a_h_t, b_h_t, b_te, a_te, fn_up, Part::Flap);
                    self.quad(a_h_b, a_te, b_te, b_h_b, mul(fn_up, -1.0), Part::Flap);
                } else {
                    let back = [-1.0, 0.0, 0.0];
                    self.quad(a_h_t, b_h_t, b_h_b, a_h_b, back, part);
                }
            }
        }
    }

    /// A vertical fin from `(x_le, z0)`: chords, height, sweep, thickness.
    #[allow(clippy::too_many_arguments)]
    fn fin(&mut self, x_le: f32, cr: f32, ct: f32, h: f32, sweep: f32, z0: f32, t: f32, y: f32, part: Part) {
        let ts = sweep.to_radians().tan();
        let (a, b) = ([x_le, y, z0], [x_le - cr, y, z0]);
        let (c, d) = ([x_le - ts * h - ct, y, z0 + h], [x_le - ts * h, y, z0 + h]);
        for s in [1.0f32, -1.0] {
            let o = [0.0, s * t * 0.5, 0.0];
            self.quad(add(a, o), add(d, o), add(c, o), add(b, o), [0.0, s, 0.0], part);
        }
        let le = unit([1.0, 0.0, ts]);
        self.quad(
            add(a, [0.0, -t * 0.5, 0.0]),
            add(a, [0.0, t * 0.5, 0.0]),
            add(d, [0.0, t * 0.5, 0.0]),
            add(d, [0.0, -t * 0.5, 0.0]),
            le,
            part,
        );
        self.quad(
            add(d, [0.0, -t * 0.5, 0.0]),
            add(d, [0.0, t * 0.5, 0.0]),
            add(c, [0.0, t * 0.5, 0.0]),
            add(c, [0.0, -t * 0.5, 0.0]),
            [0.0, 0.0, 1.0],
            part,
        );
    }

    /// An engine nacelle: intake at `x` (front), length `l`, radius `r`.
    fn nacelle(&mut self, x: f32, y: f32, z: f32, l: f32, r: f32) {
        let s = [
            (x, z, r * 0.92, r * 0.92),
            (x - l * 0.15, z, r, r),
            (x - l * 0.75, z, r * 0.92, r * 0.92),
            (x - l, z, r * 0.55, r * 0.55),
        ];
        let sh: Vec<(f32, f32, f32, f32)> = s.iter().map(|&(a, b, c, d)| (a, b, c, d)).collect();
        let mut m = Mesh::default();
        m.loft(&sh, 1.0, 10, Part::Nacelle);
        for t in &mut m.t {
            for p in &mut t.p {
                p[1] += y;
            }
        }
        self.t.extend(m.t);
        self.disc([x + 0.01, y, z], [1.0, 0.0, 0.0], r * 0.8, Part::Intake);
    }

    /// A wheel (axle along y) touching the ground at `(x, y)`.
    fn wheel(&mut self, x: f32, y: f32, r: f32, w: f32) {
        self.cyl([x, y - w * 0.5, r], [x, y + w * 0.5, r], r, 8, Part::Tyre, true);
    }

    /// A gear leg from the body down to a wheel pair.
    fn gear_leg(&mut self, x: f32, y: f32, top: f32, r: f32, pairs: usize, down: f32) {
        if down <= 0.02 {
            return;
        }
        // Half-retracted: the leg is shorter and the wheels ride up into the bay.
        let lift = (1.0 - down) * (top - r);
        self.cyl([x, y, top], [x, y, r + lift], (r * 0.22).max(0.06), 5, Part::Strut, false);
        for i in 0..pairs {
            let dy = if pairs == 1 { 0.0 } else { (i as f32 - (pairs - 1) as f32 * 0.5) * r * 1.3 };
            self.cyl([x, y + dy - r * 0.3, r + lift], [x, y + dy + r * 0.3, r + lift], r, 8, Part::Tyre, true);
        }
    }

    fn transform(mut self, f: impl Fn(V3) -> V3) -> Self {
        for t in &mut self.t {
            for p in &mut t.p {
                *p = f(*p);
            }
        }
        self
    }
}

// ------------------------------------------------------------------ specs

/// The dimensions a model is built from (metres): length, span, fuselage
/// height above the ground on its gear, and the light positions.
#[derive(Clone, Copy, Debug)]
struct Shape {
    len: f32,
    span: f32,
    /// Fuselage centre above the ground (gear down).
    zc: f32,
    /// Fuselage half-height.
    rz: f32,
    /// Where the main gear stands (the pivot of a rotation).
    main_x: f32,
    /// Where the cabin windows run, x from..to.
    win: (f32, f32),
    /// Wingtip light positions (x, half span, z), the tail light (x, z), the
    /// fin top (x, z), the nose (x, z).
    tip: (f32, f32, f32),
    tail: (f32, f32),
    fin_top: (f32, f32),
    nose: (f32, f32),
    /// Rotor(s): (x, z, radius).
    rotors: [(f32, f32, f32); 2],
    rotor_n: usize,
    /// Engines' exhaust or prop positions for the effects: (x, y, z).
    engines: [(f32, f32, f32); 4],
    engine_n: usize,
}

fn shape(kind: Kind) -> Shape {
    let z = |x: f32, y: f32, zz: f32| (x, y, zz);
    let blank = Shape {
        len: 10.0,
        span: 10.0,
        zc: 1.5,
        rz: 0.6,
        main_x: 0.0,
        win: (0.0, 0.0),
        tip: (0.0, 5.0, 1.5),
        tail: (-5.0, 1.5),
        fin_top: (-4.5, 3.0),
        nose: (5.0, 1.5),
        rotors: [(0.0, 0.0, 0.0); 2],
        rotor_n: 0,
        engines: [(0.0, 0.0, 0.0); 4],
        engine_n: 0,
    };
    match kind {
        Kind::Narrow => Shape {
            len: 37.6, span: 35.8, zc: 3.1, rz: 2.0, main_x: -1.6, win: (12.0, -11.0),
            tip: (-8.6, 17.9, 3.6), tail: (-18.8, 4.6), fin_top: (-16.6, 11.8), nose: (18.8, 3.0),
            engines: [z(1.6, 5.75, 1.9), z(1.6, -5.75, 1.9), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 2, ..blank
        },
        Kind::Wide => Shape {
            len: 73.9, span: 64.8, zc: 5.0, rz: 3.1, main_x: -3.0, win: (27.0, -26.0),
            tip: (-20.0, 32.4, 6.6), tail: (-37.0, 7.5), fin_top: (-33.0, 18.5), nose: (37.0, 4.6),
            engines: [z(5.5, 9.6, 2.6), z(5.5, -9.6, 2.6), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 2, ..blank
        },
        Kind::Cargo => Shape {
            len: 70.7, span: 64.4, zc: 5.2, rz: 3.2, main_x: -3.0, win: (0.0, 0.0),
            tip: (-20.0, 32.2, 6.8), tail: (-35.0, 7.6), fin_top: (-31.5, 19.4), nose: (35.3, 5.0),
            engines: [z(8.0, 12.2, 2.8), z(8.0, -12.2, 2.8), z(1.5, 21.0, 3.4), z(1.5, -21.0, 3.4)], engine_n: 4, ..blank
        },
        Kind::Turboprop => Shape {
            len: 27.2, span: 27.1, zc: 1.9, rz: 1.4, main_x: -1.0, win: (8.5, -8.0),
            tip: (-1.6, 13.5, 3.3), tail: (-13.6, 2.6), fin_top: (-12.5, 7.6), nose: (13.6, 1.8),
            engines: [z(3.2, 4.1, 2.9), z(3.2, -4.1, 2.9), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 2, ..blank
        },
        Kind::RegionalJet => Shape {
            len: 36.2, span: 24.9, zc: 2.1, rz: 1.35, main_x: -3.0, win: (12.0, -9.0),
            tip: (-7.5, 12.4, 2.0), tail: (-18.1, 3.0), fin_top: (-16.8, 7.5), nose: (18.1, 2.0),
            engines: [z(-10.0, 2.4, 3.0), z(-10.0, -2.4, 3.0), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 2, ..blank
        },
        Kind::Private => Shape {
            len: 17.7, span: 14.6, zc: 1.3, rz: 0.9, main_x: -1.5, win: (4.5, -3.0),
            tip: (-3.0, 7.3, 1.2), tail: (-8.8, 1.9), fin_top: (-8.0, 4.3), nose: (8.85, 1.2),
            engines: [z(-4.5, 1.6, 2.0), z(-4.5, -1.6, 2.0), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 2, ..blank
        },
        Kind::Propliner => Shape {
            len: 32.2, span: 35.8, zc: 2.6, rz: 1.75, main_x: -0.5, win: (10.0, -10.0),
            tip: (-5.0, 17.9, 3.5), tail: (-16.1, 3.4), fin_top: (-14.6, 8.7), nose: (16.1, 2.6),
            engines: [z(4.6, 5.0, 2.4), z(4.6, -5.0, 2.4), z(3.6, 10.0, 2.7), z(3.6, -10.0, 2.7)], engine_n: 4, ..blank
        },
        Kind::Cessna => Shape {
            len: 8.3, span: 11.0, zc: 1.3, rz: 0.65, main_x: -0.3, win: (1.6, 0.0),
            tip: (0.0, 5.5, 2.2), tail: (-4.1, 1.5), fin_top: (-3.9, 2.7), nose: (4.15, 1.2),
            engines: [z(4.2, 0.0, 1.2), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 1, ..blank
        },
        Kind::Seaplane => Shape {
            len: 9.2, span: 14.6, zc: 2.0, rz: 0.75, main_x: 0.0, win: (1.6, 0.0),
            tip: (0.2, 7.3, 3.0), tail: (-4.6, 2.2), fin_top: (-4.3, 3.6), nose: (4.6, 1.9),
            engines: [z(4.7, 0.0, 1.9), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 1, ..blank
        },
        Kind::CropDuster => Shape {
            len: 10.2, span: 15.6, zc: 1.4, rz: 0.7, main_x: 1.2, win: (0.6, -0.4),
            tip: (0.3, 7.8, 1.3), tail: (-5.1, 1.5), fin_top: (-4.8, 3.2), nose: (5.1, 1.5),
            engines: [z(5.2, 0.0, 1.5), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 1, ..blank
        },
        Kind::Banner => Shape {
            len: 6.9, span: 10.7, zc: 1.1, rz: 0.55, main_x: 1.0, win: (1.0, -0.4),
            tip: (0.0, 5.35, 2.0), tail: (-3.45, 1.1), fin_top: (-3.3, 2.1), nose: (3.45, 1.1),
            engines: [z(3.5, 0.0, 1.1), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0), z(0.0, 0.0, 0.0)], engine_n: 1, ..blank
        },
        Kind::Helicopter => Shape {
            len: 10.2, span: 10.2, zc: 1.4, rz: 0.95, main_x: 0.0, win: (2.6, 0.5),
            tip: (-1.0, 0.8, 0.8), tail: (-5.6, 2.0), fin_top: (-5.4, 2.9), nose: (2.8, 1.2),
            rotors: [(0.0, 3.4, 5.1), (0.0, 0.0, 0.0)], rotor_n: 1, ..blank
        },
        Kind::Military => Shape {
            len: 30.1, span: 18.3, zc: 2.1, rz: 1.75, main_x: -2.0, win: (6.5, -4.0),
            tip: (0.0, 1.9, 1.6), tail: (-8.0, 2.5), fin_top: (-6.6, 5.8), nose: (7.8, 1.9),
            rotors: [(6.0, 5.0, 9.15), (-6.4, 5.9, 9.15)], rotor_n: 2, ..blank
        },
        Kind::Airship => Shape {
            len: 150.0, span: 30.0, zc: 18.0, rz: 12.5, main_x: 0.0, win: (48.0, 38.0),
            tip: (-60.0, 15.0, 18.0), tail: (-75.0, 18.0), fin_top: (-62.0, 33.0), nose: (75.0, 18.0),
            engines: [z(10.0, 9.0, 6.5), z(10.0, -9.0, 6.5), z(-30.0, 8.0, 7.5), z(-30.0, -8.0, 7.5)], engine_n: 4, ..blank
        },
    }
}

/// Gear and flap settings a mesh is built at (each three steps).
fn gear_q(g: f32) -> u8 {
    if g > 0.85 {
        2
    } else if g > 0.15 {
        1
    } else {
        0
    }
}
fn flap_q(f: f32) -> u8 {
    if f > 0.7 {
        2
    } else if f > 0.15 {
        1
    } else {
        0
    }
}

/// Build the model of `kind` at a gear and flap setting.
fn build(kind: Kind, gear: u8, flaps: u8) -> Mesh {
    let mut m = Mesh::default();
    let down = [0.0, 0.5, 1.0][gear as usize];
    let s = shape(kind);
    match kind {
        Kind::Narrow | Kind::Wide | Kind::Cargo | Kind::RegionalJet | Kind::Private | Kind::Turboprop | Kind::Propliner => {
            airliner(&mut m, kind, &s, down, flaps)
        }
        Kind::Cessna | Kind::Seaplane | Kind::Banner | Kind::CropDuster => light(&mut m, kind, &s),
        Kind::Helicopter => helicopter(&mut m, &s),
        Kind::Military => tandem(&mut m, &s),
        Kind::Airship => airship(&mut m, &s),
    }
    m
}

fn airliner(m: &mut Mesh, kind: Kind, s: &Shape, down: f32, flaps: u8) {
    let l = s.len * 0.5;
    let (zc, r) = (s.zc, s.rz);
    let flap_deg = [0.0, 14.0, 34.0][flaps as usize];
    // Fuselage: nose cone, barrel, tail cone sweeping up to the fin.
    let nose = match kind {
        Kind::Wide | Kind::Cargo => 0.11,
        Kind::Propliner => 0.12,
        _ => 0.10,
    } * s.len;
    let tail = 0.26 * s.len;
    let up = r * 0.75;
    let sec = vec![
        (l, zc - r * 0.15, r * 0.06, r * 0.06),
        (l - nose * 0.12, zc - r * 0.08, r * 0.45, r * 0.42),
        (l - nose * 0.4, zc - r * 0.02, r * 0.82, r * 0.82),
        (l - nose, zc, r, r),
        (-l + tail, zc, r, r),
        (-l + tail * 0.55, zc + up * 0.35, r * 0.78, r * 0.72),
        (-l + tail * 0.15, zc + up * 0.85, r * 0.32, r * 0.30),
        (-l, zc + up, r * 0.08, r * 0.10),
    ];
    m.loft(&sec, 1.0, 16, Part::Body);
    // Cockpit glass: a dark band round the nose top.
    let gx = l - nose * 0.55;
    m.loft(
        &[(gx + nose * 0.25, zc + r * 0.25, r * 0.55, r * 0.35), (gx - nose * 0.05, zc + r * 0.42, r * 0.80, r * 0.42)],
        1.0,
        12,
        Part::Glass,
    );
    // A 747-class freighter's upper deck hump.
    if kind == Kind::Cargo {
        m.loft(
            &[
                (l - nose * 0.3, zc + r * 0.55, r * 0.15, r * 0.15),
                (l - nose * 1.1, zc + r * 0.75, r * 0.62, r * 0.55),
                (l - s.len * 0.32, zc + r * 0.72, r * 0.62, r * 0.55),
                (l - s.len * 0.42, zc + r * 0.55, r * 0.2, r * 0.2),
            ],
            1.0,
            12,
            Part::Hump,
        );
    }
    // Wing.
    let (high, sweep, dih, cr, ct, th) = match kind {
        Kind::Wide => (false, 31.0, 6.0, 13.0, 2.6, 0.12),
        Kind::Cargo => (false, 37.0, 7.0, 13.0, 3.6, 0.12),
        Kind::Narrow => (false, 25.0, 5.0, 6.1, 1.5, 0.13),
        Kind::RegionalJet => (false, 26.0, 4.0, 4.6, 1.3, 0.12),
        Kind::Private => (false, 15.0, 3.0, 2.7, 1.0, 0.12),
        Kind::Turboprop => (true, 3.0, 0.0, 2.6, 1.4, 0.16),
        _ => (false, 4.0, 5.0, 4.8, 1.8, 0.16),
    };
    let hs = s.span * 0.5;
    let x_le = match kind {
        Kind::Turboprop => 1.4,
        Kind::RegionalJet => -2.0,
        Kind::Private => 0.2,
        Kind::Propliner => 3.4,
        _ => cr * 0.55,
    };
    let wz = if high { zc + r * 0.88 } else { zc - r * 0.55 };
    m.wing(x_le, cr, ct, r * 0.85, hs, sweep, dih, wz, th, flap_deg, Part::Wing);
    // Winglets on the modern jets.
    if matches!(kind, Kind::Narrow | Kind::Private) {
        let (tx, tz) = (x_le - (hs - r) * sweep.to_radians().tan(), wz + (hs - r) * dih.to_radians().tan());
        for side in [1.0f32, -1.0] {
            m.fin(tx, ct, ct * 0.4, s.span * 0.05, 30.0, tz, 0.12, side * hs, Part::Fin);
        }
    }
    // Tail: fin and tailplane (T-tail on the regional and business jets and
    // the turboprop).
    let t_tail = matches!(kind, Kind::RegionalJet | Kind::Private | Kind::Turboprop);
    let fin_h = s.fin_top.1 - (zc + r * 0.5);
    let fin_cr = s.len * if t_tail { 0.15 } else { 0.17 };
    let fin_x = -l + tail * 0.62;
    m.fin(fin_x, fin_cr, fin_cr * 0.42, fin_h, if kind == Kind::Propliner { 30.0 } else { 38.0 }, zc + r * 0.5, r * 0.18, 0.0, Part::Fin);
    let tp_span = s.span * if t_tail { 0.30 } else { 0.34 };
    let (tp_x, tp_z) = if t_tail {
        (fin_x - fin_h * 38f32.to_radians().tan() + fin_cr * 0.1, s.fin_top.1 - 0.1)
    } else {
        (-l + tail * 0.5, zc + up * 0.4)
    };
    m.wing(tp_x, fin_cr * 0.62, fin_cr * 0.28, r * 0.25, tp_span * 0.5, 30.0, if t_tail { 0.0 } else { 6.0 }, tp_z, 0.10, 0.0, Part::Tailplane);
    // Engines.
    match kind {
        Kind::Narrow | Kind::Wide | Kind::Cargo => {
            let (er, el) = match kind {
                Kind::Wide => (1.75, 7.3),
                Kind::Cargo => (1.3, 5.6),
                _ => (1.05, 4.4),
            };
            for e in &s.engines[..s.engine_n] {
                // Hung under the wing on a pylon, the intake well ahead of the
                // leading edge at its span station (swept wings put the outer
                // engines further back).
                let y = e.1.abs();
                let le = x_le - sweep.to_radians().tan() * (y - r * 0.85).max(0.0);
                let wz_y = wz + dih.to_radians().tan() * (y - r * 0.85).max(0.0);
                let front = le + el * 0.45;
                let ez = wz_y - er * 1.15;
                m.nacelle(front, e.1, ez, el, er);
                m.fin(le + el * 0.15, el * 0.75, el * 0.6, wz_y - (ez + er * 0.7), 0.0, ez + er * 0.7, 0.25, e.1, Part::Wing);
            }
        }
        Kind::RegionalJet | Kind::Private => {
            let (er, el) = if kind == Kind::Private { (0.48, 2.6) } else { (0.75, 3.6) };
            for e in &s.engines[..s.engine_n] {
                m.nacelle(e.0 + el * 0.5, e.1, e.2, el, er);
                m.quad(
                    [e.0, e.1.signum() * r * 0.6, e.2 - 0.1],
                    [e.0 + el * 0.4, e.1.signum() * r * 0.6, e.2 - 0.1],
                    [e.0 + el * 0.4, e.1 - e.1.signum() * er * 0.7, e.2],
                    [e.0, e.1 - e.1.signum() * er * 0.7, e.2],
                    [0.0, 0.0, 1.0],
                    Part::Wing,
                );
            }
        }
        Kind::Turboprop | Kind::Propliner => {
            let (nr, nl, pr) = if kind == Kind::Turboprop { (0.62, 4.6, 1.95) } else { (0.75, 4.2, 2.3) };
            for e in &s.engines[..s.engine_n] {
                let ez = if high { wz - 0.25 } else { e.2 };
                let mut nm = Mesh::default();
                nm.loft(
                    &[(e.0 + 0.6, ez, nr * 0.35, nr * 0.35), (e.0, ez, nr, nr), (e.0 - nl * 0.7, ez - 0.1, nr * 0.9, nr * 0.95), (e.0 - nl, ez, nr * 0.3, nr * 0.3)],
                    1.0,
                    10,
                    Part::Nacelle,
                );
                nm.loft(&[(e.0 + 0.95, ez, 0.02, 0.02), (e.0 + 0.6, ez, nr * 0.38, nr * 0.38)], 1.0, 8, Part::Spinner);
                let y = e.1;
                m.t.extend(nm.transform(|p| [p[0], p[1] + y, p[2]]).t);
                m.disc([e.0 + 0.7, e.1, ez], [1.0, 0.0, 0.0], pr, Part::Prop);
            }
        }
        _ => {}
    }
    // Gear: nose and mains (four-wheel bogies on the big jets).
    let wr = (r * 0.22).clamp(0.3, 0.75);
    let belly = zc - r * 0.85;
    let main_y = match kind {
        Kind::Wide | Kind::Cargo => 5.5,
        Kind::Turboprop => 2.0,
        _ => (r * 1.9).max(1.2),
    };
    let pairs = if matches!(kind, Kind::Wide | Kind::Cargo) { 2 } else { 1 };
    m.gear_leg(l - nose * 1.1, 0.0, belly, wr * 0.8, 1, down);
    for side in [1.0f32, -1.0] {
        m.gear_leg(s.main_x, side * main_y, belly.max(wz), wr, pairs, down);
    }
}

fn light(m: &mut Mesh, kind: Kind, s: &Shape) {
    let l = s.len * 0.5;
    let (zc, r) = (s.zc, s.rz);
    let ry = r * 0.85;
    // Cabin-and-cowling body, squared off, tapering to a slim tail.
    let duster = kind == Kind::CropDuster;
    let sec = vec![
        (l, zc - r * 0.1, ry * 0.45, r * 0.45),
        (l - 0.3, zc, ry * 0.75, r * 0.75),
        (l - s.len * 0.32, zc + r * 0.1, ry, r),
        (l - s.len * 0.45, zc + r * 0.05, ry * 0.95, r * if duster { 0.85 } else { 0.95 }),
        (-l + s.len * 0.12, zc + r * 0.25, ry * 0.22, r * 0.25),
        (-l, zc + r * 0.3, ry * 0.12, r * 0.15),
    ];
    m.loft(&sec, 0.7, 12, Part::Body);
    // Cabin glass (a duster's canopy is a hump behind the long nose).
    let gx = l - s.len * if duster { 0.5 } else { 0.33 };
    m.loft(
        &[(gx + 0.6, zc + r * 0.55, ry * 0.5, r * 0.25), (gx - 0.3, zc + r * 0.9, ry * 0.75, r * 0.32), (gx - 1.0, zc + r * 0.6, ry * 0.4, r * 0.2)],
        0.8,
        10,
        Part::Glass,
    );
    // Wing: high on the Cessna, the floatplane and the cub; low on the duster.
    let high = !duster;
    let chord = s.span * if duster { 0.13 } else { 0.14 };
    let wz = if high { zc + r * 0.95 } else { zc - r * 0.6 };
    m.wing(l - s.len * 0.36, chord, chord * if duster { 0.8 } else { 0.95 }, ry * 0.8, s.span * 0.5, 0.0, if high { 1.5 } else { 6.0 }, wz, 0.12, 0.0, Part::Wing);
    if high {
        // Struts from the lower fuselage to mid-span.
        for side in [1.0f32, -1.0] {
            m.cyl([l - s.len * 0.42, side * ry * 0.8, zc - r * 0.6], [l - s.len * 0.42, side * s.span * 0.28, wz - 0.05], 0.05, 4, Part::Strut, false);
        }
    }
    // Tail.
    m.fin(-l + s.len * 0.18, s.len * 0.16, s.len * 0.07, s.fin_top.1 - (zc + r * 0.25), 30.0, zc + r * 0.25, 0.08, 0.0, Part::Fin);
    m.wing(-l + s.len * 0.16, s.len * 0.12, s.len * 0.08, 0.1, s.span * 0.17, 5.0, 0.0, zc + r * 0.3, 0.08, 0.0, Part::Tailplane);
    // The prop.
    m.loft(&[(l + 0.25, zc - r * 0.1, 0.02, 0.02), (l, zc - r * 0.1, ry * 0.3, r * 0.3)], 1.0, 8, Part::Spinner);
    m.disc([l + 0.1, 0.0, zc - r * 0.1], [1.0, 0.0, 0.0], s.span * if duster { 0.09 } else { 0.085 }, Part::Prop);
    match kind {
        Kind::Seaplane => {
            // Floats on struts.
            for side in [1.0f32, -1.0] {
                let y = side * 1.3;
                let mut f = Mesh::default();
                f.loft(
                    &[(l - 0.3, 0.45, 0.05, 0.05), (l - 1.0, 0.38, 0.32, 0.30), (-l + 2.6, 0.36, 0.35, 0.33), (-l + 1.3, 0.48, 0.08, 0.08)],
                    0.8,
                    10,
                    Part::Float,
                );
                m.t.extend(f.transform(|p| [p[0], p[1] + y, p[2]]).t);
                for dx in [l - 2.2, l - 4.6] {
                    m.cyl([dx, y, 0.6], [dx, side * ry * 0.6, zc - r * 0.7], 0.05, 4, Part::Strut, false);
                }
            }
        }
        Kind::CropDuster | Kind::Banner => {
            // Taildragger: mains forward, a tail wheel.
            for side in [1.0f32, -1.0] {
                m.cyl([s.main_x, side * 0.2, zc - r * 0.7], [s.main_x + 0.2, side * 1.1, 0.3], 0.06, 4, Part::Strut, false);
                m.wheel(s.main_x + 0.2, side * 1.1, 0.3, 0.18);
            }
            m.wheel(-l + 0.3, 0.0, 0.12, 0.08);
            if duster {
                // The spray bar along the trailing edge.
                m.cyl([l - s.len * 0.36 - chord, s.span * 0.42, wz - 0.2], [l - s.len * 0.36 - chord, -s.span * 0.42, wz - 0.2], 0.04, 4, Part::Strut, false);
            }
        }
        _ => {
            // Fixed tricycle gear with spats.
            for side in [1.0f32, -1.0] {
                m.cyl([s.main_x, side * 0.3, zc - r * 0.7], [s.main_x - 0.1, side * 1.25, 0.28], 0.05, 4, Part::Strut, false);
                m.wheel(s.main_x - 0.1, side * 1.25, 0.28, 0.16);
            }
            m.cyl([l - 0.8, 0.0, zc - r * 0.7], [l - 0.7, 0.0, 0.25], 0.05, 4, Part::Strut, false);
            m.wheel(l - 0.7, 0.0, 0.24, 0.12);
        }
    }
}

fn helicopter(m: &mut Mesh, s: &Shape) {
    let zc = s.zc;
    // The pod: a rounded cabin with a glazed nose, a tail boom, a shrouded
    // tail rotor (fenestron) and skids.
    m.loft(
        &[
            (2.9, zc - 0.25, 0.08, 0.1),
            (2.6, zc - 0.15, 0.62, 0.62),
            (1.6, zc + 0.05, 0.85, 0.95),
            (-0.4, zc + 0.1, 0.85, 0.95),
            (-1.6, zc + 0.35, 0.55, 0.6),
            (-2.0, zc + 0.5, 0.3, 0.32),
            (-5.2, zc + 0.75, 0.18, 0.2),
            (-5.6, zc + 0.8, 0.12, 0.15),
        ],
        0.85,
        12,
        Part::Body,
    );
    m.loft(&[(2.75, zc + 0.05, 0.45, 0.35), (2.0, zc + 0.55, 0.78, 0.5), (1.2, zc + 0.75, 0.6, 0.35)], 0.9, 10, Part::Glass);
    // Engine fairing and the mast.
    m.loft(&[(1.0, zc + 1.0, 0.05, 0.05), (0.6, zc + 1.05, 0.45, 0.35), (-1.6, zc + 0.9, 0.35, 0.3), (-2.1, zc + 0.75, 0.05, 0.05)], 0.8, 10, Part::Body);
    m.cyl([0.0, 0.0, zc + 1.3], [0.0, 0.0, s.rotors[0].1], 0.12, 6, Part::Rotorhub, false);
    m.loft(&[(0.35, s.rotors[0].1, 0.05, 0.05), (0.0, s.rotors[0].1, 0.3, 0.12), (-0.35, s.rotors[0].1, 0.05, 0.05)], 1.0, 8, Part::Rotorhub);
    // Fin with the shrouded tail rotor.
    m.fin(-4.8, 1.0, 0.6, 1.4, 35.0, zc + 0.6, 0.12, 0.0, Part::Fin);
    m.wing(-4.1, 0.6, 0.45, 0.15, 1.0, 5.0, 0.0, zc + 0.7, 0.1, 0.0, Part::Tailplane);
    // Skids.
    for side in [1.0f32, -1.0] {
        let y = side * 1.05;
        m.cyl([1.9, y, 0.08], [-1.8, y, 0.08], 0.06, 5, Part::Skid, false);
        m.cyl([1.9, y, 0.08], [2.2, y, 0.25], 0.06, 5, Part::Skid, false);
        for x in [1.1, -1.0] {
            m.cyl([x, y, 0.08], [x, side * 0.55, zc - 0.7], 0.05, 4, Part::Skid, false);
        }
    }
}

fn tandem(m: &mut Mesh, s: &Shape) {
    let zc = s.zc;
    // A long box body, the cockpit at the front, the aft pylon high.
    m.loft(
        &[
            (7.9, zc - 0.5, 0.2, 0.3),
            (7.4, zc - 0.2, 1.2, 1.3),
            (6.0, zc, 1.85, 1.75),
            (-6.0, zc, 1.85, 1.75),
            (-7.6, zc + 0.5, 1.5, 1.3),
            (-8.0, zc + 0.9, 0.6, 0.5),
        ],
        0.55,
        12,
        Part::Body,
    );
    m.loft(&[(7.7, zc - 0.1, 0.9, 0.5), (6.8, zc + 0.7, 1.4, 0.65), (5.8, zc + 1.0, 1.0, 0.4)], 0.8, 10, Part::Glass);
    // The forward rotor pylon and the tall aft pylon.
    m.loft(&[(6.8, zc + 1.6, 0.3, 0.3), (6.2, zc + 2.3, 0.65, 0.7), (5.5, zc + 2.0, 0.5, 0.5), (4.8, zc + 1.6, 0.2, 0.2)], 0.7, 10, Part::Body);
    m.fin(-3.5, 4.0, 2.4, 3.6, 25.0, zc + 1.4, 1.0, 0.0, Part::Fin);
    m.loft(&[(-4.5, zc + 1.5, 0.3, 0.3), (-4.5, zc + 3.7, 1.0, 1.0)], 0.6, 8, Part::Body);
    // Side fuel sponsons.
    for side in [1.0f32, -1.0] {
        let mut f = Mesh::default();
        f.loft(&[(3.5, zc - 0.9, 0.1, 0.1), (2.8, zc - 0.9, 0.55, 0.6), (-4.5, zc - 0.9, 0.55, 0.6), (-5.2, zc - 0.9, 0.1, 0.1)], 0.6, 8, Part::Body);
        m.t.extend(f.transform(|p| [p[0], p[1] + side * 1.95, p[2]]).t);
    }
    for (x, z) in [(s.rotors[0].0, s.rotors[0].1), (s.rotors[1].0, s.rotors[1].1)] {
        m.cyl([x, 0.0, z - 0.8], [x, 0.0, z], 0.2, 6, Part::Rotorhub, false);
        m.loft(&[(x + 0.5, z, 0.05, 0.05), (x, z, 0.45, 0.18), (x - 0.5, z, 0.05, 0.05)], 1.0, 8, Part::Rotorhub);
    }
    // Four wheels.
    for (x, y) in [(5.0, 1.4), (5.0, -1.4), (-3.0, 1.6), (-3.0, -1.6)] {
        m.cyl([x, y * 0.6, zc - 1.2], [x, y, 0.45], 0.1, 4, Part::Strut, false);
        m.wheel(x, y, 0.45, 0.35);
    }
}

/// An airship envelope's radius along its length (0 nose .. 1 tail), as a
/// share of the greatest: a blunt elliptical nose, the widest point a third
/// back, a long taper with no kink between them.
fn envelope(t: f32) -> f32 {
    let m = 0.34;
    if t < m {
        let u = (m - t) / m;
        (1.0 - u * u).max(0.0).sqrt()
    } else {
        let u = (t - m) / (1.0 - m);
        (1.0 - u.powf(1.8)).max(0.0).powf(0.75).max(0.04)
    }
}

fn airship(m: &mut Mesh, s: &Shape) {
    let (zc, r) = (s.zc, s.rz);
    let l = s.len * 0.5;
    // The envelope: a long body of revolution, blunt nose, long taper.
    let mut sec = Vec::new();
    for i in 0..=26 {
        let t = i as f32 / 26.0;
        let x = l - t * s.len;
        let prof = envelope(t);
        sec.push((x, zc, (r * prof).max(0.2), (r * prof).max(0.2)));
    }
    m.loft(&sec, 1.0, 18, Part::Envelope);
    // Cruciform fins at the tail.
    let fx = -l + s.len * 0.2;
    m.fin(fx, s.len * 0.17, s.len * 0.09, r * 1.05, 25.0, zc + r * 0.35, 0.6, 0.0, Part::Fin);
    m.fin(fx, s.len * 0.17, s.len * 0.09, r * 1.0, 25.0, zc - r * 1.35, 0.6, 0.0, Part::Fin);
    m.wing(fx, s.len * 0.17, s.len * 0.09, r * 0.35, r * 1.4, 25.0, 0.0, zc, 0.04, 0.0, Part::Tailplane);
    // Control gondola under the nose and the engine cars, hung close under
    // the envelope.
    let bottom = |x: f32| -> f32 {
        zc - r * envelope(((l - x) / s.len).clamp(0.0, 1.0))
    };
    let gz = bottom(l - 29.0) - 1.2;
    m.loft(&[(l - 22.0, gz + 0.3, 0.4, 0.5), (l - 24.0, gz, 1.6, 1.4), (l - 34.0, gz, 1.6, 1.3), (l - 36.0, gz + 0.4, 0.4, 0.4)], 0.6, 10, Part::Gondola);
    for e in &s.engines[..s.engine_n] {
        let ez = bottom(e.0) + 2.2;
        let mut f = Mesh::default();
        let y = e.1.signum() * (r * 0.62);
        f.loft(&[(e.0 + 3.0, ez, 0.3, 0.3), (e.0 + 2.0, ez, 1.2, 1.2), (e.0 - 2.5, ez, 1.0, 1.0), (e.0 - 3.5, ez, 0.3, 0.3)], 0.8, 8, Part::Gondola);
        m.t.extend(f.transform(|p| [p[0], p[1] + y, p[2]]).t);
        m.disc([e.0 - 3.7, y, ez], [1.0, 0.0, 0.0], 2.2, Part::Prop);
    }
}

// ------------------------------------------------------------------ liveries

/// The paint of one operator in one era.
#[derive(Clone, Copy, Debug)]
pub struct Livery {
    pub name: &'static str,
    /// Upper fuselage.
    pub top: Color,
    /// Lower fuselage.
    pub belly: Color,
    /// The cheat line along the windows.
    pub line: Color,
    /// The fin.
    pub fin: Color,
    /// A mark on the fin (a disc or a band).
    pub mark: Color,
    /// Nacelles.
    pub engine: Color,
    pub wing: Color,
    /// Bare metal (specular).
    pub metal: bool,
    /// The belly colour sweeps up the rear (the modern look).
    pub sweep: bool,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    palette::rgb(r, g, b)
}

const WHITE: Color = rgb(0xf3, 0xf4, 0xf6);
const METAL: Color = rgb(0xc4, 0xc9, 0xcf);
const GREY: Color = rgb(0xa8, 0xae, 0xb6);
const WING: Color = rgb(0xb8, 0xbd, 0xc4);

/// Four airlines (invented), each with its colour, flown in every era.
const AIRLINES: [(&str, Color, Color); 4] = [
    ("Larkspur Air", rgb(0x2a, 0x4e, 0x96), rgb(0xe8, 0xb8, 0x3a)),
    ("Cardinal Airways", rgb(0xb4, 0x26, 0x2a), rgb(0xf2, 0xe6, 0xd0)),
    ("Tern Atlantic", rgb(0x1a, 0x76, 0x72), rgb(0xe8, 0x7a, 0x26)),
    ("Northwind", rgb(0x26, 0x4a, 0x34), rgb(0xd8, 0xdc, 0xe0)),
];

/// The livery of `kind`, `i`, in air era `era` (0 pioneers, 1 bare-metal
/// jets, 2 white tops, 3 today). Every name is invented.
pub fn livery(kind: Kind, i: u8, era: u8) -> Livery {
    let base = Livery {
        name: "",
        top: WHITE,
        belly: GREY,
        line: GREY,
        fin: WHITE,
        mark: GREY,
        engine: GREY,
        wing: WING,
        metal: false,
        sweep: false,
    };
    let airline = |a: usize| -> Livery {
        let (name, c, acc) = AIRLINES[a % 4];
        match era {
            0 | 1 => Livery { name, top: if era == 1 { WHITE } else { METAL }, belly: METAL, line: c, fin: c, mark: acc, engine: METAL, wing: METAL, metal: true, sweep: false },
            2 => Livery { name, top: WHITE, belly: GREY, line: c, fin: c, mark: WHITE, engine: GREY, wing: WING, metal: false, sweep: false },
            _ => Livery { name, top: WHITE, belly: c, line: WHITE, fin: c, mark: acc, engine: c, wing: WING, metal: false, sweep: true },
        }
    };
    match kind {
        Kind::Narrow | Kind::Wide | Kind::Propliner => airline(i as usize),
        Kind::RegionalJet | Kind::Turboprop => {
            let mut l = airline(i as usize + 1);
            l.name = ["Larkspur Connect", "Cardinal Express", "Tern Regional", "Northwind Link"][(i as usize + 1) % 4];
            l
        }
        Kind::Cargo => {
            let (name, c, acc) = [
                ("Parcelpost Air", rgb(0x6a, 0x46, 0x2a), rgb(0xe0, 0xa8, 0x2a)),
                ("Swiftfreight", rgb(0xc8, 0x2a, 0x26), rgb(0xf0, 0xf0, 0xf0)),
                ("Grey Goose Cargo", rgb(0x4a, 0x52, 0x5a), rgb(0xe8, 0x7a, 0x26)),
            ][i as usize % 3];
            Livery { name, top: if i == 2 { rgb(0x8a, 0x92, 0x9a) } else { WHITE }, belly: c, line: c, fin: c, mark: acc, engine: c, sweep: era >= 3, metal: era <= 1, ..base }
        }
        Kind::Private => match i % 2 {
            0 => Livery { name: "private (white and gold)", line: rgb(0xc0, 0x9a, 0x38), fin: WHITE, mark: rgb(0xc0, 0x9a, 0x38), ..base },
            _ => Livery { name: "private (graphite)", top: rgb(0x3a, 0x3e, 0x46), belly: rgb(0x2a, 0x2e, 0x34), line: rgb(0xd8, 0xdc, 0xe2), fin: rgb(0x3a, 0x3e, 0x46), mark: rgb(0xd8, 0xdc, 0xe2), engine: rgb(0x3a, 0x3e, 0x46), ..base },
        },
        Kind::Cessna => match i % 2 {
            0 => Livery { name: "flying club (blue)", line: rgb(0x2e, 0x5a, 0x9a), fin: WHITE, mark: rgb(0x2e, 0x5a, 0x9a), belly: WHITE, ..base },
            _ => Livery { name: "flying club (red)", line: rgb(0xb2, 0x2a, 0x28), fin: WHITE, mark: rgb(0xb2, 0x2a, 0x28), belly: WHITE, ..base },
        },
        Kind::CropDuster => match i % 2 {
            0 => Livery { name: "ag yellow", top: rgb(0xe6, 0xc0, 0x2a), belly: rgb(0xd0, 0xa8, 0x1e), line: rgb(0x2a, 0x2a, 0x2a), fin: rgb(0xe6, 0xc0, 0x2a), mark: rgb(0x2a, 0x2a, 0x2a), wing: rgb(0xe6, 0xc0, 0x2a), ..base },
            _ => Livery { name: "ag white and red", line: rgb(0xc8, 0x3a, 0x2a), fin: rgb(0xc8, 0x3a, 0x2a), mark: WHITE, wing: WHITE, belly: WHITE, ..base },
        },
        Kind::Seaplane => match i % 2 {
            0 => Livery { name: "bush yellow", top: rgb(0xe8, 0xc0, 0x3a), belly: rgb(0xe0, 0xb4, 0x30), line: rgb(0x2a, 0x4a, 0x7a), fin: rgb(0xe8, 0xc0, 0x3a), mark: rgb(0x2a, 0x4a, 0x7a), wing: rgb(0xe8, 0xc0, 0x3a), ..base },
            _ => Livery { name: "lake air white", line: rgb(0x9a, 0x30, 0x28), fin: rgb(0x9a, 0x30, 0x28), mark: WHITE, belly: WHITE, ..base },
        },
        Kind::Banner => match i % 3 {
            0 => Livery { name: "CITYLIVE", top: rgb(0xf0, 0xd8, 0x40), belly: rgb(0xe6, 0xcc, 0x38), line: rgb(0x2a, 0x2a, 0x2a), fin: rgb(0xf0, 0xd8, 0x40), mark: rgb(0x2a, 0x2a, 0x2a), wing: rgb(0xf0, 0xd8, 0x40), ..base },
            1 => Livery { name: "BEACH DAY", line: rgb(0x1e, 0x6a, 0x9a), fin: rgb(0x1e, 0x6a, 0x9a), mark: WHITE, belly: WHITE, ..base },
            _ => Livery { name: "AIR SHOW", top: rgb(0xc8, 0x2a, 0x2a), belly: rgb(0xb8, 0x24, 0x24), line: WHITE, fin: rgb(0xc8, 0x2a, 0x2a), mark: WHITE, wing: rgb(0xc8, 0x2a, 0x2a), ..base },
        },
        Kind::Helicopter => match i % 3 {
            // News, medical, police.
            0 => Livery { name: "Channel 9 news", top: WHITE, belly: rgb(0x1e, 0x4a, 0x9a), line: rgb(0xd8, 0x2a, 0x2a), fin: rgb(0x1e, 0x4a, 0x9a), mark: WHITE, ..base },
            1 => {
                if era >= 3 {
                    Livery { name: "air ambulance", top: rgb(0xf0, 0xd8, 0x20), belly: rgb(0xf0, 0xd8, 0x20), line: rgb(0x2a, 0x9a, 0x3a), fin: rgb(0xf0, 0xd8, 0x20), mark: rgb(0x2a, 0x9a, 0x3a), ..base }
                } else {
                    Livery { name: "air ambulance", top: rgb(0xd8, 0x2a, 0x2a), belly: rgb(0xd0, 0x26, 0x26), line: WHITE, fin: rgb(0xd8, 0x2a, 0x2a), mark: WHITE, ..base }
                }
            }
            _ => Livery { name: "police air unit", top: rgb(0x1e, 0x26, 0x3a), belly: rgb(0x1e, 0x26, 0x3a), line: rgb(0xf0, 0xd0, 0x20), fin: rgb(0x1e, 0x26, 0x3a), mark: rgb(0xf0, 0xd0, 0x20), ..base },
        },
        Kind::Military => match i % 2 {
            0 => Livery { name: "army (olive)", top: rgb(0x55, 0x5c, 0x3c), belly: rgb(0x4a, 0x50, 0x34), line: rgb(0x4a, 0x50, 0x34), fin: rgb(0x55, 0x5c, 0x3c), mark: rgb(0x2a, 0x2e, 0x24), engine: rgb(0x4a, 0x50, 0x34), wing: rgb(0x55, 0x5c, 0x3c), ..base },
            _ => Livery { name: "air force (grey)", top: rgb(0x7a, 0x82, 0x8a), belly: rgb(0x6a, 0x72, 0x7a), line: rgb(0x6a, 0x72, 0x7a), fin: rgb(0x7a, 0x82, 0x8a), mark: rgb(0x3a, 0x40, 0x48), engine: rgb(0x6a, 0x72, 0x7a), wing: rgb(0x7a, 0x82, 0x8a), ..base },
        },
        Kind::Airship => match i % 2 {
            0 => Livery { name: "silver doped airship", top: rgb(0xc8, 0xcc, 0xcc), belly: rgb(0xb4, 0xb8, 0xb8), line: rgb(0xb4, 0xb8, 0xb8), fin: rgb(0xc8, 0xcc, 0xcc), mark: rgb(0xb8, 0x2a, 0x2a), metal: true, ..base },
            _ => Livery { name: "Imperial Airship Line", top: rgb(0xe6, 0xde, 0xc8), belly: rgb(0xd8, 0xd0, 0xb8), line: rgb(0x9a, 0x22, 0x22), fin: rgb(0x9a, 0x22, 0x22), mark: rgb(0xe6, 0xde, 0xc8), ..base },
        },
    }
}

/// A surface's colour, its shine and whether it glows (night windows).
struct Mat {
    c: Color,
    spec: f32,
    glow: bool,
}

/// The paint at a point `p` (model metres) of a part.
fn paint(kind: Kind, part: Part, p: V3, s: &Shape, lv: &Livery, night: bool) -> Mat {
    let mat = |c: Color| Mat { c, spec: if lv.metal { 0.55 } else { 0.18 }, glow: false };
    match part {
        Part::Body | Part::Hump => {
            let zr = (p[2] - s.zc) / s.rz;
            let x = p[0];
            if kind == Kind::Airship {
                return Mat { c: if zr < -0.6 { lv.belly } else { lv.top }, spec: if lv.metal { 0.5 } else { 0.1 }, glow: false };
            }
            // The windows: a dark line (lit after dark) with gaps.
            let (w0, w1) = s.win;
            let in_cabin = w0 > w1 && x < w0 && x > w1;
            let wz = if part == Part::Hump { 0.95 } else { 0.28 };
            if in_cabin && (zr - wz).abs() < 0.10 && !kind.rotor() {
                let gap = ((x * 2.0).rem_euclid(1.0)) < 0.28;
                if night {
                    return Mat { c: if gap { palette::shade(lv.line, 0.6) } else { rgb(0xff, 0xd8, 0x8a) }, spec: 0.0, glow: !gap };
                }
                return Mat { c: if gap { lv.top } else { rgb(0x2c, 0x36, 0x46) }, spec: 0.4, glow: false };
            }
            if kind.rotor() && in_cabin && zr > -0.1 && zr < 0.5 && (x * 1.2).rem_euclid(1.0) < 0.55 && kind == Kind::Military {
                return Mat { c: if night { rgb(0x5a, 0x50, 0x3a) } else { rgb(0x2c, 0x34, 0x3a) }, spec: 0.3, glow: false };
            }
            // Cheat line just under the windows (above them in the old style).
            let band = if lv.metal { (zr - wz).abs() < 0.22 } else { zr > wz - 0.30 && zr < wz - 0.12 };
            if band && part == Part::Body {
                return mat(lv.line);
            }
            // Belly, sweeping up towards the tail on the modern liveries.
            let tail_f = ((-x - s.len * 0.15) / (s.len * 0.3)).clamp(0.0, 1.0);
            let belly_at = if lv.sweep { -0.25 + tail_f * 1.3 } else { -0.35 };
            if zr < belly_at {
                return mat(lv.belly);
            }
            // Police chequers along a helicopter's flank.
            if kind == Kind::Helicopter && (zr + 0.1).abs() < 0.22 {
                let chk = ((x * 2.4).floor() as i32 + if zr > -0.1 { 1 } else { 0 }) % 2 == 0;
                if lv.name.starts_with("police") {
                    return mat(if chk { lv.line } else { WHITE });
                }
                return mat(lv.line);
            }
            mat(lv.top)
        }
        Part::Glass => {
            if night && !matches!(kind, Kind::Airship) {
                Mat { c: rgb(0x6a, 0x7a, 0x60), spec: 0.2, glow: false }
            } else {
                Mat { c: rgb(0x20, 0x2a, 0x38), spec: 0.9, glow: false }
            }
        }
        Part::Fin => {
            // A disc mark on the fin.
            let (fx, fz) = s.fin_top;
            let (cx, cz) = (fx + s.len * 0.02, s.zc + (fz - s.zc) * 0.62);
            let d = ((p[0] - cx).powi(2) + (p[2] - cz).powi(2)).sqrt();
            if !kind.rotor() && kind != Kind::Airship && d < (fz - s.zc) * 0.17 {
                return mat(lv.mark);
            }
            if kind == Kind::Airship && p[2] > s.zc + s.rz * 0.6 && p[2] < s.zc + s.rz * 0.9 {
                return mat(lv.mark);
            }
            mat(lv.fin)
        }
        Part::Wing | Part::Tailplane => mat(if part == Part::Tailplane && lv.sweep { lv.fin } else { lv.wing }),
        Part::Flap => mat(palette::shade(lv.wing, 0.92)),
        Part::Nacelle => mat(lv.engine),
        Part::Intake => Mat { c: rgb(0x1a, 0x1c, 0x22), spec: 0.0, glow: false },
        Part::Spinner => mat(if lv.metal { METAL } else { palette::shade(lv.line, 1.0) }),
        Part::Prop => Mat { c: rgb(0x40, 0x42, 0x46), spec: 0.0, glow: false },
        Part::Strut | Part::Skid | Part::Rotorhub => Mat { c: rgb(0x7a, 0x7e, 0x84), spec: 0.4, glow: false },
        Part::Tyre => Mat { c: rgb(0x1e, 0x1e, 0x22), spec: 0.0, glow: false },
        Part::Float => mat(if lv.name.contains("yellow") { lv.top } else { rgb(0xd8, 0xdc, 0xde) }),
        Part::Envelope => mat(lv.top),
        Part::Gondola => {
            let zr = p[2];
            if night && zr > s.zc - s.rz - 2.0 {
                return Mat { c: rgb(0xff, 0xd8, 0x8a), spec: 0.0, glow: true };
            }
            mat(palette::shade(lv.top, 0.8))
        }
        Part::Banner => mat(WHITE),
    }
}

// ------------------------------------------------------------------ bake

/// The light a bake is lit by, bucketed so a slowly turning sun reuses its
/// sprites.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lit {
    /// Unit vector toward the sun (tile x, tile y, up), or none.
    sun: Option<V3>,
    strength: f32,
    amb: [f32; 3],
    night: bool,
    sun_col: [f32; 3],
    /// B216 round 3: the apron floodlights (night only).
    flood: bool,
}

fn lit_of(env: &AirEnv) -> (Lit, u32) {
    let ls = &env.light;
    let amb = ls.ambient;
    let night = env.glow > 0.45;
    let (sun, strength, key_s) = match ls.caster() {
        Some(c) if c.strength > 0.05 => {
            let alt = c.alt.clamp(2.0, 89.0);
            let az_b = ((c.toward.1.atan2(c.toward.0).to_degrees() + 360.0) / 22.5).round() as i32 % 16;
            let alt_b = (alt / 12.0).round().clamp(0.0, 7.0) as i32;
            let str_b = (c.strength * 4.0).round().clamp(0.0, 4.0) as i32;
            let a = (az_b as f32 * 22.5).to_radians();
            let altq = (alt_b as f32 * 12.0).clamp(4.0, 84.0).to_radians();
            let v = [a.cos() * altq.cos(), a.sin() * altq.cos(), altq.sin()];
            (Some(v), str_b as f32 / 4.0, (az_b as u32) | (alt_b as u32) << 4 | (str_b as u32) << 7 | 1 << 10)
        }
        _ => (None, 0.0, 0),
    };
    let q = |v: f32| (v * 10.0).round().clamp(0.0, 15.0) as u32;
    let key = key_s | q(amb[0]) << 11 | q(amb[1]) << 15 | q(amb[2]) << 19 | (night as u32) << 23;
    let ambq = [q(amb[0]) as f32 / 10.0, q(amb[1]) as f32 / 10.0, q(amb[2]) as f32 / 10.0];
    let sc = ls.sun_colour();
    let sun_col = [palette::r(sc) as f32 / 255.0, palette::g(sc) as f32 / 255.0, palette::b(sc) as f32 / 255.0];
    (Lit { sun, strength, amb: ambq, night, sun_col, flood: false }, key)
}

/// Pixel scale of a model at the scale in force: (half tile width, half tile
/// height, vertical px a metre).
fn scale() -> (f32, f32, f32) {
    let hw = map::iso_consts::half_w() as f32;
    let hh = map::iso_consts::half_h() as f32;
    // Vertical to horizontal as the product view draws people (10.29 : 9.14).
    (hw, hh, hw / M_PER_TILE * 1.125)
}

/// The model-to-world transform of a pose: rotate (bank, then pitch) about a
/// pivot, then lay the body along its heading in tile space.
#[derive(Clone, Copy)]
struct Xf {
    h: (f32, f32),
    left: (f32, f32),
    cp: f32,
    sp: f32,
    cb: f32,
    sb: f32,
    pivot: V3,
}

impl Xf {
    fn new(heading: (f32, f32), pitch: f32, bank: f32, pivot: V3) -> Self {
        let n = (heading.0 * heading.0 + heading.1 * heading.1).sqrt().max(1e-6);
        let h = (heading.0 / n, heading.1 / n);
        // Tile space is mirrored against a map seen from above, so the pilot's
        // left is (hy, -hx) (see the module tests: the red light is on the left).
        let left = (h.1, -h.0);
        let (sp, cp) = pitch.to_radians().sin_cos();
        let (sb, cb) = bank.to_radians().sin_cos();
        Self { h, left, cp, sp, cb, sb, pivot }
    }
    /// Model point to body-rotated model point.
    fn rot(&self, p: V3) -> V3 {
        let q = sub(p, self.pivot);
        // Bank about x: right wing (y < 0) down for positive bank.
        let (y1, z1) = (q[1] * self.cb - q[2] * self.sb, q[2] * self.cb + q[1] * self.sb);
        // Pitch about y: nose up.
        let (x2, z2) = (q[0] * self.cp - z1 * self.sp, z1 * self.cp + q[0] * self.sp);
        add([x2, y1, z2], self.pivot)
    }
    fn rot_n(&self, n: V3) -> V3 {
        let (y1, z1) = (n[1] * self.cb - n[2] * self.sb, n[2] * self.cb + n[1] * self.sb);
        let (x2, z2) = (n[0] * self.cp - z1 * self.sp, z1 * self.cp + n[0] * self.sp);
        [x2, y1, z2]
    }
    /// Rotated model point (metres) to world metres (tile axes, up).
    fn world(&self, p: V3) -> V3 {
        [p[0] * self.h.0 + p[1] * self.left.0, p[0] * self.h.1 + p[1] * self.left.1, p[2]]
    }
}

/// World metres to screen offset px (from the model origin), and nearness.
#[inline]
fn screen(w: V3, sc: (f32, f32, f32)) -> (f32, f32, f32) {
    let (hw, hh, vpx) = sc;
    let (tx, ty) = (w[0] / M_PER_TILE, w[1] / M_PER_TILE);
    let near = w[0] + w[1] + w[2] * (2.0 * hh / (M_PER_TILE * vpx));
    ((tx - ty) * hw, (tx + ty) * hh - w[2] * vpx, near)
}

/// A baked pose: the sprite (straight alpha in the top byte) and its shadow
/// mask (the same mesh projected onto the ground).
pub struct Baked {
    pub sprite: Sprite,
    pub shadow: Option<Sprite>,
}

impl Baked {
    fn bytes(&self) -> usize {
        self.sprite.bytes() + self.shadow.as_ref().map(|s| s.bytes()).unwrap_or(0)
    }
}

/// The view vector (toward the camera) in world metres.
fn view_vec() -> V3 {
    let (_, hh, vpx) = scale();
    unit([1.0, 1.0, 2.0 * hh / (M_PER_TILE * vpx)])
}

/// B216 round 3: toward the apron floodlights (tile x, tile y, up) and their
/// colour (~4000 K).
const FLOOD_DIR: V3 = [0.3015, 0.3015, 0.9045];
const FLOOD_COL: [f32; 3] = [1.0, 0.92, 0.78];

fn shade_px(m: &Mat, n: V3, lit: &Lit, v: V3) -> Color {
    let (r, g, b) = (palette::r(m.c) as f32, palette::g(m.c) as f32, palette::b(m.c) as f32);
    if m.glow {
        return m.c;
    }
    // Sky light from above, ground bounce below.
    let sky = 0.58 + 0.24 * n[2];
    let mut k = [lit.amb[0] * sky, lit.amb[1] * sky, lit.amb[2] * sky];
    let mut spec = 0.0;
    if let Some(l) = lit.sun {
        let d = dot(n, l).max(0.0) * lit.strength * 0.62;
        for c in 0..3 {
            k[c] += d * lit.sun_col[c] * lit.amb[c].max(0.35);
        }
        let hv = unit(add(l, v));
        spec = dot(n, hv).max(0.0).powf(28.0) * m.spec * lit.strength * 220.0;
    } else if lit.night {
        // Moon and city glow: a cool rim from above.
        spec = dot(n, [0.0, 0.0, 1.0]).max(0.0).powf(8.0) * m.spec * 18.0;
    }
    if lit.flood {
        // B216 round 3: the apron floodlights, high on their masts (25-30 m)
        // at the stand's ends: a neutral-warm white mostly from above, a
        // little toward the camera, enough that a livery reads.
        let l = FLOOD_DIR;
        let d = dot(n, l).max(0.0);
        for (c, kk) in k.iter_mut().enumerate() {
            *kk += (0.16 + 0.52 * d) * FLOOD_COL[c];
        }
        let hv = unit(add(l, v));
        spec += dot(n, hv).max(0.0).powf(24.0) * m.spec * 90.0;
    }
    let f = |c: f32, kk: f32| (c * kk + spec).clamp(0.0, 255.0) as u8;
    rgb(f(r, k[0]), f(g, k[1]), f(b, k[2]))
}

/// Rasterise one pose of one kind.
fn bake(kind: Kind, livery_i: u8, era: u8, heading: (f32, f32), pitch: f32, bank: f32, gear: u8, flaps: u8, lit: &Lit, ground: bool) -> Baked {
    let s = shape(kind);
    let mesh = mesh_of(kind, gear, flaps);
    let lv = livery(kind, livery_i, era);
    let pivot = if ground { [s.main_x, 0.0, 0.0] } else { [0.0, 0.0, s.zc] };
    let xf = Xf::new(heading, pitch, bank, pivot);
    let sc = scale();
    let v = view_vec();
    // Project every vertex once.
    struct PT {
        x: f32,
        y: f32,
        z: f32,
        n: V3,
        mp: V3,
    }
    let mut pts: Vec<[PT; 3]> = Vec::with_capacity(mesh.t.len());
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for t in &mesh.t {
        let mk = |i: usize| -> PT {
            let w = xf.world(xf.rot(t.p[i]));
            let (sx, sy, nz) = screen(w, sc);
            let rn = xf.rot_n(t.n[i]);
            let wn = unit(xf.world(rn));
            PT { x: sx * SS, y: sy * SS, z: nz, n: wn, mp: t.p[i] }
        };
        let tri = [mk(0), mk(1), mk(2)];
        for p in &tri {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        pts.push(tri);
    }
    let ss = SS as i32;
    let pad = 2 * ss;
    let ox = (x0.floor() as i32 - pad).div_euclid(ss) * ss;
    let oy = (y0.floor() as i32 - pad).div_euclid(ss) * ss;
    let w = ((x1.ceil() as i32 + pad - ox) / ss + 1) * ss;
    let h = ((y1.ceil() as i32 + pad - oy) / ss + 1) * ss;
    let (wu, hu) = (w as usize, h as usize);
    let mut col = vec![TRANSPARENT; wu * hu];
    let mut zb = vec![f32::MIN; wu * hu];
    let night = lit.night;
    for pass in 0..2 {
        for (ti, tri) in pts.iter().enumerate() {
            let part = mesh.t[ti].part;
            if part.translucent() != (pass == 1) {
                continue;
            }
            let (a, b, c) = (&tri[0], &tri[1], &tri[2]);
            let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
            if area.abs() < 1e-6 {
                continue;
            }
            let bx0 = (a.x.min(b.x).min(c.x).floor() as i32 - ox).max(0);
            let by0 = (a.y.min(b.y).min(c.y).floor() as i32 - oy).max(0);
            let bx1 = (a.x.max(b.x).max(c.x).ceil() as i32 - ox).min(w - 1);
            let by1 = (a.y.max(b.y).max(c.y).ceil() as i32 - oy).min(h - 1);
            let inv = 1.0 / area;
            for py in by0..=by1 {
                let fy = (py + oy) as f32 + 0.5;
                for px in bx0..=bx1 {
                    let fx = (px + ox) as f32 + 0.5;
                    let w0 = ((b.x - fx) * (c.y - fy) - (b.y - fy) * (c.x - fx)) * inv;
                    let w1 = ((c.x - fx) * (a.y - fy) - (c.y - fy) * (a.x - fx)) * inv;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                        continue;
                    }
                    let z = a.z * w0 + b.z * w1 + c.z * w2;
                    let i = py as usize * wu + px as usize;
                    if z < zb[i] {
                        continue;
                    }
                    let mut n = unit(add(add(mul(a.n, w0), mul(b.n, w1)), mul(c.n, w2)));
                    if dot(n, v) < 0.0 {
                        n = mul(n, -1.0);
                    }
                    let mp = add(add(mul(a.mp, w0), mul(b.mp, w1)), mul(c.mp, w2));
                    let m = paint(kind, part, mp, &s, &lv, night);
                    let cc = shade_px(&m, n, lit, v);
                    if pass == 1 {
                        // A prop's blur: a faint disc over what is behind it.
                        let under = col[i];
                        let base = if under == TRANSPARENT { cc } else { under };
                        col[i] = palette::with_alpha(palette::mix(base, cc, 0.35), if under == TRANSPARENT { 70 } else { 255 });
                    } else {
                        zb[i] = z;
                        col[i] = palette::with_alpha(cc, if m.glow { 254 } else { 255 });
                    }
                }
            }
        }
    }
    let sprite = downsample(&col, wu, hu, ss as usize, -ox / ss, -oy / ss);
    // The shadow: the same triangles projected along the light onto the
    // ground (the world's own rule for how far a height's shadow falls), or
    // straight down when no light casts one (a soft ground contact).
    let shadow = {
        let (hw, hh, vpx) = sc;
        let tw = map::iso_consts::tile_w() as f32;
        let dir: (f32, f32, f32) = match lit.sun {
            Some(l) if lit.strength > 0.1 => {
                let alt = l[2].asin().max(8f32.to_radians());
                let k = 1.0 / (alt.tan() * tw);
                let g = (l[0] * l[0] + l[1] * l[1]).sqrt().max(1e-6);
                (-l[0] / g, -l[1] / g, k)
            }
            _ => (0.0, 0.0, 0.0),
        };
        let mut mask = vec![0u8; 1];
        let mut tris: Vec<[(f32, f32); 3]> = Vec::with_capacity(mesh.t.len());
        let (mut a0, mut b0, mut a1, mut b1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for t in &mesh.t {
            if t.part.translucent() {
                continue;
            }
            let mut tri = [(0.0f32, 0.0f32); 3];
            for (i, q) in tri.iter_mut().enumerate() {
                let wv = xf.world(xf.rot(t.p[i]));
                let hpx = wv[2] * vpx;
                let tx = wv[0] / M_PER_TILE + dir.0 * hpx * dir.2;
                let ty = wv[1] / M_PER_TILE + dir.1 * hpx * dir.2;
                *q = ((tx - ty) * hw * SS, (tx + ty) * hh * SS);
                a0 = a0.min(q.0);
                b0 = b0.min(q.1);
                a1 = a1.max(q.0);
                b1 = b1.max(q.1);
            }
            tris.push(tri);
        }
        let sox = (a0.floor() as i32 - pad).div_euclid(ss) * ss;
        let soy = (b0.floor() as i32 - pad).div_euclid(ss) * ss;
        let sw = ((a1.ceil() as i32 + pad - sox) / ss + 1) * ss;
        let sh = ((b1.ceil() as i32 + pad - soy) / ss + 1) * ss;
        if sw > 0 && sh > 0 && (sw as usize) * (sh as usize) < 4_000_000 {
            mask = vec![0u8; sw as usize * sh as usize];
            for tri in &tris {
                fill_tri(&mut mask, sw, sh, sox, soy, tri);
            }
            let s = downsample_mask(&mask, sw as usize, sh as usize, ss as usize, -sox / ss, -soy / ss);
            Some(s)
        } else {
            let _ = &mut mask;
            None
        }
    };
    Baked { sprite, shadow }
}

fn fill_tri(mask: &mut [u8], w: i32, h: i32, ox: i32, oy: i32, t: &[(f32, f32); 3]) {
    let (a, b, c) = (t[0], t[1], t[2]);
    let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    if area.abs() < 1e-6 {
        return;
    }
    let inv = 1.0 / area;
    let x0 = (a.0.min(b.0).min(c.0).floor() as i32 - ox).max(0);
    let y0 = (a.1.min(b.1).min(c.1).floor() as i32 - oy).max(0);
    let x1 = (a.0.max(b.0).max(c.0).ceil() as i32 - ox).min(w - 1);
    let y1 = (a.1.max(b.1).max(c.1).ceil() as i32 - oy).min(h - 1);
    for py in y0..=y1 {
        let fy = (py + oy) as f32 + 0.5;
        for px in x0..=x1 {
            let fx = (px + ox) as f32 + 0.5;
            let w0 = ((b.0 - fx) * (c.1 - fy) - (b.1 - fy) * (c.0 - fx)) * inv;
            let w1 = ((c.0 - fx) * (a.1 - fy) - (c.1 - fy) * (a.0 - fx)) * inv;
            if w0 >= -1e-4 && w1 >= -1e-4 && 1.0 - w0 - w1 >= -1e-4 {
                mask[(py * w + px) as usize] = 1;
            }
        }
    }
}

/// Box-filter the supersampled colour buffer into a sprite with coverage in
/// the alpha byte; the edge pixels get a touch darker (a soft outline that
/// keeps a pale aeroplane apart from a pale runway).
fn downsample(col: &[Color], w: usize, h: usize, ss: usize, ax: i32, ay: i32) -> Sprite {
    let (ow, oh) = (w / ss, h / ss);
    let mut s = Sprite::new(ow.max(1), oh.max(1));
    s.set_anchor(ax, ay);
    let n = (ss * ss) as u32;
    for y in 0..oh {
        for x in 0..ow {
            let (mut r, mut g, mut b, mut cov, mut alpha_sum) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for dy in 0..ss {
                for dx in 0..ss {
                    let c = col[(y * ss + dy) * w + x * ss + dx];
                    if c != TRANSPARENT {
                        let a = palette::alpha(c) as u32;
                        r += palette::r(c) as u32 * a;
                        g += palette::g(c) as u32 * a;
                        b += palette::b(c) as u32 * a;
                        alpha_sum += a;
                        cov += 1;
                    }
                }
            }
            if cov == 0 || alpha_sum == 0 {
                continue;
            }
            let a = (alpha_sum / n).min(255);
            let (mut r, mut g, mut b) = (r / alpha_sum, g / alpha_sum, b / alpha_sum);
            if cov < n {
                r = r * 3 / 4;
                g = g * 3 / 4;
                b = b * 3 / 4;
            }
            s.px[y * ow + x] = palette::with_alpha(rgb(r as u8, g as u8, b as u8), a.max(1) as u8);
        }
    }
    s
}

fn downsample_mask(m: &[u8], w: usize, h: usize, ss: usize, ax: i32, ay: i32) -> Sprite {
    let (ow, oh) = (w / ss, h / ss);
    let mut s = Sprite::new(ow.max(1), oh.max(1));
    s.set_anchor(ax, ay);
    let n = (ss * ss) as u32;
    for y in 0..oh {
        for x in 0..ow {
            let mut c = 0u32;
            for dy in 0..ss {
                for dx in 0..ss {
                    c += m[(y * ss + dy) * w + x * ss + dx] as u32;
                }
            }
            if c > 0 {
                s.px[y * ow + x] = palette::with_alpha(0, (c * 255 / n) as u8);
            }
        }
    }
    s
}

// ------------------------------------------------------------------ cache

static MESHES: Mutex<Option<HashMap<(u8, u8, u8), Arc<Mesh>>>> = Mutex::new(None);

fn mesh_of(kind: Kind, gear: u8, flaps: u8) -> Arc<Mesh> {
    let key = (kind.code(), gear, flaps);
    if let Ok(mut g) = MESHES.lock() {
        let map = g.get_or_insert_with(HashMap::new);
        if let Some(m) = map.get(&key) {
            return m.clone();
        }
        let m = Arc::new(build(kind, gear, flaps));
        map.insert(key, m.clone());
        return m;
    }
    Arc::new(build(kind, gear, flaps))
}

/// The cache of baked poses.
pub struct Hangar {
    cache: Mutex<(HashMap<u64, Arc<Baked>>, usize)>,
}

/// The most the cache holds before it starts again.
const CACHE_BYTES: usize = 24 << 20;

impl Default for Hangar {
    fn default() -> Self {
        Self::new()
    }
}

/// Heading bucket of a tile-space vector.
pub fn heading_index(d: (f32, f32)) -> usize {
    let a = d.1.atan2(d.0);
    let k = (a / std::f32::consts::TAU * HEADINGS as f32).round() as i64;
    k.rem_euclid(HEADINGS as i64) as usize
}

fn heading_of(i: usize) -> (f32, f32) {
    let a = i as f32 / HEADINGS as f32 * std::f32::consts::TAU;
    (a.cos(), a.sin())
}

impl Hangar {
    pub fn new() -> Self {
        Self { cache: Mutex::new((HashMap::new(), 0)) }
    }
    pub fn bytes(&self) -> usize {
        self.cache.lock().map(|c| c.1).unwrap_or(0)
    }
    pub fn count(&self) -> usize {
        self.cache.lock().map(|c| c.0.len()).unwrap_or(0)
    }

    /// The baked sprite and shadow of a pose in a light.
    pub fn get(&self, pose: &AirPose, env: &AirEnv) -> Arc<Baked> {
        let kind = Kind::from_code(pose.kind);
        let (mut lit, mut lkey) = lit_of(env);
        if pose.flood && lit.night {
            lit.flood = true;
            lkey |= 1 << 24;
        }
        let hi = heading_index(pose.heading);
        let pq = ((pose.pitch / 2.0).round() as i32).clamp(-8, 15);
        let bq = ((pose.bank / 5.0).round() as i32).clamp(-7, 7);
        let gq = gear_q(pose.gear);
        let fq = flap_q(pose.flaps);
        let key = (kind.code() as u64)
            | ((pose.livery as u64 & 7) << 4)
            | ((pose.era as u64 & 3) << 7)
            | ((hi as u64) << 9)
            | (((pq + 8) as u64) << 15)
            | (((bq + 7) as u64) << 20)
            | ((gq as u64) << 24)
            | ((fq as u64) << 26)
            | ((pose.ground as u64) << 28)
            | ((lkey as u64) << 29);
        if let Ok(c) = self.cache.lock() {
            if let Some(b) = c.0.get(&key) {
                return b.clone();
            }
        }
        let b = Arc::new(bake(
            kind,
            pose.livery % kind.liveries(),
            pose.era,
            heading_of(hi),
            pq as f32 * 2.0,
            bq as f32 * 5.0,
            gq,
            fq,
            &lit,
            pose.ground,
        ));
        if let Ok(mut c) = self.cache.lock() {
            if c.1 + b.bytes() > CACHE_BYTES {
                c.0.clear();
                c.1 = 0;
            }
            c.1 += b.bytes();
            c.0.insert(key, b.clone());
        }
        b
    }
}

// ------------------------------------------------------------------ extents

/// The furthest any part of a kind reaches from its origin, metres (rotors
/// included).
pub fn radius_m(kind: Kind) -> f32 {
    static R: Mutex<[f32; 16]> = Mutex::new([0.0; 16]);
    let i = kind.code() as usize;
    if let Ok(r) = R.lock() {
        if r[i] > 0.0 {
            return r[i];
        }
    }
    let s = shape(kind);
    // The furthest vertex from the pivot a pose rotates about, plus the
    // pivot's own height (gear down, landing flap: the biggest the model is).
    let m = mesh_of(kind, 2, 2);
    let pivot = [0.0, 0.0, s.zc];
    let far = m.t.iter().flat_map(|t| t.p).map(|p| dot(sub(p, pivot), sub(p, pivot)).sqrt()).fold(0.0f32, f32::max);
    let rot = (0..s.rotor_n).map(|i| (s.rotors[i].0.abs() + s.rotors[i].2).hypot(s.rotors[i].1 - s.zc)).fold(0.0f32, f32::max);
    let banner = if kind == Kind::Banner { BANNER_TOW_M + BANNER_LEN_M } else { 0.0 };
    let r = far.max(rot).max(banner) + s.zc + 1.0;
    if let Ok(mut c) = R.lock() {
        c[i] = r;
    }
    r
}

/// B126 r2 (T118/H216): the forward passenger door of a kind standing on
/// its gear, px above the ground at the scale in force: (sill, top). The
/// cabin floor is a little below the fuselage's centre and the door about
/// 1.85 m tall (A320 door 1.85 x 0.81 m; a 737's sill 2.7 m, an A320's 3.4,
/// a 777's 5.0), so a jet bridge's cab meets the door, not the roof.
pub fn door_px(kind: Kind) -> (i32, i32) {
    let s = shape(kind);
    let (_, _, vz) = scale();
    let sill = (s.zc - s.rz * 0.3).max(0.6);
    let top = sill + (s.rz * 0.95).min(1.95);
    ((sill * vz).round() as i32, (top * vz).round().max(sill * vz + 2.0) as i32)
}

/// Screen box of a kind's sprite about its anchor at any pose: (half width,
/// up, down) px.
pub fn extent(kind: Kind) -> (i32, i32, i32) {
    let (hw, hh, vpx) = scale();
    let r = radius_m(kind);
    // The bake pads two pixels each side and rounds out to whole pixels.
    let half = r / M_PER_TILE * hw * 1.42 + 7.0;
    let flat = r / M_PER_TILE * hh * 1.42;
    let up = flat + r * vpx + 7.0;
    let down = flat + r * vpx * 0.6 + 7.0;
    (half.ceil() as i32, up.ceil() as i32, down.ceil() as i32)
}

/// How far a lit landing light's beam reaches ahead, tiles.
pub const BEAM_TILES: f32 = 2.2;

// ------------------------------------------------------------------ drawing

/// Alpha-blit a baked sprite (straight alpha in the top byte), faded.
pub fn blit(fb: &mut Framebuffer, s: &Sprite, x: i32, y: i32, fade: f32) {
    let x0 = x - s.ax;
    let y0 = y - s.ay;
    let clip = fb.clip();
    let k = fade.clamp(0.0, 1.0);
    for sy in 0..s.h as i32 {
        let yy = y0 + sy;
        if yy < clip.y0 || yy >= clip.y1 {
            continue;
        }
        for sx in 0..s.w as i32 {
            let xx = x0 + sx;
            if xx < clip.x0 || xx >= clip.x1 {
                continue;
            }
            let c = s.px[sy as usize * s.w + sx as usize];
            if c == TRANSPARENT {
                continue;
            }
            let a = (palette::alpha(c) as f32 * k) as u8;
            fb.put_alpha(xx, yy, c | 0xFF00_0000, a);
        }
    }
}

/// Darken the ground under a shadow mask.
pub fn blit_shadow(fb: &mut Framebuffer, s: &Sprite, x: i32, y: i32, strength: f32) {
    let x0 = x - s.ax;
    let y0 = y - s.ay;
    let clip = fb.clip();
    let tint = rgb(0x12, 0x16, 0x24);
    for sy in 0..s.h as i32 {
        let yy = y0 + sy;
        if yy < clip.y0 || yy >= clip.y1 {
            continue;
        }
        for sx in 0..s.w as i32 {
            let xx = x0 + sx;
            if xx < clip.x0 || xx >= clip.x1 {
                continue;
            }
            let c = s.px[sy as usize * s.w + sx as usize];
            let a = palette::alpha(c) as f32 * strength;
            if a >= 1.0 {
                fb.put_alpha(xx, yy, tint, a as u8);
            }
        }
    }
}

/// Project a model point of a pose to the screen, given the anchor.
fn project(pose: &AirPose, p: V3, ax: f32, ay: f32) -> (f32, f32) {
    let kind = Kind::from_code(pose.kind);
    let s = shape(kind);
    let pivot = if pose.ground { [s.main_x, 0.0, 0.0] } else { [0.0, 0.0, s.zc] };
    let xf = Xf::new(pose.heading, pose.pitch, pose.bank, pivot);
    let (sx, sy, _) = screen(xf.world(xf.rot(p)), scale());
    (ax + sx, ay + sy)
}

/// A point of light with a small halo.
fn glow_dot(fb: &mut Framebuffer, x: f32, y: f32, c: Color, k: f32, halo: bool) {
    let (xi, yi) = (x.round() as i32, y.round() as i32);
    fb.add_blended(xi, yi, c, k);
    fb.put_blended(xi, yi, c, (k * 0.9).min(1.0));
    if halo {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            fb.add_blended(xi + dx, yi + dy, c, k * 0.35);
        }
    }
}

/// B216 round 3 (H126): a brighter flash with a wider halo, for a
/// helicopter's beacon and strobes: the airframe stays its true size (D205)
/// but the light carries, as a real anti-collision light does.
fn flash(fb: &mut Framebuffer, x: f32, y: f32, c: Color, k: f32) {
    let (xi, yi) = (x.round() as i32, y.round() as i32);
    glow_dot(fb, x, y, c, k.min(1.0), true);
    for dy in -3i32..=3 {
        for dx in -4i32..=4 {
            // Iso-flattened a little: wider than tall.
            let d = ((dx * dx) as f32 * 0.6 + (dy * dy) as f32).sqrt();
            if d <= 1.0 || d > 3.3 {
                continue;
            }
            fb.add_blended(xi + dx, yi + dy, c, k * 0.42 * (1.0 - d / 3.4));
        }
    }
}

/// The lights a kind carries: red on the left wingtip, green on the right,
/// white on the tail, red beacons top and bottom, white strobes on the tips,
/// landing lights forward. `age` drives the flashing.
pub fn draw_lights(fb: &mut Framebuffer, pose: &AirPose, ax: f32, ay: f32, age: f32, env: &AirEnv, lift: f32) {
    let kind = Kind::from_code(pose.kind);
    let s = shape(kind);
    let dark = env.glow.max(env.fog * 0.8).max(1.0 - env.light.dir_strength.min(1.0) * 1.2).clamp(0.0, 1.0);
    let day = 1.0 - dark;
    let fade = pose.fade;
    if fade < 0.05 {
        return;
    }
    let red = rgb(0xff, 0x30, 0x24);
    let green = rgb(0x3a, 0xff, 0x6a);
    let white = rgb(0xff, 0xff, 0xf2);
    let p = |q: V3| project(pose, q, ax, ay);
    // Navigation lights: steady, visible at night.
    let nav = (0.25 + 0.75 * dark) * fade;
    if nav > 0.3 && kind != Kind::Airship || dark > 0.4 {
        let (x, y) = p([s.tip.0, s.tip.1, s.tip.2]);
        glow_dot(fb, x, y, red, nav, dark > 0.4);
        let (x, y) = p([s.tip.0, -s.tip.1, s.tip.2]);
        glow_dot(fb, x, y, green, nav, dark > 0.4);
        let (x, y) = p([s.tail.0, 0.0, s.tail.1]);
        glow_dot(fb, x, y, white, nav * 0.8, false);
    }
    // Anti-collision beacon: red, about once a second, top and bottom.
    let beat = (age * 1.1).fract();
    if beat < 0.14 {
        let k = (0.5 + 0.5 * dark) * fade;
        let top = if kind.rotor() { (s.zc + s.rz * 1.1).min(s.rotors[0].1 - 0.4) } else { s.zc + s.rz * 1.02 };
        let (x, y) = p([0.0, 0.0, top]);
        if kind.rotor() {
            // B216 round 3: a helicopter's beacon carries further.
            flash(fb, x, y, red, (0.8 + 0.4 * dark) * fade);
        } else {
            glow_dot(fb, x, y, red, k, true);
        }
        if !pose.ground || dark > 0.5 {
            let (x, y) = p([0.0, 0.0, s.zc - s.rz * 1.02]);
            glow_dot(fb, x, y, red, k * 0.8, false);
        }
    }
    // B216 round 3 (H126): a helicopter's white strobe on the tail boom, a
    // double flash out of step with the beacon, in the air or with the
    // rotors turning.
    if kind.rotor() && (!pose.ground || pose.speed > 0.0 || dark > 0.4) {
        let st = (age * 0.85 + 0.5).fract();
        if st < 0.05 || (0.10..0.15).contains(&st) {
            let (x, y) = p([s.tail.0, 0.0, s.tail.1]);
            flash(fb, x, y, white, (0.85 + 0.35 * dark) * fade);
        }
    }
    // Strobes: a double white flash on the wingtips (not on the ground taxi).
    let st = (age * 0.85).fract();
    if (!pose.ground || pose.landing_lights) && (st < 0.05 || (0.10..0.15).contains(&st)) && !kind.rotor() && kind != Kind::Airship {
        let k = (0.6 + 0.4 * dark) * fade;
        for side in [1.0f32, -1.0] {
            let (x, y) = p([s.tip.0 - 0.3, side * s.tip.1, s.tip.2]);
            glow_dot(fb, x, y, white, k, true);
        }
    }
    // Landing lights, and the beam they throw when it is dark.
    if pose.landing_lights || (kind.rotor() && lift < 60.0 && dark > 0.4) {
        let (lx, ly) = p([s.nose.0 - s.len * 0.12, 0.0, s.zc - s.rz * 0.8]);
        let k = (0.55 + 0.45 * dark) * fade;
        glow_dot(fb, lx, ly, white, k, true);
        if dark > 0.35 && !pose.off_map {
            draw_beam(fb, pose, lx, ly, ax, ay, lift, dark * fade);
        }
    }
    let _ = day;
}

/// A landing light's cone towards the ground ahead and the pool it lights.
fn draw_beam(fb: &mut Framebuffer, pose: &AirPose, lx: f32, ly: f32, ax: f32, ay: f32, lift: f32, k: f32) {
    let (hw, hh, _) = scale();
    let h = pose.heading;
    // Where the beam meets the ground: ahead by a distance growing with the
    // height, capped.
    let reach = (0.6 + lift / 60.0).min(BEAM_TILES);
    let (gx, gy) = (ax + (h.0 - h.1) * reach * hw, ay + lift + (h.0 + h.1) * reach * hh);
    let warm = rgb(0xff, 0xf2, 0xd0);
    // The cone: a few fading lines from the lamp to the pool's edge.
    let side = (-h.1, h.0);
    let spread = 0.35 * reach;
    for i in -3..=3 {
        let t = i as f32 / 3.0;
        let ex = gx + (side.0 - side.1) * spread * t * hw;
        let ey = gy + (side.0 + side.1) * spread * t * hh;
        let steps = ((ex - lx).abs().max((ey - ly).abs()) as i32).max(1);
        for j in 0..steps {
            let f = j as f32 / steps as f32;
            let a = k * 0.10 * (1.0 - f * 0.6) * (1.0 - t.abs() * 0.5);
            fb.add_blended((lx + (ex - lx) * f) as i32, (ly + (ey - ly) * f) as i32, warm, a);
        }
    }
    // The pool on the ground.
    let (rx, ry) = ((spread * hw * 1.2).max(3.0), (spread * hh * 1.2).max(2.0));
    for dy in -(ry as i32)..=(ry as i32) {
        for dx in -(rx as i32)..=(rx as i32) {
            let d = (dx as f32 / rx).powi(2) + (dy as f32 / ry).powi(2);
            if d <= 1.0 {
                fb.add_blended(gx as i32 + dx, gy as i32 + dy, warm, k * 0.22 * (1.0 - d));
            }
        }
    }
}

/// A spinning rotor: the blur of the disc and two blades.
pub fn draw_rotors(fb: &mut Framebuffer, pose: &AirPose, ax: f32, ay: f32, age: f32, env: &AirEnv) {
    let kind = Kind::from_code(pose.kind);
    if !kind.rotor() {
        return;
    }
    let s = shape(kind);
    let night = env.glow > 0.45;
    let blur = if night { rgb(0x50, 0x56, 0x60) } else { rgb(0x38, 0x3c, 0x42) };
    for (ri, &(rx, rz, r)) in s.rotors[..s.rotor_n].iter().enumerate() {
        let segs = 28;
        let mut prev: Option<(f32, f32)> = None;
        // The disc's rim as a faint ellipse.
        for i in 0..=segs {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            let q = project(pose, [rx + r * a.cos(), r * a.sin(), rz], ax, ay);
            if let Some(pp) = prev {
                fb.line_blended(pp, q, blur, 0.18 * pose.fade);
            }
            prev = Some(q);
        }
        // The blades.
        let spin = age * 23.0 + ri as f32 * 0.7;
        let blades = if kind == Kind::Military { 3 } else { 4 };
        for b in 0..blades {
            let a = spin + b as f32 / blades as f32 * std::f32::consts::TAU;
            let c = project(pose, [rx, 0.0, rz], ax, ay);
            let e = project(pose, [rx + r * a.cos(), r * a.sin(), rz], ax, ay);
            fb.line_blended(c, e, blur, 0.55 * pose.fade);
        }
    }
    // The tail rotor of a helicopter: a small disc on the fin.
    if kind == Kind::Helicopter {
        let c = project(pose, [-5.1, 0.0, s.zc + 0.95], ax, ay);
        fb.put_blended(c.0 as i32, c.1 as i32, blur, 0.5 * pose.fade);
    }
}

/// How long the tow line and banner are behind a banner tug, metres.
pub const BANNER_TOW_M: f32 = 18.0;
pub const BANNER_LEN_M: f32 = 30.0;
const BANNER_H_M: f32 = 6.0;

/// The banner, flying behind its tug: a ribbon that ripples, with its text.
pub fn draw_banner(fb: &mut Framebuffer, pose: &AirPose, ax: f32, ay: f32, age: f32, text: &str) {
    let (hw, hh, vpx) = scale();
    let h = pose.heading;
    let at = |back_m: f32, up_m: f32, ripple: f32| -> (f32, f32) {
        let t = -back_m / M_PER_TILE;
        let side = (h.1 * ripple, -h.0 * ripple);
        let (tx, ty) = (h.0 * t + side.0, h.1 * t + side.1);
        (ax + (tx - ty) * hw, ay + (tx + ty) * hh - up_m * vpx)
    };
    let z0 = 0.5;
    let c_line = rgb(0x50, 0x50, 0x50);
    let a = at(3.0, z0 + BANNER_H_M * 0.5, 0.0);
    let b = at(BANNER_TOW_M, z0 + BANNER_H_M * 0.5, 0.0);
    fb.line_blended(a, b, c_line, 0.6 * pose.fade);
    // Rasterise the text once at 1 px per column of the banner.
    let cols = (BANNER_LEN_M / M_PER_TILE * hw * 1.42).max(8.0) as i32;
    let rows = (BANNER_H_M * vpx).max(3.0) as i32;
    let mut glyphs = vec![false; (cols * rows) as usize];
    let tw = text.chars().count() as i32 * 6 - 1;
    let gx0 = (cols - tw) / 2;
    let gy0 = (rows - 5) / 2;
    for (ci, ch) in text.chars().enumerate() {
        let g = crate::aircraft_art::glyph(ch);
        for (ry, row) in g.iter().enumerate() {
            for rx in 0..5 {
                if row & (1 << (4 - rx)) != 0 {
                    let (x, y) = (gx0 + ci as i32 * 6 + rx, gy0 + ry as i32);
                    if x >= 0 && x < cols && y >= 0 && y < rows {
                        glyphs[(y * cols + x) as usize] = true;
                    }
                }
            }
        }
    }
    // The lettering is on a mesh: it reads the right way from either side, so
    // lay it left to right on the screen.
    let mirror = at(BANNER_TOW_M + BANNER_LEN_M, 0.0, 0.0).0 < at(BANNER_TOW_M, 0.0, 0.0).0;
    for c in 0..cols {
        let f = c as f32 / cols as f32;
        let gc = if mirror { cols - 1 - c } else { c };
        let back = BANNER_TOW_M + f * BANNER_LEN_M;
        let rip = (age * 7.0 - f * 9.0).sin() * 0.02 * (0.3 + f);
        for r in 0..rows {
            let up = z0 + BANNER_H_M * (1.0 - r as f32 / rows as f32);
            let (x, y) = at(back, up, rip);
            let ink = glyphs[(r * cols + gc) as usize];
            let shade = 0.82 + 0.18 * ((age * 7.0 - f * 9.0).cos());
            let col = if ink { rgb(0xc8, 0x22, 0x22) } else { palette::shade(WHITE, shade) };
            fb.put_blended(x as i32, y as i32, col, pose.fade);
        }
    }
}

/// Tyre smoke at touchdown, reverse-thrust spray on a wet runway, a
/// floatplane's wake, the duster's spray. `ground` is the screen point under
/// the aircraft.
pub fn draw_effects(fb: &mut Framebuffer, pose: &AirPose, gx: f32, gy: f32, age: f32, env: &AirEnv, lift: f32) {
    if pose.off_map {
        return;
    }
    let kind = Kind::from_code(pose.kind);
    let s = shape(kind);
    let (hw, hh, _) = scale();
    let h = pose.heading;
    let back = |m: f32, side_m: f32| -> (f32, f32) {
        let t = -m / M_PER_TILE;
        let sd = side_m / M_PER_TILE;
        let left = (h.1, -h.0);
        let (tx, ty) = (h.0 * t + left.0 * sd, h.1 * t + left.1 * sd);
        (gx + (tx - ty) * hw, gy + (tx + ty) * hh)
    };
    let night = env.glow > 0.45;
    // Tyre smoke: a puff off each main gear in the first second and a half.
    if pose.ground && (0.0..1.8).contains(&pose.since_touch) {
        let t = pose.since_touch;
        let smoke = if night { rgb(0x8a, 0x8e, 0x96) } else { rgb(0xe4, 0xe6, 0xea) };
        for k in 0..5 {
            let born = k as f32 * 0.12;
            if t < born {
                continue;
            }
            let age_p = t - born;
            let dist = age_p * pose.speed * M_PER_TILE * 0.9 - s.main_x;
            let r = 1.0 + age_p * 3.5;
            let a = (0.55 * (1.0 - age_p / 1.6)).max(0.0);
            for side in [1.0f32, -1.0] {
                let (cx, cy) = back(dist, side * s.span * 0.08);
                puff(fb, cx, cy - r * 0.6, r, smoke, a);
            }
        }
    }
    // Reverse thrust on a wet runway throws spray forward of the engines; the
    // wheels throw a rooster tail behind.
    let wet = env.wet.max(env.rain);
    // (B216's compressed speeds top out near 1 tile/s: a reverser counts too.)
    if pose.ground && wet > 0.15 && (pose.speed > 1.2 || pose.reverse) {
        let spray = rgb(0xe8, 0xee, 0xf4);
        let k = (wet.min(1.0) * 0.5).min(0.5);
        for i in 0..6 {
            let f = i as f32 / 6.0;
            let jit = ((age * 13.0 + i as f32 * 1.7).sin() * 0.5 + 0.5) * 2.0;
            for side in [1.0f32, -1.0] {
                let (cx, cy) = back(-s.main_x + 3.0 + f * 9.0, side * s.span * 0.1);
                puff(fb, cx, cy - 1.0 - jit, 1.0 + f * 2.5, spray, k * (1.0 - f));
            }
        }
        if pose.reverse {
            for e in &s.engines[..s.engine_n] {
                for i in 0..4 {
                    let f = i as f32 / 4.0;
                    let (cx, cy) = back(-(e.0 + 2.0 + f * 5.0), e.1 * (1.0 + f * 0.4));
                    puff(fb, cx, cy - 2.0 - f * 2.0, 1.5 + f * 2.0, spray, k * 0.8 * (1.0 - f));
                }
            }
        }
    }
    // A floatplane's wake on the water.
    if kind == Kind::Seaplane && lift <= 2.0 {
        let foam = rgb(0xe8, 0xf2, 0xf8);
        for i in 0..8 {
            let f = i as f32 / 8.0;
            let wobble = ((age * 9.0) + i as f32).sin() * 0.3;
            for side in [1.0f32, -1.0] {
                let (cx, cy) = back(2.0 + f * 12.0, side * (1.3 + f * 4.0 + wobble));
                fb.put_blended(cx as i32, cy as i32, foam, 0.6 * (1.0 - f));
            }
        }
    }
    // The duster's spray over the crop.
    if kind == Kind::CropDuster && (14.0..30.0).contains(&lift) {
        let mist = rgb(0xe6, 0xea, 0xdc);
        for i in 0..10 {
            let f = i as f32 / 10.0;
            let (cx, cy) = back(3.0 + f * 10.0, ((i as f32 * 2.3 + age * 3.0).sin()) * s.span * 0.35);
            puff(fb, cx, cy - (lift - 3.0 - f * 6.0), 1.0 + f * 2.0, mist, 0.28 * (1.0 - f));
        }
    }
    // Rotor downwash over the ground when a helicopter is low.
    if kind.rotor() && lift < 40.0 {
        let dust = rgb(0xd8, 0xd2, 0xc4);
        let r0 = s.rotors[0].2 / M_PER_TILE * hw;
        for i in 0..12 {
            let a = i as f32 / 12.0 * std::f32::consts::TAU + age * 2.0;
            let rr = r0 * (0.9 + 0.2 * ((age * 5.0 + i as f32).sin()));
            puff(fb, gx + a.cos() * rr, gy + a.sin() * rr * 0.5, 1.5, dust, 0.18 * (1.0 - lift / 40.0));
        }
    }
}

fn puff(fb: &mut Framebuffer, cx: f32, cy: f32, r: f32, c: Color, a: f32) {
    if a <= 0.01 {
        return;
    }
    let ri = r.ceil() as i32;
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            let d = ((dx * dx + dy * dy) as f32).sqrt() / r.max(0.5);
            if d <= 1.0 {
                fb.put_blended(cx as i32 + dx, cy as i32 + dy, c, a * (1.0 - d * d));
            }
        }
    }
}

/// A contrail behind a high aircraft in cold air: two lines from the engines
/// that spread and fade. `len` px.
pub fn draw_contrail(fb: &mut Framebuffer, x: f32, y: f32, dir_screen: (f32, f32), len: f32, k: f32) {
    let n = (dir_screen.0 * dir_screen.0 + dir_screen.1 * dir_screen.1).sqrt().max(1e-3);
    let (dx, dy) = (dir_screen.0 / n, dir_screen.1 / n);
    let (px, py) = (-dy, dx);
    let c = rgb(0xf4, 0xf6, 0xfa);
    let steps = len as i32;
    for i in 2..steps {
        let f = i as f32 / len;
        let spread = 1.0 + f * 2.5;
        let a = k * (1.0 - f).powf(1.3) * 0.6;
        for s in [-1.0f32, 1.0] {
            let bx = x - dx * i as f32 + px * s * spread;
            let by = y - dy * i as f32 + py * s * spread;
            fb.put_blended(bx as i32, by as i32, c, a);
            if f > 0.3 {
                fb.put_blended(bx as i32, by as i32 + 1, c, a * 0.4);
            }
        }
    }
}

/// Cloud a high aircraft is flying into (or out of): a few soft puffs of the
/// cloud's colour over it. `deep` 0..1.
pub fn draw_cloud_veil(fb: &mut Framebuffer, x: f32, y: f32, r: f32, deep: f32, age: f32, night: bool) {
    let c = if night { rgb(0x4a, 0x50, 0x5c) } else { rgb(0xd8, 0xdc, 0xe2) };
    for i in 0..7 {
        let a = i as f32 * 0.9 + age * 0.05;
        let (cx, cy) = (x + a.cos() * r * 0.7, y + a.sin() * r * 0.3);
        puff(fb, cx, cy, r * (0.45 + 0.1 * (i % 3) as f32), c, deep * 0.6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_real<T>(f: impl FnOnce() -> T) -> T {
        let _g = crate::worldscale::SCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let old = map::iso_consts::real();
        map::iso_consts::set_real(true);
        let r = f();
        map::iso_consts::set_real(old);
        r
    }

    fn pose(kind: Kind) -> AirPose {
        AirPose { kind: kind.code(), valid: true, ..AirPose::default() }
    }

    /// Every kind bakes, paints a real number of pixels and stays inside its
    /// declared extent (the damage box) at every heading, pitch and bank.
    #[test]
    fn every_kind_bakes_inside_its_extent() {
        with_real(|| {
            let env = AirEnv::default();
            let h = Hangar::new();
            for kind in KINDS {
                let (hw, up, down) = extent(kind);
                for hi in (0..HEADINGS).step_by(8) {
                    for (pitch, bank) in [(0.0, 0.0), (10.0, 0.0), (0.0, 25.0), (-8.0, -20.0)] {
                        let mut p = pose(kind);
                        p.heading = heading_of(hi);
                        p.pitch = pitch;
                        p.bank = bank;
                        p.ground = false;
                        let b = h.get(&p, &env);
                        let s = &b.sprite;
                        let painted = s.px.iter().filter(|&&c| c != TRANSPARENT).count();
                        assert!(painted > 12, "{kind:?} paints {painted} px");
                        assert!(s.ax <= hw && s.w as i32 - s.ax <= hw + 1, "{kind:?} at {hi}: {}..{} beyond {hw}", s.ax, s.w);
                        assert!(s.ay <= up, "{kind:?} at {hi}: {} above, box {up}", s.ay);
                        assert!(s.h as i32 - s.ay <= down, "{kind:?} at {hi}: {} below, box {down}", s.h as i32 - s.ay);
                    }
                }
            }
        });
    }

    /// The sizes are real within the class (D205): a wide-body is about twice
    /// a narrow-body, a Cessna a fifth of one, an airship the biggest thing in
    /// the sky.
    #[test]
    fn sizes_keep_real_ratios() {
        with_real(|| {
            let env = AirEnv::default();
            let h = Hangar::new();
            let w = |k: Kind| {
                let mut p = pose(k);
                p.heading = (std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2);
                h.get(&p, &env).sprite.w as f32
            };
            let (n, wd, c, a) = (w(Kind::Narrow), w(Kind::Wide), w(Kind::Cessna), w(Kind::Airship));
            assert!((wd / n - 73.9 / 37.6).abs() < 0.3, "wide/narrow {}", wd / n);
            assert!(c < n * 0.4, "a Cessna {c} beside an airliner {n}");
            assert!(a > wd, "the airship {a} is smaller than a jumbo {wd}");
        });
    }

    /// The model is lit by the sun: the same aircraft is brighter on the side
    /// the sun is on.
    #[test]
    fn the_sun_lights_the_model() {
        with_real(|| {
            let h = Hangar::new();
            let p = pose(Kind::Wide);
            let mut a = AirEnv::default();
            a.light = crate::light::LightState::from_sky(30.0, 90.0, -30.0, 0.0, 0.0);
            a.light.dir_strength = 0.9;
            let mut b = a;
            b.light = crate::light::LightState::from_sky(30.0, 270.0, -30.0, 0.0, 0.0);
            b.light.dir_strength = 0.9;
            let la = luma_of(&h.get(&p, &a).sprite);
            let lb = luma_of(&h.get(&p, &b).sprite);
            assert!((la - lb).abs() > 2.0, "east sun {la} and west sun {lb} light it the same");
            let mut n = a;
            n.light = crate::light::LightState::default();
            n.light.ambient = [0.3, 0.32, 0.45];
            n.glow = 1.0;
            let ln = luma_of(&h.get(&p, &n).sprite);
            assert!(ln < la * 0.7, "night {ln} vs day {la}");
        });
    }

    /// B216 round 3: a parked aircraft in the apron floodlights reads at
    /// night (brighter than under the night sky alone, still darker than by
    /// day), and the floodlight changes nothing by day.
    #[test]
    fn floodlights_light_a_parked_aircraft_at_night() {
        with_real(|| {
            let h = Hangar::new();
            let mut p = pose(Kind::Narrow);
            let mut day = AirEnv::default();
            day.light = crate::light::LightState::from_sky(30.0, 90.0, -30.0, 0.0, 0.0);
            day.light.dir_strength = 0.9;
            let mut night = day;
            night.light = crate::light::LightState::default();
            night.light.ambient = [0.3, 0.32, 0.45];
            night.glow = 1.0;
            let ld = luma_of(&h.get(&p, &day).sprite);
            let ln = luma_of(&h.get(&p, &night).sprite);
            p.flood = true;
            let lf = luma_of(&h.get(&p, &night).sprite);
            let ldf = luma_of(&h.get(&p, &day).sprite);
            assert!(lf > ln * 1.6, "floodlit {lf} vs night sky {ln}");
            assert!(lf < ld * 1.1, "floodlit {lf} brighter than day {ld}");
            assert_eq!(ld, ldf, "a floodlight changed the daytime bake");
        });
    }

    /// B216 round 3 (H126): a helicopter's beacon and tail strobe flash
    /// with a wide halo; the airframe is no bigger.
    #[test]
    fn helicopter_flashes_carry() {
        with_real(|| {
            let mut env = AirEnv::default();
            env.glow = 1.0;
            env.light.dir_strength = 0.0;
            let mut p = pose(Kind::Helicopter);
            p.ground = false;
            p.gear = 0.0;
            let lit_px = |age: f32| {
                let mut fb = Framebuffer::new(200, 200);
                fb.clear(rgb(10, 12, 20));
                draw_lights(&mut fb, &p, 100.0, 120.0, age, &env, 80.0);
                fb.px().iter().filter(|&&c| palette::luma(c) > 60).count()
            };
            // Find a frame with the beacon and one with the strobe lit.
            let mut best = 0;
            for k in 0..120 {
                best = best.max(lit_px(k as f32 * 0.01));
            }
            // (Round 2 lit 9 px at its brightest; round 3 lights 23.)
            assert!(best >= 18, "a helicopter's flashes light {best} px");
            let h = Hangar::new();
            let mut q = pose(Kind::Helicopter);
            q.heading = (1.0, 0.0);
            let w = h.get(&q, &env).sprite.w;
            assert!(w < 40, "the helicopter grew: {w} px");
        });
    }

    fn luma_of(s: &Sprite) -> f32 {
        let v: Vec<f32> = s.px.iter().filter(|&&c| c != TRANSPARENT).map(|&c| palette::luma(c) as f32).collect();
        v.iter().sum::<f32>() / v.len().max(1) as f32
    }

    /// The left wingtip (red light) is on the pilot's left as seen on screen:
    /// flying screen-right (tile heading (1,-1)), the left tip is up-screen.
    #[test]
    fn the_red_light_is_on_the_left() {
        with_real(|| {
            let mut p = pose(Kind::Narrow);
            p.heading = (std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2);
            let s = shape(Kind::Narrow);
            let l = project(&p, [s.tip.0, s.tip.1, s.tip.2], 0.0, 0.0);
            let r = project(&p, [s.tip.0, -s.tip.1, s.tip.2], 0.0, 0.0);
            assert!(l.1 < r.1, "left tip {l:?} should be up-screen of the right {r:?}");
        });
    }

    /// Banking right drops the right wing on screen; pitching up lifts the nose.
    #[test]
    fn bank_and_pitch_move_the_right_parts() {
        with_real(|| {
            let mut p = pose(Kind::Narrow);
            p.ground = false;
            p.heading = (std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2);
            let s = shape(Kind::Narrow);
            let rt = |p: &AirPose| project(p, [s.tip.0, -s.tip.1, s.tip.2], 0.0, 0.0).1;
            let nose = |p: &AirPose| project(p, [s.nose.0, 0.0, s.nose.1], 0.0, 0.0).1;
            let (r0, n0) = (rt(&p), nose(&p));
            p.bank = 25.0;
            assert!(rt(&p) > r0 + 1.0, "the right wing did not drop: {} -> {}", r0, rt(&p));
            p.bank = 0.0;
            p.pitch = 10.0;
            assert!(nose(&p) < n0 - 1.0, "the nose did not come up: {} -> {}", n0, nose(&p));
        });
    }

    /// Gear down shows wheels below the belly; gear up hides them.
    #[test]
    fn the_gear_retracts() {
        let up = build(Kind::Narrow, 0, 0);
        let down = build(Kind::Narrow, 2, 0);
        let tyres = |m: &Mesh| m.t.iter().filter(|t| t.part == Part::Tyre).count();
        assert_eq!(tyres(&up), 0);
        assert!(tyres(&down) > 0);
        let flaps0 = build(Kind::Narrow, 2, 0);
        let flaps2 = build(Kind::Narrow, 2, 2);
        let low = |m: &Mesh| m.t.iter().filter(|t| t.part == Part::Flap).flat_map(|t| t.p).map(|p| p[2]).fold(f32::MAX, f32::min);
        assert!(low(&flaps2) < low(&flaps0) - 0.3, "landing flap does not droop");
    }

    /// Liveries change with the air era (bare metal early, white later).
    #[test]
    fn liveries_follow_the_era() {
        let early = livery(Kind::Narrow, 0, 0);
        let late = livery(Kind::Narrow, 0, 3);
        assert!(early.metal && !late.metal);
        assert_eq!(early.name, late.name, "the airline keeps its name across eras");
        let names: std::collections::BTreeSet<&str> = (0..4).map(|i| livery(Kind::Narrow, i, 2).name).collect();
        assert_eq!(names.len(), 4);
        assert!(livery(Kind::Helicopter, 2, 2).name.contains("police"));
        assert!(livery(Kind::Helicopter, 1, 2).name.contains("ambulance"));
        assert!(livery(Kind::Helicopter, 0, 2).name.contains("news"));
    }

    /// The shadow is offset away from the sun and grows with a lower sun.
    #[test]
    fn the_shadow_falls_away_from_the_sun() {
        with_real(|| {
            let h = Hangar::new();
            let p = pose(Kind::Narrow);
            let mut e = AirEnv::default();
            e.light = crate::light::LightState::from_sky(60.0, 180.0, -30.0, 0.0, 0.0);
            e.light.dir_strength = 0.9;
            let hi = h.get(&p, &e).shadow.as_ref().map(|s| s.w * s.h).unwrap_or(0);
            e.light = crate::light::LightState::from_sky(14.0, 180.0, -30.0, 0.0, 0.0);
            e.light.dir_strength = 0.9;
            let lo = h.get(&p, &e).shadow.as_ref().map(|s| s.w * s.h).unwrap_or(0);
            assert!(lo > hi, "a low sun's shadow {lo} is no longer than noon's {hi}");
        });
    }
}
