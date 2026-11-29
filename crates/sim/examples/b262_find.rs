//! B262: list what each seed built in water (diagnostic for choosing frames).
fn main() {
    let biome = match std::env::args().nth(1).as_deref() { Some("Desert") => map::Biome::Desert, Some("Tundra") => map::Biome::Tundra, Some("Tropical") => map::Biome::Tropical, Some("Islands") => map::Biome::Islands, Some("Lagoon") => map::Biome::Lagoon, _ => map::Biome::Temperate };
    let (w, h) = (7040, 1440);
    for seed in 1..=std::env::args().nth(2).and_then(|v| v.parse().ok()).unwrap_or(12u64) {
        let vp = map::world_for_viewport(w, h);
        let focus = map::screen_to_tile(&vp, w as f32 * 0.5, h as f32 * 0.5);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(biome));
        s.ending.world_days = 1e9;
        let sky = (0.30 * h as f32) as i32;
        s.set_viewport(vp.origin.0, vp.origin.1 + sky, w, h);
        s.set_horizon(sky, 160);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(60.0 * 86400.0);
        s.plan_rail();
        if let Some(hb) = &s.rail.harbour {
            let q = hb.quay[hb.quay.len() / 2];
            let (wx, wy) = (q.0 + hb.water_dir.0, q.1 + hb.water_dir.1);
            println!("{biome:?} seed {seed}: harbour at {q:?} water {:?} width {:.1} piers {} ferry {} moored {}", s.map.water_kind(wx, wy), s.water_width(wx, wy), hb.piers.len(), hb.ferry.len(), hb.moored.len());
        }
        if let Some(z) = s.rail.marina { println!("{biome:?} seed {seed}: marina {z:?}"); }
        for j in &s.rail.isles.jetties { println!("{biome:?} seed {seed}: jetty {:?} {:?}", j.shore, s.map.water_kind(j.deck[0].0, j.deck[0].1)); }
    }
}
