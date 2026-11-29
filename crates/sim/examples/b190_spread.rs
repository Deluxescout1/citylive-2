//! B190: how much countryside a city leaves, and how it grows.
//!   cargo run --release -p sim --example b190_spread -- SEED [W H] [DAYS...]
//! W H are the framebuffer the world is built for (7040 1440 = the old view on
//! the owner's desk, 7822 1600 = the 90 % view). Prints, at each day: residents, jobs,
//! lots, towers, the urban footprint and the countryside share.
//!
//! Countryside = land (not water) in 4x4-tile cells where under a quarter of
//! the land is built: a lot that is not a farm, or a lane/pavement/bridge. The
//! share is over the land the frame shows (`in_view`), and over the whole map.
use sim::LotKind;

/// Round 2: the land the frame actually shows: inside the frame and below the
/// sky band (the sky covers the rows above it). A tile counts by its centre.
fn visible(s: &sim::Sim, x: i32, y: i32) -> bool {
    let (ox, oy, w, h) = s.viewport;
    let z = s.map.at(x, y).min_level() as i32 * map::iso_consts::height_unit();
    let sx = ox + (x - y) * map::iso_consts::half_w();
    let sy = oy + (x + y + 1) * map::iso_consts::half_h() - z;
    sx >= 0 && sx < w && sy >= s.back_belt().0 && sy < h
}

fn countryside(s: &sim::Sim) -> (f32, f32, f32) {
    let (w, h) = (s.map.w, s.map.h);
    let mut built = vec![false; (w * h) as usize];
    for l in &s.lots {
        if matches!(l.kind, LotKind::Farmhouse | LotKind::Barn) {
            continue;
        }
        for y in l.y..l.y + l.h {
            for x in l.x..l.x + l.w {
                if s.map.in_bounds(x, y) {
                    built[(y * w + x) as usize] = true;
                }
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            if s.map.at(x, y).kind.is_work_surface() {
                built[(y * w + x) as usize] = true;
            }
        }
    }
    let (mut land_v, mut rural_v, mut land_a, mut rural_a, mut built_v) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for cy in (0..h).step_by(4) {
        for cx in (0..w).step_by(4) {
            let (mut land, mut b, mut view) = (0u32, 0u32, 0u32);
            for y in cy..(cy + 4).min(h) {
                for x in cx..(cx + 4).min(w) {
                    if s.map.at(x, y).kind.is_water() {
                        continue;
                    }
                    land += 1;
                    if built[(y * w + x) as usize] {
                        b += 1;
                    }
                    if visible(s, x, y) {
                        view += 1;
                    }
                }
            }
            if land == 0 {
                continue;
            }
            let rural = (b as f32) < 0.25 * land as f32;
            land_a += land;
            if rural {
                rural_a += land;
            }
            land_v += view;
            if rural {
                rural_v += view;
            } else {
                built_v += view;
            }
        }
    }
    (
        rural_v as f32 / land_v.max(1) as f32,
        rural_a as f32 / land_a.max(1) as f32,
        built_v as f32,
    )
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(7);
    let fw: i32 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(7040);
    let fh: i32 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(1440);
    let mut days: Vec<f64> = a.iter().skip(4).filter_map(|v| v.parse().ok()).collect();
    if days.is_empty() {
        days = vec![23.0, 50.0, 100.0, 150.0];
    }
    let sky = (0.30 * fh as f32) as i32;
    let vp = map::world_for_viewport(fw, fh);
    let focus = map::screen_to_tile(&vp, fw as f32 * 0.5, fh as f32 * 0.5);
    let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
    s.ending.world_days = 1e9;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, fw, fh);
    s.set_horizon(sky, (160.0 * fh as f32 / 1440.0) as i32);
    let t0 = std::time::Instant::now();
    s.run_to(8.0 * 86400.0);
    s.plan_rail();
    println!("seed {seed} fb {fw}x{fh} world {}x{}", vp.w, vp.h);
    println!("  day  residents  empl   lots towers aparts farms industry  built_cells  country_view  country_map  blocks  secs");
    for d in days {
        s.run_to(d * 86400.0);
        s.plan_rail();
        let js = s.job_stats();
        let n = |k: LotKind| s.lots.iter().filter(|l| l.kind == k).count();
        let (cv, ca, bv) = countryside(&s);
        println!(
            "  {d:>4.0}  {:>9}  {:>5}  {:>5} {:>6} {:>6} {:>5} {:>8}  {:>11.0}  {:>11.1}%  {:>10.1}%  {:>6}  {:.0}",
            s.residents(),
            js.employed,
            s.lots.len(),
            n(LotKind::Tower),
            n(LotKind::Apartment),
            n(LotKind::Farmhouse),
            n(LotKind::Industry),
            bv,
            cv * 100.0,
            ca * 100.0,
            s.blocks().open.len(),
            t0.elapsed().as_secs_f32()
        );
    }
}
