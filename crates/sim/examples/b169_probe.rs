//! B169: how many lot tiles sit on a lane tile (a road drawn across a building)?
//!   cargo run --release -p sim --example b169_probe -- <save.sav>
//!   cargo run --release -p sim --example b169_probe -- <seed> <days> [biome]
use sim::audit::{audit, Overlap};
use sim::{Pace, Sim};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut s = if a[0].ends_with(".sav") {
        Sim::load(std::path::Path::new(&a[0])).expect("load")
    } else {
        let seed: u64 = a[0].parse().unwrap();
        let days: f64 = a[1].parse().unwrap();
        let biome = a.get(2).and_then(|n| map::Biome::LIVE.into_iter().find(|b| b.name() == n)).unwrap_or(map::Biome::Temperate);
        let vp = map::world_for_viewport(7040, 1440);
        let focus = map::screen_to_tile(&vp, 3520.0, 720.0);
        let mut s = Sim::with_focus_in(seed, Pace::Month, vp.w, vp.h, focus, Some(biome));
        s.ending.world_days = 1e9;
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    };
    if let Ok(extra) = std::env::var("EXTRA_DAYS") {
        let mut n = 0.0;
        for d in extra.split(',').map(|v| v.parse::<f64>().unwrap()) {
            let t0 = s.time + d * 86400.0;
            s.run_to(t0);
            s.plan_rail();
            n += d;
            let r = audit(&s);
            println!("+{n} days: lots {} building/rail {} building/road {} building/building {}", s.lots.len(), r.count(Overlap::BuildingRail), r.count(Overlap::BuildingRoad), r.count(Overlap::BuildingBuilding));
        }
    }
    let (mut hw, mut rp, mut hw_near) = (0, 0, 0);
    for y in 0..s.map.h { for x in 0..s.map.w {
        let a = s.map.at(x, y).aux;
        if a & map::AUX_HIGHWAY != 0 { hw += 1; }
        if a & map::AUX_RAMP != 0 { rp += 1; }
        if a & (map::AUX_HIGHWAY | map::AUX_RAMP) != 0 && s.lots.iter().any(|l| x >= l.x - 1 && x <= l.x + l.w && y >= l.y - 1 && y <= l.y + l.h) { hw_near += 1; }
    } }
    println!("highway tiles {hw} ramp tiles {rp} within 1 tile of a lot {hw_near}");
    let mut lv = std::collections::BTreeMap::new();
    let mut slope = 0;
    for y in 0..s.map.h { for x in 0..s.map.w {
        let tl = s.map.at(x, y);
        if tl.kind.is_lane() {
            *lv.entry(tl.corner[0]).or_insert(0) += 1;
            if !(tl.corner[0]==tl.corner[1] && tl.corner[1]==tl.corner[2] && tl.corner[2]==tl.corner[3]) { slope += 1; }
        }
    } }
    println!("lane tiles by level {:?}, sloped {slope}", lv);
    let mut steep = Vec::new();
    for y in 1..s.map.h-1 { for x in 1..s.map.w-1 {
        let tl = s.map.at(x, y);
        if !tl.kind.is_lane() { continue; }
        let mut worst = 0i32; let mut at = (0,0);
        for (dx,dy) in [(1,0),(0,1),(-1,0),(0,-1)] {
            let n = s.map.at(x+dx,y+dy);
            if n.is_water() { continue; }
            let dd = tl.corner[0] as i32 - n.corner[0] as i32;
            if dd > worst { worst = dd; at = (dx,dy); }
        }
        if worst >= 2 { steep.push((x,y,worst,at)); }
    } }
    println!("lane tiles >=2 levels above a neighbour: {}", steep.len());
    for s2 in steep.iter().take(8) { println!("   {:?}", s2); }
    let r = audit(&s);
    println!("lots {} building/rail {} building/road {} building/building {} park/road {}", s.lots.len(), r.count(Overlap::BuildingRail), r.count(Overlap::BuildingRoad), r.count(Overlap::BuildingBuilding), r.count(Overlap::ParkRoad));
    for f in r.samples.iter().filter(|f| (f.what == Overlap::BuildingRoad || f.what == Overlap::BuildingRail)).take(12) {
        println!("  {:?}", (f.x, f.y, f.lots));
        if let Some(i) = f.lots.0 { let l = &s.lots[i as usize]; println!("    lot {:?} stage {:?} at {},{} {}x{} tile {:?} aux {:#x}", l.kind, l.stage, l.x, l.y, l.w, l.h, s.map.at(f.x, f.y).kind, s.map.at(f.x, f.y).aux); }
    }
}
