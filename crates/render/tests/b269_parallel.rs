//! B269: a composite drawn by several threads is the serial one, byte for byte (alpha too): 200 random
//! damage sets and 20 whole frames in each of day, dusk, night, rain, snow and fog, with 1, 2, 4 and 6
//! threads, with traffic, trains and boats, people, signs' clock, clouds and swaying trees, the caches
//! cold in turn for each of them. (The 7040x1440 run on a real save is `b103-shots`, `B269_PAR`.)

use map::{generate, world_for_viewport};
use render::framebuffer::{Framebuffer, Rect};
use render::light::{LightState, Orb};
use render::par::Pool;
use render::rail::Kind as Rk;
use render::terrain::WeatherLook;
use render::traffic::Kind as Tk;
use render::{Scene, SceneConfig, SceneMode};

const W: usize = 960;
const H: usize = 540;

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
    fn f(&mut self) -> f32 {
        self.next(1 << 20) as f32 / (1u32 << 20) as f32
    }
}

fn light(alt: f64, ambient: [f32; 3], glow: f32) -> LightState {
    let mut ls = LightState::default();
    ls.sun = Orb::new(alt, 200.0);
    ls.dir_strength = if alt > 0.0 { 1.0 } else { 0.1 };
    ls.ambient = ambient;
    ls.glow = glow;
    ls
}

fn states() -> Vec<(&'static str, LightState, WeatherLook, render::Ambient)> {
    let day = light(40.0, [1.0; 3], 0.0);
    let (clear, none) = (WeatherLook::default(), render::Ambient::default());
    let w = |f: fn(&mut WeatherLook)| {
        let mut w = WeatherLook::default();
        f(&mut w);
        w
    };
    let a = |f: fn(&mut render::Ambient)| {
        let mut a = render::Ambient::default();
        f(&mut a);
        a
    };
    vec![
        ("day", day, clear, none.clone()),
        ("dusk", light(3.0, [0.8, 0.6, 0.5], 0.5), clear, none.clone()),
        ("night", light(-30.0, [0.25, 0.3, 0.6], 1.0), clear, none),
        ("rain", day, w(|w| (w.cloud, w.rain, w.wet, w.wind_kmh) = (0.9, 0.6, 0.9, 30.0)), a(|a| (a.dim, a.mist) = (0.4, 0.2))),
        ("snow", day, w(|w| (w.cloud, w.snow_cover) = (0.8, 0.8)), a(|a| a.dim = 0.2)),
        ("fog", day, w(|w| w.cloud = 1.0), a(|a| (a.fog, a.haze) = (0.8, 0.4))),
    ]
}

fn populate(s: &mut Scene, rng: &mut Rng, mw: f32, mh: f32, t: f32) {
    let kinds = [Tk::Car, Tk::Bus, Tk::Truck, Tk::Emergency, Tk::Bike, Tk::Cart];
    let dir = |rng: &mut Rng| if rng.next(2) == 0 { (1.0, 0.0) } else { (0.0, 1.0) };
    let cars = (0..40)
        .map(|_| render::traffic::Body {
            x: rng.f() * mw,
            y: rng.f() * mh,
            dir: dir(rng),
            kind: kinds[rng.next(6) as usize],
            style: render::traffic::Style::default(),
            variant: rng.next(4) as u8,
            lights: rng.next(2) == 0,
            blink: rng.f(),
            lift: 0.0,
            brake: rng.next(2) == 0,
            signal: rng.next(4) as i8,
            wreck: 0,
            motion: Default::default(),
        })
        .collect();
    s.set_traffic(cars);
    let kinds = [Rk::Train, Rk::Tram, Rk::Plane, Rk::Bus, Rk::Aircraft, Rk::Boat, Rk::Ship, Rk::Ferry];
    let movers = (0..16)
        .map(|_| {
            let (x, y) = (rng.f() * mw, rng.f() * mh);
            render::rail::Body {
                x,
                y,
                dir: dir(rng),
                kind: kinds[rng.next(8) as usize],
                cars: rng.next(4) as u8,
                trail: [(x - 1.0, y); 8],
                lift: rng.next(40) as i32,
                night: rng.next(2) == 0,
                age: t,
                set: rng.next(3) as u8,
                phase: rng.f(),
                hidden: 0,
                car: render::trains::CarLook {
                    model: render::trains::Model::from_code(rng.next(14) as u8),
                    livery: rng.next(64) as u8,
                    flags: rng.next(32) as u8,
                },
                air: Default::default(),
            }
        })
        .collect();
    s.set_movers(movers);
    let people: Vec<render::people::Figure> = (0..120)
        .map(|_| render::people::Figure {
            x: rng.f() * mw,
            y: rng.f() * mh,
            pose: rng.next(3) as u8,
            tone: rng.next(8) as u8,
            child: rng.next(5) == 0,
            prop: rng.next(4) as u8,
            dir: rng.next(4) as u8,
            open: rng.next(8) == 0,
            lift: 0,
            frame: rng.next(6) as u8,
            gait: render::people::Gait::NONE,
        })
        .collect();
    s.set_people(&people, t);
}

