//! B223: load saves and print a hash of everything the land is made of, so a
//! build before and after the recipe generator can be compared byte for byte.
use std::hash::{Hash, Hasher};

fn main() {
    for p in std::env::args().skip(1) {
        let t0 = std::time::Instant::now();
        let s = sim::Sim::load(std::path::Path::new(&p)).expect("load");
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let m = &s.map;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for t in &m.tiles {
            t.corner.hash(&mut h);
            (t.kind as u8).hash(&mut h);
            t.aux.hash(&mut h);
            format!("{:?}", t.prop).hash(&mut h);
        }
        m.water_class.hash(&mut h);
        format!("{:?}", m.landforms).hash(&mut h);
        format!("{:?}", m.river.as_ref().map(|r| (&r.path, &r.surface))).hash(&mut h);
        println!(
            "{p}: {}x{} biome {} lots {} pop {} map-hash {:016x} (load {ms:.0} ms)",
            m.w,
            m.h,
            m.biome.name(),
            s.lots.len(),
            s.population(),
            h.finish()
        );
    }
}
