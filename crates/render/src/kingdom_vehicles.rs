//! B243 round 2 (D212): the fantasy kingdom's road traffic. The sim's
//! vehicles drive as they always do; in a kingdom they are drawn as what a
//! castle town moves on: a horse and cart, a covered wagon behind two horses,
//! a coach and pair, and a rider on horseback. Our own pixel designs at the
//! person's scale (a figure is 18 px tall: a horse stands 13 px at the
//! withers), in the four iso directions, with two walking frames.
//!
//! Each body is drawn along its travel axis on screen (`t`, px) with a
//! height (`z`, px) and a sideways offset (`n`, px along the other iso axis),
//! so it sits on the road the way the boxes of the car art do.

use crate::framebuffer::Sprite;
use crate::palette::{self, Color};

/// What a kingdom vehicle is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KVehicle {
    /// A rider on horseback (the cars, bikes and motorbikes).
    Rider,
    /// A two-wheeled cart behind one horse, with a load.
    Cart,
    /// A covered wagon behind two horses (vans and lorries).
    Wagon,
    /// A closed coach behind two horses (buses, taxis).
    Coach,
}

impl KVehicle {
    pub const ALL: [KVehicle; 4] = [KVehicle::Rider, KVehicle::Cart, KVehicle::Wagon, KVehicle::Coach];

    /// The kingdom's vehicle for a road vehicle style (and a per-vehicle hash,
    /// so a street of cars becomes a mix of riders and carts).
    pub fn of(style: crate::traffic::Style, h: u32) -> KVehicle {
        use crate::traffic::Style as S;
        match style {
            S::Bicycle | S::Motorbike | S::Scooter | S::Emergency | S::Sports | S::Convertible => KVehicle::Rider,
            S::Coach | S::SchoolBus | S::Taxi => KVehicle::Coach,
            S::DeliveryVan | S::BoxTruck | S::Lorry | S::BinLorry | S::Sweeper | S::IceCream | S::TowTruck | S::Mixer
            | S::CraneTruck | S::Tractor | S::Plough | S::Gritter | S::Camper | S::Pickup => KVehicle::Wagon,
            _ => match h % 10 {
                0..=4 => KVehicle::Rider,
                5..=8 => KVehicle::Cart,
                _ => KVehicle::Coach,
            },
        }
    }
}

const HORSES: [(Color, Color); 4] = [
    (palette::rgb(0x7a, 0x4a, 0x2a), palette::rgb(0x3a, 0x26, 0x1a)), // bay
    (palette::rgb(0x9a, 0x5a, 0x30), palette::rgb(0x5a, 0x34, 0x1e)), // chestnut
    (palette::rgb(0xb4, 0xb0, 0xa8), palette::rgb(0x6a, 0x66, 0x60)), // grey
    (palette::rgb(0x2e, 0x2a, 0x28), palette::rgb(0x1a, 0x18, 0x18)), // black
];
const TIMBER: Color = palette::rgb(0x7a, 0x56, 0x34);
const TIMBER_D: Color = palette::rgb(0x52, 0x3a, 0x24);
const IRON: Color = palette::rgb(0x2a, 0x28, 0x26);
const CANVAS: Color = palette::rgb(0xe8, 0xe0, 0xcc);

/// A canvas in screen space round an anchor, drawing along the travel axis.
struct Pen {
    s: Sprite,
    ax: f32,
    ay: f32,
    /// Unit travel axis on screen and the unit cross axis (towards the
    /// viewer's side of the body).
    a: (f32, f32),
    n: (f32, f32),
}

impl Pen {
    fn new(dir: usize) -> Pen {
        let (w, h) = (84usize, 56usize);
        let mut s = Sprite::new(w, h);
        let (ax, ay) = (w as f32 * 0.5, h as f32 - 12.0);
        s.set_anchor(ax as i32, ay as i32);
        // Screen travel axis per facing (2:1 iso), and the other iso axis
        // pointing down the screen (the near side).
        let a = match dir % 4 {
            0 => (0.894, 0.447),
            1 => (-0.894, 0.447),
            2 => (-0.894, -0.447),
            _ => (0.894, -0.447),
        };
        let mut n = (-a.0, a.1);
        if n.1 < 0.0 {
            n = (-n.0, -n.1);
        }
        Pen { s, ax, ay, a, n }
    }