#[test]
fn a_parallel_composite_is_the_serial_one() {
    let vp = world_for_viewport(W as i32, (H as f32 * 0.7) as i32);
    let cfg = SceneConfig { width: W, height: H, seed: 3, mode: SceneMode::Sim, cars: 8, peds: 12, buildings: 12, rain: false };
    let pools: Vec<Pool> = [1, 2, 4, 6].into_iter().map(Pool::new).collect();
    let mut shared = 0;
    for (name, ls, wx, air) in states() {
        let mut s = Scene::from_map_with_sky(generate(3, vp.w, vp.h), cfg.clone(), 0.30);
        s.set_light_state(ls);
        s.set_weather(wx);
        s.set_clouds(wx.cloud.max(0.4), 0.2);
        s.set_ambient(&air, Rect::from_size(W, H));
        s.set_water_anim(true);
        while s.shadow_tick(1.0) {}
        s.flush_static();
        s.flush_dirty();
        let mut rng = Rng(0xB269);
        let mut fbs: Vec<Framebuffer> = (0..=pools.len()).map(|_| Framebuffer::new(W, H)).collect();
        for k in 0..220 {
            let t = k as f32 * 0.033;
            if k % 10 == 0 {
                populate(&mut s, &mut rng, vp.w as f32, vp.h as f32, t);
                let mut l = ls;
                l.ambient = l.ambient.map(|c| c * if k % 20 == 0 { 1.0 } else { 0.95 });
                s.set_light_state(l);
            }
            s.step(0.033);
            s.animate_water(t * 3.0);
            s.cloud_tick(0.033);
            s.tree_tick(0.033);
            s.sign_tick(0.033);
            s.shadow_tick(0.033);
            s.flush_dirty();
            let _ = s.take_pending();
            let rects: Vec<Rect> = if k >= 200 {
                vec![Rect::from_size(W, H)]
            } else {
                (0..1 + rng.next(70))
                    .map(|_| {
                        let (x, y) = (rng.next(W as u64) as i32, rng.next(H as u64) as i32);
                        let (w, h) = (1 + rng.next(200) as i32, 1 + rng.next(120) as i32);
                        Rect::new(x, y, (x + w).min(W as i32), (y + h).min(H as i32))
                    })
                    .collect()
            };
            shared += render::par::plan_bands(&rects, W, H, 4).is_some() as usize;
            for j in 0..fbs.len() {
                let at = (j + k) % fbs.len();
                let fb = &mut fbs[at];
                fb.px_mut().fill(0xFFFF_00FF);
                if at == 0 {
                    for r in &rects {
                        s.composite_rect(fb, *r);
                    }
                } else {
                    s.composite_rects(fb, &rects, &pools[at - 1]);
                }
            }
            for (p, fb) in pools.iter().zip(&fbs[1..]) {
                let n = fb.px().iter().zip(fbs[0].px()).filter(|(a, b)| a != b).count();
                let first = (0..W * H).find(|&i| fb.px()[i] != fbs[0].px()[i]);
                assert_eq!(
                    n,
                    0,
                    "{name} #{k}: {n} px differ with {} threads, first at {:?}: {:08x} against {:08x}, last row {:?}",
                    p.threads(),
                    first.map(|i| (i % W, i / W)),
                    first.map_or(0, |i| fb.px()[i]),
                    first.map_or(0, |i| fbs[0].px()[i]),
                    (0..W * H).rev().find(|&i| fb.px()[i] != fbs[0].px()[i]).map(|i| (i % W, i / W)),
                );
            }
        }
    }
    assert!(shared > 600, "only {shared} of 1320 were worth sharing");
}
