//! Shared iso geometry. The renderer imports these, so the projection, the
//! world size and the coverage tests can never disagree.
//!
//! B109/D108: the tile is 64 px wide at the old scale and 128 px at the real
//! one, and the choice is made at run time (`set_real`, or the environment
//! variable `CITYLIVE_WORLD_SCALE=real`) because every crate reads these.
//! `render::worldscale` is the public face of the same switch.

use std::sync::atomic::{AtomicU8, Ordering};

// 0 = not read yet, 1 = old (64 px tile, old art), 2 = zoom (128 px tile, big art: the D108 look),
// 3 = big (B157/D142: the old 64 px tile and view, art at the person's ratio).
static MODE: AtomicU8 = AtomicU8::new(0);

fn mode() -> u8 {
    let m = MODE.load(Ordering::Relaxed);
    if m != 0 {
        return m;
    }
    let v = std::env::var("CITYLIVE_WORLD_SCALE").unwrap_or_default().to_ascii_lowercase();
    let r = match v.as_str() {
        "zoom" => 2,
        "real" | "big" => 3,
        _ => 1,
    };
    let _ = MODE.compare_exchange(0, r, Ordering::Relaxed, Ordering::Relaxed);
    MODE.load(Ordering::Relaxed)
}

/// Is the art drawn at the person's ratio (the bigger things)? True for `zoom` and `big`.
#[inline]
pub fn real() -> bool {
    mode() >= 2
}

/// Is the D108 128 px tile ("zoom") in force?
#[inline]
pub fn zoom() -> bool {
    mode() == 2
}

/// Choose the art scale: bigger things on the old 64 px tile. Call before anything is drawn or sized.
pub fn set_real(on: bool) {
    MODE.store(if on { 3 } else { 1 }, Ordering::Relaxed);
}

/// Choose the D108 128 px tile.
pub fn set_zoom() {
    MODE.store(2, Ordering::Relaxed);
}

/// 1 on the 64 px tile, 2 on the zoom tile. Geometry of the ground follows this.
#[inline]
pub fn tile_k() -> i32 {
    if zoom() { 2 } else { 1 }
}

/// Scale of engine-drawn plan art (vehicle length and width, rolling stock): 1 old, 1.5 big, 2 zoom.
#[inline]
pub fn art_k() -> f32 {
    match mode() {
        2 => 2.0,
        3 => 1.5,
        _ => 1.0,
    }
}

/// Scale of engine-drawn heights (vehicle bodies, engine building walls): 1 old, 2 big and zoom.
#[inline]
pub fn art_v() -> i32 {
    if real() { 2 } else { 1 }
}

/// Tile diamond width in pixels (D61: 64-px art shown at 1x; D108: 128 at 2x).
#[inline]
pub fn tile_w() -> i32 {
    64 * tile_k()
}
/// Tile diamond height in pixels (2:1 projection).
#[inline]
pub fn tile_h() -> i32 {
    32 * tile_k()
}
#[inline]
pub fn half_w() -> i32 {
    tile_w() / 2
}
#[inline]
pub fn half_h() -> i32 {
    tile_h() / 2
}

/// Art detail multiplier: how many pixels one pixel of the original 32-px art
/// became in D61's 64-px art. Draw code multiplies hand-tuned pixel sizes by
/// this instead of carrying a second set of numbers.
#[inline]
pub fn detail() -> i32 {
    tile_w() / 32
}

/// Pixels per terrain level. Deliberately smaller than `half_h`: with 16 px per
/// level a one-level ramp would rise exactly as much as the projection drops
/// across one tile, so the ramp would come out screen-horizontal and invisible.
/// At 12 px a ramp reads as a gentle slope and a step as a 12 px terrace.
#[inline]
pub fn height_unit() -> i32 {
    12 * tile_k()
}

