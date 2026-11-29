//! B194: the skyline and the room between buildings, as numbers.
//!   cargo run --release -p sim --example b194_skyline -- SEED [DAYS...]
//!   cargo run --release -p sim --example b194_skyline -- --save PATH [DAYS-AFTER...]
//! (`B194_WRITE=OUT` writes the save as it stands after the last day)
//! Grows the world the shot tool grows (7040x1440, temperate) or loads a save
//! framed the same way, and prints at each day: residents, population, the
//! height histogram of finished buildings per ring (core / mid / edge, by
//! distance from the downtown centre over the built city's radius), green lots
//! and blocks, courtyard blocks and how often two touching buildings on the
//! same street share a height.
use sim::LotKind;

const BINS: [(u8, u8, &str); 6] = [
    (1, 2, "1-2"),
    (3, 4, "3-4"),
    (5, 7, "5-7"),
    (8, 10, "8-10"),
    (11, 19, "11-19"),
    (20, 255, "20+"),
];

fn building(k: LotKind) -> bool {
    !matches!(
        k,
        LotKind::Park
            | LotKind::Cemetery
            | LotKind::Farmhouse
            | LotKind::Barn
            | LotKind::LogCabin
            | LotKind::CarPark
            | LotKind::ChargingHub
    )
}

fn report(s: &sim::Sim, label: &str) {
    let (rc, ring) = s.skyline_rings();
    let mut hist = [[0u32; 6]; 3];
    let mut sum = [0f32; 3];
    let mut n = [0u32; 3];
    for l in s.lots.iter().filter(|l| l.finished() && building(l.kind)) {
        let r = ring(l.x + l.w / 2, l.y + l.h / 2);
        let b = BINS.iter().position(|(a, z, _)| l.storeys >= *a && l.storeys <= *z).unwrap_or(0);
        hist[r][b] += 1;
        sum[r] += l.storeys as f32;
        n[r] += 1;
    }
    // Two buildings that touch along a street with the same number of storeys.
    let blds: Vec<&sim::Lot> = s.lots.iter().filter(|l| l.finished() && building(l.kind) && l.storeys > 0).collect();
    let (mut pairs, mut same) = (0u32, 0u32);
    for (i, a) in blds.iter().enumerate() {
        for b in blds.iter().skip(i + 1) {
            let touch_x = (a.x + a.w == b.x || b.x + b.w == a.x) && a.y < b.y + b.h && b.y < a.y + a.h;
            let touch_y = (a.y + a.h == b.y || b.y + b.h == a.y) && a.x < b.x + b.w && b.x < a.x + a.w;
            if touch_x || touch_y {
                pairs += 1;
                if a.storeys == b.storeys {
                    same += 1;
                }
            }
        }
    }
    let parks = s.lots.iter().filter(|l| l.kind == LotKind::Park).count();
    let park_tiles: i32 = s.lots.iter().filter(|l| l.kind == LotKind::Park).map(|l| l.w * l.h).sum();
    let (green_blocks, court_blocks, blocks) = s.block_greens();
    println!("   boxed in: {} peak {:.1}", s.boxed_in(), s.skyline_peak());
    println!(
        "{label}: residents {} population {} lots {} radius {:.0} | parks {parks} ({park_tiles} tiles) blocks {blocks} with a green {green_blocks} courtyards {court_blocks} | neighbours same height {same}/{pairs} ({:.0}%) | works {}",
        s.residents(),
        s.population(),
        s.lots.len(),
        rc,
        100.0 * same as f32 / pairs.max(1) as f32,
        s.lots.iter().filter(|l| !l.finished()).count(),
    );
    let kinds = [LotKind::House, LotKind::Townhouse, LotKind::Shop, LotKind::Apartment, LotKind::Office, LotKind::Tower];
    for (r, name) in ["core", "mid", "edge"].iter().enumerate() {
        let cells: Vec<String> = BINS.iter().enumerate().map(|(b, (_, _, t))| format!("{t}:{}", hist[r][b])).collect();
        let ks: Vec<String> = kinds
            .iter()
            .map(|k| {
                let c = s.lots.iter().filter(|l| l.finished() && l.kind == *k && ring(l.x + l.w / 2, l.y + l.h / 2) == r).count();
                format!("{}:{c}", &format!("{k:?}")[..3])
            })
            .collect();
        println!("   {name:<4} n {:>4} mean {:>5.1}  {}  | {}", n[r], sum[r] / n[r].max(1) as f32, cells.join(" "), ks.join(" "));
    }
}