    fn at(&self, t: f32, z: f32, n: f32) -> (f32, f32) {
        (self.ax + self.a.0 * t + self.n.0 * n, self.ay + self.a.1 * t + self.n.1 * n - z)
    }

    fn put(&mut self, x: i32, y: i32, c: Color) {
        if x >= 0 && y >= 0 && (x as usize) < self.s.w && (y as usize) < self.s.h {
            self.s.set(x as usize, y as usize, c);
        }
    }

    fn dot(&mut self, t: f32, z: f32, n: f32, c: Color) {
        let (x, y) = self.at(t, z, n);
        self.put(x.round() as i32, y.round() as i32, c);
    }

    /// A thick line between two body points.
    fn limb(&mut self, p: (f32, f32, f32), q: (f32, f32, f32), c: Color, w: i32) {
        let (a, b) = (self.at(p.0, p.1, p.2), self.at(q.0, q.1, q.2));
        let k = ((b.0 - a.0).abs().max((b.1 - a.1).abs())).ceil().max(1.0) as i32;
        for i in 0..=k {
            let f = i as f32 / k as f32;
            let (x, y) = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            for d in 0..w {
                self.put(x.round() as i32 + d, y.round() as i32, c);
            }
        }
    }

    /// A filled ellipse round a body point (screen radii), lit from above.
    fn blob(&mut self, t: f32, z: f32, n: f32, rx: f32, ry: f32, c: Color) {
        let (cx, cy) = self.at(t, z, n);
        for y in (cy - ry).floor() as i32..=(cy + ry).ceil() as i32 {
            for x in (cx - rx).floor() as i32..=(cx + rx).ceil() as i32 {
                let (dx, dy) = ((x as f32 - cx) / rx, (y as f32 - cy) / ry);
                if dx * dx + dy * dy <= 1.0 {
                    let k = if dy < -0.35 { 1.12 } else if dy > 0.45 { 0.8 } else { 1.0 };
                    self.put(x, y, palette::shade(c, k));
                }
            }
        }
    }

    /// A box along the axis from `t0` to `t1`, `z0..z1` high, `half` px either
    /// side of the centre line: the top and the near side.
    #[allow(clippy::too_many_arguments)]
    fn slab(&mut self, t0: f32, t1: f32, z0: f32, z1: f32, half: f32, side: Color, top: Color) {
        let steps = ((t1 - t0) * 1.2).ceil().max(1.0) as i32;
        for i in 0..=steps {
            let t = t0 + (t1 - t0) * i as f32 / steps as f32;
            // The near side face.
            let mut z = z0;
            while z <= z1 {
                self.dot(t, z, half, side);
                z += 0.7;
            }
            // The top.
            let mut n = -half;
            while n <= half {
                self.dot(t, z1, n, top);
                n += 0.7;
            }
        }
    }

    /// A wheel on the near side: a dark rim, spokes, a hub.
    fn wheel(&mut self, t: f32, n: f32, r: f32, frame: usize) {
        let (cx, cy) = self.at(t, r, n);
        let rx = r * 0.62;
        for k in 0..32 {
            let ang = k as f32 / 32.0 * std::f32::consts::TAU;
            self.put((cx + ang.cos() * rx).round() as i32, (cy + ang.sin() * r).round() as i32, IRON);
        }
        for k in 0..3 {
            let ang = (k as f32 / 3.0 + frame as f32 / 6.0) * std::f32::consts::PI;
            for i in 1..r as i32 {
                let f = i as f32;
                self.put((cx + ang.cos() * rx * f / r).round() as i32, (cy + ang.sin() * f).round() as i32, TIMBER_D);
            }
        }
        self.put(cx.round() as i32, cy.round() as i32, IRON);
    }

