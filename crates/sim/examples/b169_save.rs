//! B169: overlaps of lots with lanes and the railway's track ground in a save (compiles on master too).
//!   cargo run --release -p sim --example b169_save -- <save.sav>
use sim::Sim;
fn main() {
    let p = std::env::args().nth(1).expect("save");
    let s = Sim::load(std::path::Path::new(&p)).expect("load");
    let track = |x: i32, y: i32| {
        let q = (x, y);
        s.rail.line.contains(&q) || s.rail.twin.contains(&q) || s.rail.sidings.contains(&q)
            || s.rail.station_build.as_ref().is_some_and(|sb| sb.platforms.iter().any(|a| (a.0, a.1) == q) || sb.canopy.contains(&q) || sb.forecourt.contains(&q))
    };
    let (mut road, mut rail) = (Vec::new(), Vec::new());
    for (i, l) in s.lots.iter().enumerate() {
        let walled = !matches!(l.kind, sim::LotKind::Park | sim::LotKind::Landmark(sim::landmarks::LandmarkKind::Plaza));
        let (mut r, mut t) = (0, 0);
        for y in l.y..l.y + l.h { for x in l.x..l.x + l.w {
            if s.map.at(x, y).kind.is_lane() { r += 1; }
            if walled && track(x, y) { t += 1; }
        } }
        if r > 0 { road.push((i, l.kind, l.x, l.y, l.w, l.h, r)); }
        if t > 0 { rail.push((i, l.kind, l.x, l.y, l.w, l.h, t)); }
    }
    println!("lots {} | lots on a lane: {} | walled lots on track ground: {}", s.lots.len(), road.len(), rail.len());
    for r in &road { println!("  road: {:?}", r); }
    for r in &rail { println!("  rail: {:?}", r); }
}