/// B194_FIND: where the green lots stand on the 7040x1440 frame (for crops):
/// pocket parks (a block's front corner) and courtyard yards (inside a block).
fn find(s: &sim::Sim) {
    let (ox, oy, _, _) = s.viewport;
    let (hw, hh) = (map::iso_consts::half_w(), map::iso_consts::half_h());
    for l in s.lots.iter().filter(|l| l.kind == LotKind::Park && l.finished()) {
        let (cx, cy) = (l.x * 2 + l.w, l.y * 2 + l.h); // twice the centre
        let sx = ox + (cx - cy) * hw / 2;
        let sy = oy + (cx + cy) * hh / 2;
        let (i, j) = (
            (l.x - s.blocks().ox).div_euclid(9),
            (l.y - s.blocks().oy).div_euclid(9),
        );
        let r = s.grid_rect(i, j);
        let what = if l.x == r.x0 + 4 && l.y == r.y0 + 4 && l.w == 4 && l.h == 4 {
            "pocket"
        } else if l.x > r.x0 && l.y > r.y0 && l.x + l.w - 1 < r.x1 && l.y + l.h - 1 < r.y1 {
            "yard"
        } else {
            "green"
        };
        println!("   FIND {what} {}x{} at {},{} screen {sx},{sy} ring-r {:.2}", l.w, l.h, l.x, l.y, s.skyline_r(l.x, l.y));
    }
}

/// B194_BIOME=<name>: grow another land (default temperate).
fn biome() -> map::Biome {
    let want = std::env::var("B194_BIOME").unwrap_or_default();
    map::Biome::LIVE.into_iter().find(|b| b.name() == want).unwrap_or(map::Biome::Temperate)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (fw, fh) = (7040i32, 1440i32);
    let sky = (0.30 * fh as f32) as i32;
    let vp = map::world_for_viewport(fw, fh);
    if a.get(1).map(|v| v == "--save").unwrap_or(false) {
        let path = a.get(2).expect("save path");
        let mut s = sim::Sim::load(std::path::Path::new(path)).expect("load");
        // No world ending inside the run (the seeded runs do the same).
        s.ending.world_days = 1e9;
        s.set_viewport(vp.origin.0, vp.origin.1 + sky, fw, fh);
        s.set_horizon(sky, (160.0 * fh as f32 / 1440.0) as i32);
        let t0 = s.time;
        let mut days: Vec<f64> = a.iter().skip(3).filter_map(|v| v.parse().ok()).collect();
        if days.is_empty() {
            days = vec![0.0, 10.0, 30.0];
        }
        println!("save {path}: day {:.1}", s.days());
        let mut before: Vec<sim::Lot> = s.lots.clone();
        for d in days {
            s.run_to(t0 + d * 86400.0);
            report(&s, &format!("save +{d:.0}d (day {:.0})", s.days()));
            // What went: lots no longer there, and greens that are no longer green.
            if std::env::var("B194_DIFF").is_ok() {
                for b in &before {
                    match s.lots.iter().find(|l| l.x == b.x && l.y == b.y) {
                        None => println!("   gone: {:?} {}x{} at {},{} ({} storeys)", b.kind, b.w, b.h, b.x, b.y, b.storeys),
                        Some(l) if b.kind == LotKind::Park && l.kind != LotKind::Park => {
                            println!("   park built over: {}x{} at {},{} -> {:?}", b.w, b.h, b.x, b.y, l.kind)
                        }
                        _ => {}
                    }
                }
                before = s.lots.clone();
            }
        }
        // B194_WRITE=PATH: keep the grown city (to test the rebuild on it).
        if let Ok(out) = std::env::var("B194_WRITE") {
            s.save(std::path::Path::new(&out)).expect("write the save");
            println!("written {out}");
        }
        return;
    }
    let seed: u64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(7);
    let mut days: Vec<f64> = a.iter().skip(2).filter_map(|v| v.parse().ok()).collect();
    if days.is_empty() {
        days = vec![50.0, 150.0];
    }
    let focus = map::screen_to_tile(&vp, fw as f32 * 0.5, fh as f32 * 0.5);
    let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(biome()));
    s.ending.world_days = 1e9;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, fw, fh);
    s.set_horizon(sky, (160.0 * fh as f32 / 1440.0) as i32);
    s.run_to(8.0 * 86400.0);
    s.plan_rail();
    for d in days {
        s.run_to(d * 86400.0);
        s.plan_rail();
        report(&s, &format!("seed {seed} day {d:.0}"));
        if std::env::var("B194_FIND").is_ok() {
            find(&s);
        }
    }
}
