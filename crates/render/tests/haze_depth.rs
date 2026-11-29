//! B109c item 2: the distance haze is a function of *depth*, not of the screen
//! row, so a tall hill near the viewer is not hazed like the far rows its
//! summit reaches into.
//!
//! The amount is measured without reading any private state: the same world is
//! drawn twice, once under a magenta sky band and once under a green one. The
//! haze mixes the ground towards the band's own bottom row, so the difference
//! between the two frames at a pixel is proportional to the haze there; ratios
//! of those differences need no calibration.
//!
//! Own file (own process): it switches the world scale to Real.

use map::{Kind, TileMap};
use render::{Framebuffer, Scene, SceneConfig, SceneMode};

const W: usize = 1600;
const H: usize = 800;
const SKY: f32 = 0.20;
/// The plain, in levels.
const PLAIN: u8 = 6;
/// The hill's top, eight levels (192 px at Real) above it.
const HILL: u8 = 14;

/// Flat open ground at `level` with a square block of `HILL` standing on
/// tiles `(x0..x1, y0..y1)`. 30x30 tiles, so the visible depth range of the
/// frame (about 17..37 rows of depth at this camera) is covered.
fn world() -> TileMap {
    let mut m = map::generate_with(5, 30, 30, Some(map::Biome::Temperate)).expect("map");
    for y in 0..m.h {
        for x in 0..m.w {
            m.with_tile_mut(x, y, |t| {
                t.kind = Kind::Grass;
                t.corner = [PLAIN; 4];
                t.prop = map::Prop::None;
                t.aux = 0;
            });
        }
    }
    for y in 8..16 {
        for x in 8..16 {
            m.with_tile_mut(x, y, |t| {
                t.kind = Kind::Grass;
                t.corner = [HILL; 4];
            });
        }
    }
    m
}

fn scene(map: TileMap, sky: u32) -> Scene {
    let cfg = SceneConfig {
        width: W,
        height: H,
        seed: 5,
        mode: SceneMode::Empty,
        cars: 0,
        peds: 0,
        buildings: 0,
        rain: false,
    };
    let mut s = Scene::from_map_with_sky(map, cfg, SKY);
    // B183: the haze is read through the band's own flat colour, so the band
    // must keep it (the far plain is not recoloured from the land here).
    s.set_far_plain_regrade(false);
    s.set_light([1.0, 1.0, 1.0], 0.0);
    // The band's bottom row is the haze's target colour: one flat colour here,
    // so every column fades to the same thing.
    let mut sky_fb = Framebuffer::new(W, s.sky_height());
    for p in sky_fb.px_mut() {
        *p = sky;
    }
    s.set_sky(sky_fb);
    s
}

fn frame(s: &Scene) -> Framebuffer {
    let mut fb = Framebuffer::new(W, H);
    s.composite(&mut fb);
    fb
}

/// Red channel, which is 255 in the magenta band and 0 in the green one.
fn red(fb: &Framebuffer, x: usize, y: usize) -> i32 {
    render::palette::r(fb.px()[y * W + x]) as i32
}

