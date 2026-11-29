//! B147: the mark a clicked dispatch leaves on the wallpaper.
//!
//! The wallpaper is the whole map (D142), so "jump to the incident" cannot pan
//! anything: it rings the incident's tile instead, in the amber the rest of the
//! city's chrome uses, with a dark edge under it so it reads on a lit street and
//! on a blackout alike. It lives here (not in the presentation backend) so the
//! shot tools draw exactly what the wallpaper draws.

use crate::framebuffer::{Framebuffer, Rect};
use crate::palette::{rgb, Color};

/// The amber of the mark.
const GOLD: Color = rgb(255, 198, 92);
/// The dark edge under it.
const EDGE: Color = rgb(52, 32, 8);

/// Draw the mark at a screen point, `age` seconds after the click. It pulses
/// (so a still frame and a moving wallpaper both read as "here") and fades over
/// its last 1.6 s. Returns the pixels it touched, for the caller's damage.
pub fn dispatch_mark(fb: &mut Framebuffer, at: (f32, f32), age: f32, life: f32) -> Rect {
    let pulse = (age * 3.4).sin() * 0.5 + 0.5;
    let fade = ((life - age) / 1.6).clamp(0.0, 1.0);
    if fade <= 0.0 {
        return Rect::EMPTY;
    }
    let (gold, dark) = (GOLD, EDGE);
    let (cx, cy) = at;
    let rx = 19.0 + 5.0 * pulse;
    let mut x0 = i32::MAX;
    let mut y0 = i32::MAX;
    let mut x1 = i32::MIN;
    let mut y1 = i32::MIN;
    let mut put = |fb: &mut Framebuffer, x: f32, y: f32, col: Color, cov: f32| {
        let (ix, iy) = (x.round() as i32, y.round() as i32);
        fb.put_blended(ix, iy, col, cov * fade);
        x0 = x0.min(ix);
        y0 = y0.min(iy);
        x1 = x1.max(ix + 1);
        y1 = y1.max(iy + 1);
    };
    // The ring: an ellipse on the ground plane, dark edge under a bright line
    // and a soft inner glow.
    let n = ((rx * 7.0) as i32).max(64);
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let (s, c) = a.sin_cos();
        for (r, col, cov) in [(rx + 1.0, dark, 0.9), (rx, gold, 0.95), (rx - 2.0, gold, 0.42)] {
            put(fb, cx + c * r, cy + s * r * 0.5, col, cov);
        }
    }
    // Four ticks outside the ring, so the mark is a sight and not a puddle.
    for (dx, dy) in [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
        for k in 0..5 {
            let r = rx + 3.0 + k as f32;
            let (px, py) = (cx + dx * r, cy + dy * r * 0.5);
            put(fb, px, py - 1.0, dark, 0.75);
            put(fb, px, py, gold, 0.9);
        }
    }
    if x0 > x1 {
        return Rect::EMPTY;
    }
    // One pixel of slack so the soft edge is restored too.
    Rect {
        x0: x0 - 1,
        y0: y0 - 1,
        x1: x1 + 1,
        y1: y1 + 1,
    }
}
