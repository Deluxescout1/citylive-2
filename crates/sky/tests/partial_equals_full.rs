//! B162: the wallpaper repaints only damaged rectangles (the area a window or the pointer
//! passes over, a bird, a re-baked band). A rectangle composite must put down exactly the
//! pixels the full frame has there: far mountains, the haze band and the land line included.
//! Every pixel must match (no tolerance), on every land a world can be, at dawn, noon, dusk
//! and night, and after the sky band is swapped for another hour's.

use map::Biome;
use render::framebuffer::{Framebuffer, Rect};
use render::light::LightState;
use render::{Scene, SceneConfig, SceneMode};

const W: usize = 960;
const H: usize = 540;
const SKY: f32 = 0.30;
const LAT: f64 = 41.0;
const LON: f64 = -75.0;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo).max(1) as u64) as i32
    }
}

fn scene(biome: Biome, seed: u64) -> Scene {
    let land_h = (H as f32 * (1.0 - SKY)) as i32;
    let vp = map::world_for_viewport(W as i32, land_h);
    let map = map::generate_with(seed, vp.w, vp.h, Some(biome)).expect("map");
    let cfg = SceneConfig { width: W, height: H, seed, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 70, rain: false };
    Scene::from_map_with_sky(map, cfg, SKY)
}

/// What the wallpaper does when the light moves to `time` on 16 November.
fn light(s: &mut Scene, time: &str) {
    let ms = sky::clock_ms(Some(time), Some("2026-11-16"), LON);
    let st = sky::state(ms, LAT, LON);
    let pal = sky::palette::palette(&st);
    let mut ls = LightState::from_sky(st.sun_alt, st.sun_az, st.moon_alt, st.moon_az, st.moon_illum);
    ls.ambient = pal.ambient_tint;
    ls.glow = pal.window_glow;
    ls.dir_strength = pal.light_dir_strength;
    s.set_horizon_air(sky::backdrop::ground_air(&pal));
    let mut fb = Framebuffer::new(s.width(), s.sky_height());
    let mut night = sky::draw::NightSky::default();
    sky::draw::draw_with_treatment(&st, &pal, &mut fb, s.seed(), s.sky_height() as i32, 0, s.horizon(), &mut night, 0.25);
    s.set_sky(fb);
    s.set_light_state(ls);
    while s.shadow_tick(1.0) {}
    s.flush_static();
    s.flush_dirty();
}

fn mismatches(a: &Framebuffer, b: &Framebuffer) -> (usize, Option<(i32, i32)>) {
    let mut n = 0;
    let mut first = None;
    for i in 0..W * H {
        if a.px()[i] != b.px()[i] {
            n += 1;
            first.get_or_insert(((i % W) as i32, (i / W) as i32));
        }
    }
    (n, first)
}

/// Random rects over the horizon band, cursor-sized (64x64) and odd ones (37x23 at x=1001 scaled).
fn rects(rng: &mut Rng, sky_h: i32) -> Vec<Rect> {
    let mut v = vec![
        Rect::new(401, sky_h - 70, 438, sky_h - 47),
        Rect::new(0, sky_h - 40, 64, sky_h + 24),
        Rect::new(W as i32 - 64, sky_h - 90, W as i32, sky_h - 26),
        Rect::new(5, 3, 40, 30),
    ];
    for _ in 0..14 {
        let (w, h) = if rng.next() % 2 == 0 { (64, 64) } else { (rng.range(5, 90), rng.range(3, 70)) };
        let x = rng.range(0, W as i32 - w);
        let y = rng.range((sky_h - 130).max(0), sky_h + 50);
        v.push(Rect::new(x, y, x + w, (y + h).min(H as i32)));
    }
    v
}

