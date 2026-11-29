//! B195: dump each rooftop venue on an apartment block, an office and a tower,
//! by day and at night, as PPM sprites on a flat backdrop (a visual check of
//! the furniture before the people are put on it).
//!
//! `cargo run -p buildkit --example b195_roofs -- <out dir>`
use buildkit::*;
use map::rooftop::{pack, Venue};

fn ppm(sp: &Sprite, path: &str, bg: [u32; 3]) {
    let mut b = format!("P6\n{} {}\n255\n", sp.w, sp.h).into_bytes();
    for p in &sp.px {
        let a = if (p >> 24) >= 0x80 { 255 } else { 0 };
        for (k, sh) in [16, 8, 0].iter().enumerate() {
            let c = (p >> sh) & 255;
            b.push(((c * a + bg[k] * (255 - a)) / 255) as u8);
        }
    }
    std::fs::write(path, b).unwrap();
}

fn main() {
    render::worldscale::init_product();
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let fams = [
        (BuildingFunction::Apartment, BuildingType::ApartmentGenerated, 7u8, (2u8, 2u8), BuildingStyle::European),
        (BuildingFunction::Office, BuildingType::OfficeGenerated, 9, (2, 2), BuildingStyle::ModernGlass),
        (BuildingFunction::Tower, BuildingType::TowerGenerated, 22, (2, 2), BuildingStyle::HighEnd),
    ];
    for (fi, (func, bt, storeys, fp, style)) in fams.iter().enumerate() {
        for v in Venue::ALL {
            for (li, light) in [Light::day(), Light::night()].iter().enumerate() {
                let mut s = bt.default_spec(0x5151 + fi as u64 * 991 + v.code() as u64 * 31, 7);
                s.function = *func;
                s.building_type = Some(*bt);
                s.footprint = *fp;
                s.storeys = *storeys;
                s.style = *style;
                s.era = Era::Metropolis;
                s.roof_venue = pack(v, 0x77 + fi as u32 * 13 + v.code() as u32);
                let mut sp = Sprite::new(1, 1);
                draw(&s, light, &mut sp);
                let name = format!("{out}/f{fi}_{:?}_{}.ppm", v, if li == 0 { "day" } else { "night" });
                ppm(&sp, &name, if li == 0 { [150, 170, 190] } else { [24, 30, 48] });
                eprintln!("{name} {}x{} deck {:?}", sp.w, sp.h, sp.deck);
            }
        }
    }
}
