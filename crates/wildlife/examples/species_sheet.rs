//! B214: the species sheet. Every table row's original sprites (three wing
//! frames, standing/perched, swimming) on a light ground beside the product
//! view's 1.75 m person (18 px), all at scale 1.
//!
//! `cargo run -p wildlife --example species_sheet -- OUT.ppm OUT.tsv`
//! writes the raw sheet and a label table (x, y, name) for the PNG step.

use render::framebuffer::Sprite;
use wildlife::art;
use wildlife::species_data::ROWS;

fn blit(buf: &mut [u32], w: usize, s: &Sprite, x: i32, y: i32) {
    for sy in 0..s.h {
        for sx in 0..s.w {
            let c = s.px[sy * s.w + sx];
            if c >> 24 == 0 {
                continue;
            }
            let (px, py) = (x + sx as i32, y + sy as i32);
            if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) * w + (px as usize) < buf.len() {
                buf[py as usize * w + px as usize] = c;
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or("species.ppm".into());
    let tsv = args.get(2).cloned().unwrap_or("species.tsv".into());
    render::worldscale::set(render::worldscale::WorldScale::Real);
    let arts = art::build_all();
    let person = render::people_art::figure_sprite(0, 1, 0, false, false);
    let cols = 3usize;
    let (cw, ch) = (300usize, 44usize);
    let rows = ROWS.len().div_ceil(cols);
    let (w, h) = (cols * cw, rows * ch + 8);
    let mut buf = vec![0xff8c_9a86u32; w * h];
    let mut labels = String::new();
    for (i, (r, a)) in ROWS.iter().zip(arts.iter()).enumerate() {
        let (cx, cy) = ((i % cols) * cw, (i / cols) * ch + 4);
        let base = (cy + ch - 6) as i32; // the ground line of this cell
        // The person, feet on the ground line.
        blit(&mut buf, w, &person, cx as i32 + 4, base - person.h as i32);
        let mut x = cx as i32 + 4 + person.w as i32 + 4;
        let mut put = |s: &Sprite, buf: &mut [u32]| {
            blit(buf, w, s, x, base - s.h as i32);
            x += s.w as i32 + 3;
        };
        if r.wingspan_m > 0.0 {
            for f in &a.fly {
                put(f, &mut buf);
            }
        }
        put(&a.sit[0], &mut buf);
        if wildlife::cast::role(r) == wildlife::cast::Role::Duck || wildlife::cast::role(r) == wildlife::cast::Role::Swan {
            put(&a.swim[0], &mut buf);
            put(&a.swim[1], &mut buf);
        }
        // Ground line.
        for gx in cx + 2..cx + cw - 6 {
            buf[(base as usize) * w + gx] = 0xff5e_6a58;
        }
        labels.push_str(&format!("{}\t{}\t{} ({:.2} m, {:.2} m span)\n", x + 4, base - 12, r.common, r.length_m, r.wingspan_m));
    }
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    for c in buf {
        ppm.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
    std::fs::write(&out, ppm).unwrap();
    std::fs::write(&tsv, labels).unwrap();
    println!("species sheet {w}x{h}: {} rows -> {out}", ROWS.len());
}