    /// A horse walking along +t, its middle at `t`, `n` across. Two frames.
    fn horse(&mut self, t: f32, n: f32, coat: (Color, Color), frame: usize) {
        let (body, dark) = coat;
        // Legs, far pair first, swinging by frame.
        let sw = if frame % 2 == 0 { 1.5 } else { -1.5 };
        for (lt, s, far) in [(-6.0f32, sw, true), (6.0, -sw, true), (-5.0, -sw, false), (7.0, sw, false)] {
            let c = if far { palette::shade(dark, 0.85) } else { dark };
            let nn = n + if far { -1.0 } else { 1.0 };
            self.limb((t + lt, 9.0, nn), (t + lt + s, 0.0, nn), c, 2);
            self.dot(t + lt + s, 0.0, nn, IRON);
        }
        // Tail.
        self.limb((t - 10.0, 12.0, n), (t - 12.0, 5.0, n), dark, 2);
        // Body.
        self.blob(t, 11.0, n, 9.5, 4.2, body);
        // Neck and head, the mane along the neck.
        self.limb((t + 7.0, 12.0, n), (t + 11.0, 17.0, n), body, 3);
        self.limb((t + 6.5, 14.0, n), (t + 10.0, 19.0, n), dark, 1);
        self.blob(t + 13.0, 17.0, n, 3.4, 2.0, body);
        self.dot(t + 15.0, 16.0, n, dark);
        self.dot(t + 11.5, 20.0, n, dark); // ear
    }

    /// A person sitting (a driver or a rider): cloak, head, hood.
    fn sitter(&mut self, t: f32, z: f32, n: f32, cloak: Color) {
        self.blob(t, z + 3.5, n, 2.6, 3.5, cloak);
        self.blob(t + 0.5, z + 8.5, n, 1.8, 1.8, palette::rgb(0xe0, 0xb8, 0x96));
        self.dot(t, z + 10.0, n, palette::shade(cloak, 0.7));
        self.dot(t + 0.5, z + 10.0, n, palette::shade(cloak, 0.7));
    }
}

const CLOAKS: [Color; 6] = [
    palette::rgb(0x6a, 0x3c, 0x2c),
    palette::rgb(0x2f, 0x5a, 0x3a),
    palette::rgb(0x8a, 0x2a, 0x2a),
    palette::rgb(0x2c, 0x3c, 0x6a),
    palette::rgb(0xb0, 0xa0, 0x80),
    palette::rgb(0x5a, 0x4a, 0x6a),
];
const LOADS: [Color; 4] = [
    palette::rgb(0xd8, 0xb8, 0x5a), // hay
    palette::rgb(0xb0, 0x3a, 0x2a), // apples
    palette::rgb(0x8a, 0x62, 0x3a), // barrels
    palette::rgb(0xe0, 0xd4, 0xb8), // sacks
];

