//! B262: dump the water works of a save as ASCII (diagnostic).
use std::collections::HashMap;
fn main() {
    let p = std::env::args().nth(1).expect("save path");
    let mut s = sim::Sim::load(std::path::Path::new(&p)).expect("load");
    let (fw, fh) = (7040, 1440);
    let vp = map::world_for_viewport(fw, fh);
    let sky = (0.30 * fh as f32) as i32;
    s.set_viewport(vp.origin.0, vp.origin.1 + sky, fw, fh);
    s.set_horizon(sky, 160);
    for _ in 0..std::env::var("PROBE_STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(480u32) {
        s.time += 0.25;
        s.transport_step(0.25);
    }
    println!("time {:.2}d map {}x{} biome {:?} lots {} jetties {} isles {}", s.time / 86400.0, s.map.w, s.map.h, s.biome, s.lots.len(), s.rail.isles.jetties.len(), s.rail.isles.isles.len());
    let mut mark: HashMap<(i32, i32), char> = HashMap::new();
    if let Some(h) = &s.rail.harbour {
        println!("harbour quay {:?}..{:?} dir {:?} piers {:?} ferry {} moored {:?} shed {:?}", h.quay.first(), h.quay.last(), h.water_dir, h.piers, h.ferry.len(), h.moored, h.shed);
        for &q in &h.quay { mark.insert(q, 'q'); }
        for pr in &h.piers { for &q in pr { mark.insert(q, 'P'); } }
        for &q in &h.moored { mark.insert(q, 'b'); }
        for &q in &h.ferry { mark.entry(q).or_insert('f'); }
    }
    if let Some(m) = s.rail.marina {
        println!("marina {:?}", m);
        for y in m.y..m.y + m.h { for x in m.x..m.x + m.w { mark.insert((x, y), 'M'); } }
    }
    for (i, j) in s.rail.isles.jetties.iter().enumerate() {
        println!("jetty {i} shore {:?} dir {:?} deck {:?} lvl {} home {}", j.shore, j.dir, j.deck, j.level, j.home);
        for &q in j.deck.iter().take(j.visible_len()) { mark.insert(q, 'J'); }
        for q in j.berths() { mark.entry(q).or_insert('o'); }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (&(x, y), _) in &mark { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
    let pad = 8;
    println!("x from {}", (x0 - pad).max(0));
    for y in (y0 - pad).max(0)..=(y1 + pad).min(s.map.h - 1) {
        let mut line = String::new();
        for x in (x0 - pad).max(0)..=(x1 + pad).min(s.map.w - 1) {
            let c = mark.get(&(x, y)).copied().unwrap_or_else(|| if s.map.at(x, y).is_water() { match s.map.water_kind(x, y) { map::WaterKind::River => '~', map::WaterKind::Sea => 's', _ => 'w' } } else { '.' });
            line.push(c);
        }
        println!("{y:3} {line}");
    }
}
