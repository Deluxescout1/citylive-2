//! B249: every window scene at three window sizes, frames left to right, as a
//! PPM (argument: output path). Rows: scenes; column groups: 9x25, 8x13, 5x8.
use render::interiors::{px, Look};
use render::palette;

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "b249_sheet.ppm".into());
    let sizes = [(9i32, 25i32), (8, 13), (5, 8)];
    let frames = [0u16, 1, 2, 3, 5, 7];
    let bases = [palette::rgb(0xF6, 0xC8, 0x77), palette::rgb(0xD4, 0x88, 0x42)];
    let cell_w = 12;
    let row_h = 28;
    let group_w = frames.len() as i32 * cell_w + 6;
    let w = (group_w * sizes.len() as i32) as usize;
    let h = (19 * row_h) as usize;
    let mut img = vec![palette::rgb(0x1A, 0x1E, 0x38); w * h];
    for s in 1..20u16 {
        let base = bases[(s % 2) as usize];
        for (gi, &(ww, wh)) in sizes.iter().enumerate() {
            for (fi, &f) in frames.iter().enumerate() {
                // walkers: frame = x + 4
                let fr = if [1u16, 8, 11, 13, 14, 17, 19].contains(&s) { if f == 0 { 0 } else { 4 + f % (ww as u16) } } else { f };
                let l: Look = (s << 11) | fr;
                let ox = gi as i32 * group_w + fi as i32 * cell_w;
                let oy = (s as i32 - 1) * row_h + 1;
                for y in 0..wh {
                    for x in 0..ww {
                        let c = px(l, x, y, ww, wh, base, 0x2345 + s as u32 * 77);
                        img[((oy + y) as usize) * w + (ox + x) as usize] = c;
                    }
                }
            }
        }
    }
    let mut buf = format!("P6\n{w} {h}\n255\n").into_bytes();
    for c in img {
        buf.extend_from_slice(&[palette::r(c), palette::g(c), palette::b(c)]);
    }
    std::fs::write(out, buf).unwrap();
}