/// One kingdom vehicle sprite: a facing (0-3), a variant (colours), a frame.
pub fn sprite(kind: KVehicle, dir: usize, variant: u8, frame: usize) -> Sprite {
    let mut p = Pen::new(dir);
    let v = variant as usize;
    let coat = HORSES[v % 4];
    let cloak = CLOAKS[v % CLOAKS.len()];
    match kind {
        KVehicle::Rider => {
            p.horse(0.0, 0.0, coat, frame);
            p.sitter(-1.0, 13.0, 0.0, cloak);
            // A saddle cloth under the rider.
            p.slab(-4.0, 2.0, 9.5, 11.5, 0.0, palette::shade(cloak, 0.8), cloak);
        }
        KVehicle::Cart => {
            // The bed behind, the horse ahead (shafts between them).
            p.wheel(-14.0, -3.0, 5.0, frame);
            p.slab(-24.0, -6.0, 5.0, 8.0, 3.5, TIMBER_D, TIMBER);
            let load = LOADS[v % 4];
            for k in 0..7 {
                p.blob(-22.0 + k as f32 * 2.4, 10.5, (k % 2) as f32 - 0.5, 2.2, 2.0, palette::shade(load, 0.9 + 0.05 * (k % 3) as f32));
            }
            p.limb((-6.0, 7.0, -2.0), (5.0, 10.0, -2.0), TIMBER_D, 1);
            p.horse(11.0, 0.0, coat, frame);
            p.limb((-6.0, 7.0, 2.0), (5.0, 10.0, 2.0), TIMBER_D, 1);
            p.wheel(-14.0, 4.0, 5.0, frame);
            p.sitter(-8.0, 8.0, 0.0, cloak);
        }
        KVehicle::Wagon => {
            p.wheel(-24.0, -3.0, 4.5, frame);
            p.wheel(-10.0, -3.0, 4.5, frame);
            p.slab(-30.0, -4.0, 5.0, 8.0, 4.0, TIMBER_D, TIMBER);
            // The canvas hood: hoops of cloth over the bed.
            for k in 0..=26 {
                let t = -30.0 + k as f32;
                for i in 0..=12 {
                    let a = i as f32 / 12.0 * std::f32::consts::PI;
                    let (z, n) = (8.0 + a.sin() * 8.0, -a.cos() * 4.5);
                    let shade = if n > 1.0 { 0.86 } else if z > 14.0 { 1.06 } else { 0.96 };
                    let hoop = k % 6 == 0;
                    p.dot(t, z, n, if hoop { palette::shade(CANVAS, 0.8) } else { palette::shade(CANVAS, shade) });
                }
            }
            p.limb((-4.0, 7.0, -2.0), (7.0, 10.0, -2.0), TIMBER_D, 1);
            p.horse(14.0, -3.5, coat, frame);
            p.horse(14.0, 3.5, HORSES[(v + 1) % 4], frame + 1);
            p.wheel(-24.0, 4.0, 4.5, frame);
            p.wheel(-10.0, 4.0, 4.5, frame);
            p.sitter(-6.0, 8.0, 0.0, cloak);
        }
        KVehicle::Coach => {
            let paint = [palette::rgb(0x5a, 0x1e, 0x24), palette::rgb(0x1e, 0x3a, 0x2a), palette::rgb(0x1e, 0x2a, 0x4a), palette::rgb(0x2a, 0x22, 0x1e)][v % 4];
            p.wheel(-24.0, -3.5, 5.0, frame);
            p.wheel(-8.0, -3.5, 5.0, frame);
            p.slab(-27.0, -5.0, 6.0, 19.0, 4.0, paint, palette::shade(paint, 1.25));
            // Gold trim and two windows on the near side.
            for t in [-24.0f32, -14.0] {
                for z in 11..16 {
                    for d in 0..6 {
                        p.dot(t + d as f32, z as f32, 4.1, palette::rgb(0x2a, 0x2c, 0x34));
                    }
                }
            }
            for k in 0..22 {
                p.dot(-27.0 + k as f32, 19.0, 4.1, palette::rgb(0xd0, 0xa8, 0x40));
            }
            p.sitter(-4.0, 13.0, 0.0, cloak);
            p.limb((-4.0, 7.0, -2.0), (7.0, 10.0, -2.0), TIMBER_D, 1);
            p.horse(14.0, -3.5, coat, frame);
            p.horse(14.0, 3.5, HORSES[(v + 2) % 4], frame + 1);
            p.wheel(-24.0, 4.5, 5.0, frame);
            p.wheel(-8.0, 4.5, 5.0, frame);
        }
    }
    p.s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vehicle_draws_in_every_direction_and_walks() {
        for k in KVehicle::ALL {
            for dir in 0..4 {
                let a = sprite(k, dir, 1, 0);
                let b = sprite(k, dir, 1, 1);
                let n = a.px.iter().filter(|c| (**c >> 24) > 0).count();
                assert!(n > 120, "{k:?} dir {dir}: {n} px");
                assert!(a.px != b.px, "{k:?} dir {dir}: the frames are the same");
            }
        }
    }

    /// A horse stands about a person's head lower than a rider (a figure is
    /// 18 px): the rider's sprite reaches ~24 px above the ground.
    #[test]
    fn the_rider_is_at_the_persons_scale() {
        let s = sprite(KVehicle::Rider, 0, 0, 0);
        let top = (0..s.h).find(|&y| (0..s.w).any(|x| (s.px[y * s.w + x] >> 24) > 0)).unwrap();
        let tall = s.ay as usize - top;
        assert!((20..=30).contains(&tall), "rider {tall} px tall");
    }

    #[test]
    fn a_street_of_cars_is_mostly_riders_and_carts() {
        use crate::traffic::Style;
        let mut n = [0; 4];
        for h in 0..100 {
            let k = KVehicle::of(Style::Saloon, h);
            n[KVehicle::ALL.iter().position(|x| *x == k).unwrap()] += 1;
        }
        assert!(n[0] > 30 && n[1] > 25 && n[3] > 0, "{n:?}");
        assert_eq!(KVehicle::of(Style::Lorry, 3), KVehicle::Wagon);
    }
}
