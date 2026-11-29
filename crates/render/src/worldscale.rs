//! B109/D105: one switch for the size of the built world.
//!
//! People are 18 px for 1.75 m (B103), so the world is drawn at about 10.3 px
//! per metre, vertically. A tile is 3.5 m on a side (64 px across the diamond),
//! which along a tile edge is 32 px for 3.5 m, so about 9.1 px per metre
//! horizontally. Until now buildings, trees and street furniture were drawn at
//! well under that (a storey was 10-14 px, a person 18). [`WorldScale::Real`]
//! draws them at the real ratio; [`WorldScale::Old`] keeps the art as it was, so
//! nothing changes until the city layout is fitted to the bigger buildings
//! (B109 part B).
//!
//! The setting is process-wide and read where art is drawn. `CITYLIVE_WORLD_SCALE=real`
//! turns it on from the environment; tools and tests call [`set`].


/// How big the built world is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldScale {
    /// The art as it was before B109.
    Old,
    /// B157/D142: the old 64 px tile and view, with buildings, trees and props at the person's ratio.
    Real,
    /// D108: the same bigger art on a 128 px tile (the wallpaper shows a quarter of the map). Hidden.
    Zoom,
}

/// An adult, in pixels (B103) and metres.
pub const PERSON_PX: f32 = 18.0;
pub const PERSON_M: f32 = 1.75;
/// Vertical pixels per metre, from the person.
pub const PX_PER_M: f32 = PERSON_PX / PERSON_M;
/// Pixels per metre along a tile edge (32 px per 3.5 m tile).
pub const PX_PER_M_EDGE: f32 = 32.0 / 3.5;

/// One storey at the real scale (3 m), in pixels.
pub const STOREY_PX: i32 = 30;
/// A door at the real scale (2.1 m), in pixels.
pub const DOOR_PX: i32 = 21;

/// The scale in force (the switch itself lives in `map::iso_consts`, which
/// every crate reads).
pub fn get() -> WorldScale {
    if map::iso_consts::zoom() {
        WorldScale::Zoom
    } else if map::iso_consts::real() {
        WorldScale::Real
    } else {
        WorldScale::Old
    }
}

/// Choose the scale (tools, tests, and the settings once part B lands).
pub fn set(s: WorldScale) {
    match s {
        WorldScale::Old => map::iso_consts::set_real(false),
        WorldScale::Real => map::iso_consts::set_real(true),
        WorldScale::Zoom => map::iso_consts::set_zoom(),
    }
}

/// The one lock a test takes while it flips the process-wide scale with it:
/// tests that *read* the scale (extents, sway, shadows) take this too, or a
/// parallel suite runs them mid-flip and they measure the wrong art.
pub static SCALE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `f` with the scale pinned to `s`, restoring whatever was in force
/// after. Only for tests/tools: the wallpaper pins once at start-up.
pub fn with_scale<T>(s: WorldScale, f: impl FnOnce() -> T) -> T {
    let _g = SCALE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = get();
    set(s);
    let out = f();
    set(old);
    out
}

/// B157/D142: the product draws the old 64 px view with the bigger art. Binaries that put the
/// wallpaper on a screen call this first. `CITYLIVE_WORLD_SCALE=old` gives the pre-D105 art,
/// `zoom` the D108 128 px tile. (The library default stays Old so the unit tests, which pin
/// pixel positions at the old art, keep their meaning.)
pub fn init_product() {
    let v = std::env::var("CITYLIVE_WORLD_SCALE").unwrap_or_default().to_ascii_lowercase();
    set(match v.as_str() {
        "old" => WorldScale::Old,
        "zoom" => WorldScale::Zoom,
        _ => WorldScale::Real,
    });
}

/// True when the real scale is in force.
#[inline]
pub fn is_real() -> bool {
    get() != WorldScale::Old && !SUSPENDED.with(|c| c.get())
}

/// While alive, the scale reads as old: art that is drawn at the old size and
/// then grown (the exotic trees) must not scale twice. Thread-local.
pub struct Suspend(WorldScale);

thread_local! {
    static SUSPENDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Pause the real scale on this thread until the guard drops.
pub fn suspend() -> Suspend {
    let was = SUSPENDED.with(|c| c.replace(true));
    Suspend(if was { WorldScale::Old } else { WorldScale::Real })
}

impl Drop for Suspend {
    fn drop(&mut self) {
        SUSPENDED.with(|c| c.set(self.0 == WorldScale::Old));
    }
}

/// `old` at the old scale, `real` at the real one.
#[inline]
pub fn pick<T>(old: T, real: T) -> T {
    if is_real() { real } else { old }
}

/// Scale a vertical pixel size drawn for the old art: a storey (about 12 px)
/// becomes 30. Only the real scale changes it.
#[inline]
pub fn vy(px: i32) -> i32 {
    if is_real() { ((px as f32) * V_FACTOR).round() as i32 } else { px }
}

/// Scale a horizontal pixel size (a window's width, a door's width).
#[inline]
pub fn hx(px: i32) -> i32 {
    if is_real() { ((px as f32) * H_FACTOR).round() as i32 } else { px }
}

/// How much taller a tree is drawn at the real scale: an oak went from 3.5 m
/// to about 9 m (small) and from 5 m to about 14 m (large); a poplar to 16 m.
pub const TREE_K: f32 = 2.0;

/// D108: a tile is drawn twice as wide at the real scale (128 px for about
/// 7 m), so the plan geometry of every sprite doubles: this is that factor.
#[inline]
pub fn tile_k() -> f32 {
    if is_real() { map::iso_consts::tile_k() as f32 } else { 1.0 }
}

/// The tree scale in force: 1 at the old scale.
#[inline]
pub fn tree_k() -> f32 {
    if is_real() { TREE_K } else { 1.0 }
}

/// Scale a tree dimension (pixels).
#[inline]
pub fn tk(px: i32) -> i32 {
    if is_real() { ((px as f32) * TREE_K).round() as i32 } else { px }
}

/// How much taller a tree is drawn at the real scale: an oak went from 3.5 m
/// The vertical growth of the old art at the real scale (12 px storey to 30).
pub const V_FACTOR: f32 = 2.5;
/// The horizontal growth of a window or a door (a 4 px window to 10).
pub const H_FACTOR: f32 = 2.4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_person_sets_the_ratio() {
        assert!((PX_PER_M - 10.29).abs() < 0.01);
        // A storey of 3 m is about 30 px at the person's ratio.
        assert!((STOREY_PX - (3.0 * PX_PER_M).round() as i32).abs() <= 1);
        assert!((DOOR_PX - (2.1 * PX_PER_M).round() as i32).abs() <= 1);
    }
}