#[test]
fn a_tall_near_hill_is_not_hazed_like_the_far_rows() {
    render::worldscale::set(render::worldscale::WorldScale::Zoom);
    let hu = map::iso_consts::height_unit() as i32;

    let magenta = scene(world(), render::palette::rgb(255, 0, 0));
    let green = scene(world(), render::palette::rgb(0, 255, 0));
    let (fm, fg) = (frame(&magenta), frame(&green));

    // Pixel probes, from the camera the scene drew with.
    let at = |x: f32, y: f32, z: i32| {
        let (sx, sy) = magenta.camera().project(x, y, z);
        (sx as usize, sy as usize)
    };
    // The hill's flat top: tile (11, 12) at its own surface (depth 24, row 192).
    let (hx, hy) = at(11.5, 12.5, HILL as i32 * hu);
    // Flat ground at the *same depth* (x + y = 24), 8 levels lower: it stands
    // 192 rows further down the screen for being lower, not for being nearer.
    let (dx, dy) = at(17.5, 6.5, PLAIN as i32 * hu);
    // Flat ground at the *hill's own row*: the far rows the summit reaches into
    // (x + y = 18, eight levels lower, and clear of the block's face).
    let (fx, fy) = at(4.5, 13.5, PLAIN as i32 * hu);
    assert_eq!(hy, fy, "the far probe must sit on the hill's row");
    assert!(dy == hy + 192, "the same-depth probe is below the hill (dy {dy} hy {hy})");

    let d_hill = red(&fm, hx, hy) - red(&fg, hx, hy);
    let d_same = red(&fm, dx, dy) - red(&fg, dx, dy);
    let d_far = red(&fm, fx, fy) - red(&fg, fx, fy);
    eprintln!(
        "haze at hill top {d_hill}, at the same depth {d_same}, at the far rows of \
         its own row {d_far} (probes hill {hx},{hy}; same depth {dx},{dy}; far {fx},{fy})"
    );
    // (The sky is magenta above the land line in one frame and green in the
    // other; the land under the bands is identical, so every difference is haze.)
    assert!(d_far > 20, "the far rows are hazed at all (difference {d_far})");
    assert!(
        (d_hill as f32) < 0.35 * d_far as f32,
        "a tall near hill must not be hazed like the far rows at its own row: \
         hill {d_hill} vs far rows {d_far} (hill at {hx},{hy}; far at {fx},{fy})"
    );
    assert!(
        (d_hill - d_same).abs() as f32 <= 0.25 * d_far as f32,
        "the hill is hazed like the ground at its own depth: \
         hill {d_hill} vs same depth {d_same} (far rows {d_far})"
    );
}

/// B109d: on a clear day the land runs to the far ground with only a light veil
/// (the dissolve is a short strip at the very back, no wall of air); fog and rain
/// thicken it. Rows are read down the frame's middle column on flat ground.
#[test]
fn a_clear_day_keeps_the_back_third_and_fog_thickens_it() {
    render::worldscale::set(render::worldscale::WorldScale::Zoom);
    let column = |fog: f32, rain: f32| -> Vec<f32> {
        let mut s = scene(world(), render::palette::rgb(120, 130, 120));
        let mut wx = render::terrain::WeatherLook::default();
        wx.fog = fog;
        wx.rain = rain;
        s.set_weather(wx);
        let w = s.haze_amounts();
        (0..H).map(|y| w[y * W + W / 2 + 300]).collect()
    };
    let sky_h = {
        let s = scene(world(), 0);
        s.sky_height() as usize
    };
    let land = H - sky_h;
    let clear = column(0.0, 0.0);
    let foggy = column(1.0, 0.0);
    let rainy = column(0.0, 1.0);
    // The row (below the land line) where the haze first drops under 50 %.
    let clear_air = clear[sky_h..].iter().take_while(|&&a| a > 0.5).count();
    let foggy_air = foggy[sky_h..].iter().take_while(|&&a| a > 0.5).count();
    eprintln!("land {land} rows; air rows clear {clear_air}, fog {foggy_air}; at land/16 clear {} fog {} rain {}", clear[sky_h + land / 16], foggy[sky_h + land / 16], rainy[sky_h + land / 16]);
    assert!(clear[sky_h] > 0.9, "the last row of the world is the air colour");
    assert!(
        clear_air as f32 <= 0.12 * land as f32,
        "a clear day dissolves only in a short strip: {clear_air} of {land} rows are air"
    );
    // Light aerial perspective beyond the strip: some haze, never a wall.
    // B192: the haze band is a fixed share of the land (0.3175), so on this 640-row
    // frame it is ~200 rows deep; sample inside it (a sixteenth of the land, inside the band).
    let mid = clear[sky_h + land / 16];
    assert!(mid < 0.25, "a sixteenth of the way down a clear day is nearly clear ({mid})");
    assert!(foggy_air > clear_air + 10, "fog widens the dissolve ({foggy_air} vs {clear_air})");
    assert!(foggy[sky_h + land / 16] > mid + 0.1, "fog thickens the veil");
    assert!(rainy[sky_h + land / 16] > mid + 0.1, "rain thickens the veil");
}