// ---------------------------------------------------------------------------
// D174/B190: the view zoom.
//
// B190 round 2: OFF unless `CITYLIVE_VIEW_ZOOM=90` (motion strips showed
// walkers and cars changing width by a pixel at the dropped columns).
// With it on, the product view (`big`) draws the world at 90 %: the framebuffer the world is
// built for is 10/9 of the screen each way (so the map that fills a screen is
// about 11 % bigger each way, 162x162 -> 180x180 tiles on the owner's desk) and the
// presenters map it back onto the screen with a nearest-neighbour 9:10 step
// (the Plasma plugin's texture is already drawn at the head's size with
// `QSGTexture::Nearest`; the CPU slicers use the same rule). No colour is ever
// blended, so the pixel art stays hard-edged.
//
// A world saved at the old size keeps the old view (its map size is fixed by
// the save): the wallpaper turns the zoom off while that world lives, and the
// next world is founded at 90 %. 0 = not decided (follow the mode), 1 = off,
// 2 = on.
static VIEW_ZOOM: AtomicU8 = AtomicU8::new(0);

/// The zoom as `(num, den)`: one framebuffer pixel is `num/den` of a screen
/// pixel. `(9, 10)` in the product view, `(1, 1)` everywhere else.
#[inline]
pub fn view_zoom() -> (i32, i32) {
    let on = match VIEW_ZOOM.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        // B190 round 2: off by default. The nearest 10->9 step drops one art
        // column in ten, so a moving sprite changes width as it crosses one
        // (D168); `CITYLIVE_VIEW_ZOOM=90` turns it on for a look.
        _ => mode() == 3 && std::env::var("CITYLIVE_VIEW_ZOOM").map(|v| v.trim() == "90").unwrap_or(false),
    };
    if on { (9, 10) } else { (1, 1) }
}

/// Is the 90 % view in force?
#[inline]
pub fn view_zoomed() -> bool {
    view_zoom() != (1, 1)
}

/// Turn the 90 % view on or off (an old-size save turns it off), or `None` to
/// follow the mode again.
pub fn set_view_zoom(on: Option<bool>) {
    VIEW_ZOOM.store(
        match on {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        Ordering::Relaxed,
    );
}

/// Screen pixel (after the integer `scale`) -> framebuffer pixel (floor).
#[inline]
pub fn screen_to_fb(px: i32, scale: u32) -> i32 {
    screen_to_fb_z(px, scale, view_zoom())
}

/// The first screen pixel whose framebuffer pixel is `fb` (the inverse of
/// [`screen_to_fb`]: `screen_to_fb(fb_to_screen(f)) == f`).
#[inline]
pub fn fb_to_screen(fb: i32, scale: u32) -> i32 {
    fb_to_screen_z(fb, scale, view_zoom())
}

/// [`screen_to_fb`] for a given zoom.
#[inline]
pub fn screen_to_fb_z(px: i32, scale: u32, (n, d): (i32, i32)) -> i32 {
    let k = scale.max(1) as i64 * n as i64;
    (px as i64 * d as i64).div_euclid(k) as i32
}

/// [`fb_to_screen`] for a given zoom: `ceil(fb * scale * num / den)`.
#[inline]
pub fn fb_to_screen_z(fb: i32, scale: u32, (n, d): (i32, i32)) -> i32 {
    let k = scale.max(1) as i64 * n as i64;
    (fb as i64 * k + d as i64 - 1).div_euclid(d as i64) as i32
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    /// `fb_to_screen(f)` is the first screen pixel whose framebuffer pixel is
    /// at least `f` (at 90 % one framebuffer pixel in ten has no screen pixel
    /// of its own, so it cannot be an exact inverse). The rect slicer relies on
    /// `screen_to_fb(x) >= f  <=>  x >= fb_to_screen(f)`.
    #[test]
    fn screen_and_fb_invert() {
        for z in [(9, 10), (1, 1)] {
            for s in [1u32, 2] {
                for f in -20..500 {
                    let x0 = fb_to_screen_z(f, s, z);
                    for x in x0 - 3..x0 + 3 {
                        assert_eq!(screen_to_fb_z(x, s, z) >= f, x >= x0, "z {z:?} s {s} f {f} x {x}");
                    }
                }
                for x in -20..2000 {
                    assert!(screen_to_fb_z(x + 1, s, z) >= screen_to_fb_z(x, s, z));
                }
            }
        }
        assert_eq!(screen_to_fb_z(7040, 1, (9, 10)), 7822);
        assert_eq!(screen_to_fb_z(1440, 1, (9, 10)), 1600);
        assert_eq!(screen_to_fb_z(7040, 1, (1, 1)), 7040);
        assert_eq!(fb_to_screen_z(77, 2, (1, 1)), 154);
    }
}