#[test]
fn a_rect_recomposite_equals_the_full_frame_on_every_land() {
    let mut bad = Vec::new();
    for (bi, biome) in Biome::LIVE.into_iter().enumerate() {
        for (ti, time) in ["06:10", "12:15", "18:20", "23:30"].into_iter().enumerate() {
            let mut s = scene(biome, 3 + bi as u64);
            light(&mut s, time);
            let mut full = Framebuffer::new(W, H);
            s.composite(&mut full);
            let mut rng = Rng(0x9E37_79B9 + (bi * 7 + ti) as u64);
            for r in rects(&mut rng, s.sky_height() as i32) {
                let mut part = Framebuffer::new(W, H);
                part.px_mut().copy_from_slice(full.px());
                for y in r.y0.max(0)..r.y1.min(H as i32) {
                    for x in r.x0.max(0)..r.x1.min(W as i32) {
                        part.px_mut()[y as usize * W + x as usize] = 0xFFFF_00FF;
                    }
                }
                s.composite_rect(&mut part, r);
                let (n, first) = mismatches(&part, &full);
                if n > 0 {
                    bad.push(format!("{biome:?} {time} rect {r:?}: {n} px differ (first {first:?})"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} rects differ:\n{}", bad.len(), bad.join("\n"));
}

/// The light moves on (a new band, a re-tinted ground): the frame built from the pending
/// damage must equal a fresh full composite.
#[test]
fn a_band_swap_repaints_exactly_what_a_full_frame_shows() {
    let mut bad = Vec::new();
    for (bi, biome) in Biome::LIVE.into_iter().enumerate() {
        for (a, b) in [("06:10", "12:15"), ("12:15", "18:20"), ("18:20", "23:30"), ("23:30", "06:10")] {
            let mut s = scene(biome, 3 + bi as u64);
            light(&mut s, a);
            let mut fb = Framebuffer::new(W, H);
            s.composite(&mut fb);
            s.take_pending();
            light(&mut s, b);
            match s.take_pending() {
                None => s.composite(&mut fb),
                Some(rects) => {
                    for r in rects {
                        s.composite_rect(&mut fb, r);
                    }
                }
            }
            let mut full = Framebuffer::new(W, H);
            s.composite(&mut full);
            let (n, first) = mismatches(&fb, &full);
            if n > 0 {
                bad.push(format!("{biome:?} {a}->{b}: {n} px differ (first {first:?})"));
            }
        }
    }
    assert!(bad.is_empty(), "{} swaps differ:\n{}", bad.len(), bad.join("\n"));
}

/// The wallpaper's own mode: the ground is re-tinted a band at a time off screen and the sky
/// band and ground ease together. Frame by frame, the damage the scene reports must give the
/// frame a fresh full composite shows.
#[test]
fn async_light_steps_damage_equals_the_full_frame_every_frame() {
    let mut bad = Vec::new();
    for (bi, biome) in Biome::LIVE.into_iter().enumerate() {
        for (a, b) in [("12:15", "16:25"), ("16:25", "18:20"), ("18:20", "19:40"), ("04:50", "06:10")] {
            let mut s = scene(biome, 3 + bi as u64);
            light(&mut s, a);
            s.set_async_shadow(true);
            let mut fb = Framebuffer::new(W, H);
            s.composite(&mut fb);
            s.take_pending();
            light(&mut s, b);
            let mut shown = 0;
            for frame in 0..400 {
                s.shadow_tick(0.05);
                if s.has_dirty() {
                    s.flush_dirty();
                }
                match s.take_pending() {
                    None => s.composite(&mut fb),
                    Some(rects) => {
                        for r in rects {
                            s.composite_rect(&mut fb, r);
                        }
                    }
                }
                let mut full = Framebuffer::new(W, H);
                s.composite(&mut full);
                let (n, first) = mismatches(&fb, &full);
                if n > 0 && shown < 2 {
                    shown += 1;
                    bad.push(format!("{biome:?} {a}->{b} frame {frame}: {n} px differ (first {first:?})"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} frames differ:\n{}", bad.len(), bad.join("\n"));
}
