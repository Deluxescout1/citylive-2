//! B175 round 2: dump civic sprites (town hall) as PPM on a flat backdrop for a visual check.
use buildkit::*;
fn main() {
    render::worldscale::init_product();
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let styles = [BuildingStyle::NewEngland, BuildingStyle::BrickMainStreet, BuildingStyle::European, BuildingStyle::HighEnd];
    for (i, st) in styles.iter().enumerate() {
        let mut s = BuildingType::CivicTownHall.default_spec(0x1234 + i as u64 * 77, 40);
        s.footprint = (2, 2);
        s.storeys = 3;
        s.style = *st;
        let real = real_reroute(&s).unwrap_or(s.clone());
        let mut sp = Sprite::new(1, 1);
        draw(&real, &Light::day(), &mut sp);
        let mut b = format!("P6\n{} {}\n255\n", sp.w, sp.h).into_bytes();
        for p in &sp.px {
            let a = (p >> 24) as u32;
            let bg = 120u32;
            for sh in [16, 8, 0] {
                let c = (p >> sh) & 255;
                b.push(((c * a + bg * (255 - a)) / 255) as u8);
            }
        }
        std::fs::write(format!("{out}/th{i}.ppm"), b).unwrap();
        eprintln!("th{i} {}x{}", sp.w, sp.h);
    }
}
