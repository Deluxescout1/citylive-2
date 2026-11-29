//! The scene: terrain and buildings in a cached static layer with a per-pixel
//! depth plane, life and weather composited on top.
//!
//! Layer model:
//! * `sky`     - gradient, built once (becomes time-of-day driven in M5)
//! * `static`  - terrain + buildings, 1-bit alpha over the sky, plus a `u16`
//!   painter key per pixel (P4). Rebuilt only for dirty rectangles.
//! * per frame - copy sky, blit static, draw actors (depth-tested), draw weather.
//!
//! Static items are painted in diagonal order (`x + y`). The same order is kept
//! in per-diagonal buckets, so a dirty flush only visits the diagonals that can
//! overlap the damaged rectangle and still paints back-to-front.

use std::time::Instant;

mod spec;
mod civ;
mod probe;
pub mod vehaudit;
pub use probe::Probe;
pub use spec::{BalloonNow, SideKind, SideNow};

use map::{Tile, TileMap, Viewport, generate, world_for_viewport};

use crate::actors::{DepthMode, Life, key_diagonal, static_key};
use crate::building::Building;
use crate::city::{CityObj, ObjKind, Stage};
use crate::framebuffer::{Framebuffer, Rect, TAG_BUILT, TAG_PROP};
use crate::horizon::Horizon;
use map::iso_consts::half_h;

use crate::iso::{Camera, level_px, tile_bounds};
use crate::light::{LightState, ShadowLut};
use crate::palette::{self, Color, TRANSPARENT, pal};
use crate::rain::Rain;
use crate::shadow::HeightField;
use crate::terrain;
use crate::testscene;

/// Empty land (D20) or land plus the test city.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SceneMode {
    /// The growth sim owns the map: terrain plus whatever it has built.
    Sim,
    /// Terrain only: what the real world starts as.
    Empty,
    /// Terrain with roads, buildings and actors, for looking at and measuring.
    #[default]
    Test,
}

#[derive(Clone, Copy, Debug)]
pub struct SceneConfig {
    pub width: usize,
    pub height: usize,
    pub seed: u64,
    pub mode: SceneMode,
    pub cars: usize,
    pub peds: usize,
    pub buildings: usize,
    pub rain: bool,
}

impl Default for SceneConfig {
    fn default() -> Self {
        Self {
            width: 960,
            height: 540,
            seed: 7,
            mode: SceneMode::Test,
            cars: crate::actors::DEFAULT_CARS,
            peds: crate::actors::DEFAULT_PEDS,
            buildings: 150,
            rain: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SceneStats {
    /// Cost of the last full static-layer rebuild.
    pub full_rebuild_ms: f64,
    /// B76 r2: the dearest slice of the last sliced rebuild, and how many
    /// frames it took (the wallpaper's no-hitch check).
    pub rebuild_worst_ms: f64,
    pub rebuild_slices: u32,
    /// Cost of the last dirty-rect flush.
    pub last_flush_ms: f64,
    pub last_flush_rects: usize,
    pub last_flush_area: i64,
    /// Items actually rasterised during the last flush (after culling).
    pub last_flush_draws: usize,
    /// Items the flush had to consider at all (candidate diagonals).
    pub last_flush_visited: usize,
    /// Tools (B269): the last `reflush_check`: flush calls, the longest and their sum in ms.
    pub reflush: (usize, f64, f64),
    /// Rectangles before merging (the flush merges overlapping ones).
    pub last_flush_rects_raw: usize,
    /// B249: windows whose room was repainted in the last interiors step.
    pub interior_repaints: usize,
    /// City objects drawn from a pre-rendered kit sprite in the last rebuild.
    pub kit_draws: usize,
    /// City objects drawn with the engine's own art in the last rebuild
    /// (construction sites, parks — and, if this is ever non-zero for a
    /// finished building, a mix of the two art systems, which is a bug).
    pub engine_draws: usize,
}

#[derive(Clone, Copy, Debug)]
enum Item {
    Tile(i32, i32),
    Building(usize),
    /// B46d: a landform sprite (index into `Scene::landforms`).
    Landform(usize, i32),
}

/// Bytes the scene's own layers need at a given framebuffer, and where they go.
/// B34: the budget is checked by a test and reported by the bench, so a new
/// full-frame buffer cannot creep in unnoticed.
#[derive(Clone, Copy, Debug, Default)]
pub struct LayerBytes {
    /// The static layer: colour (4 B) + the per-pixel painter key (2 B).
    pub static_b: usize,
    /// The sky, only as tall as the band (B34).
    pub sky_b: usize,
    /// The frame the caller composites into (kept by the presenter).
    pub frame_b: usize,
    /// B60: the cast-shadow plane and the one a bake is crossfading towards
    /// (one byte per pixel each). The height field is tiny: a tile is 8×8
    /// samples of two `f32`.
    pub shadow_b: usize,
}

impl LayerBytes {
    pub fn total(&self) -> usize {
        self.static_b + self.sky_b + self.frame_b + self.shadow_b
    }
}

/// The layer budget for a framebuffer (D61: ≤ 200 MB at the owner's union, B34:
/// ≤ 170 MB). `sky_frac` is the sky band (D43).
pub fn layer_bytes(w: usize, h: usize, sky_frac: f32) -> LayerBytes {
    let px = w * h;
    let band = sky_pixels(h, sky_frac);
    LayerBytes {
        static_b: px * 6,
        sky_b: w * band * 4,
        frame_b: px * 4,
        shadow_b: px * 2,
    }
}

/// Pixels of sky at the top of the frame (D43).
pub fn sky_pixels(height: usize, frac: f32) -> usize {
    ((height as f32 * frac.clamp(0.0, 0.4)).round() as usize).min(height.saturating_sub(64))
}

fn build_sky(w: usize, h: usize) -> Framebuffer {
    let mut fb = Framebuffer::new(w, h);
    let denom = (h.max(2) - 1) as f32;
    for y in 0..h {
        let t = (y as f32 / denom).powf(0.85);
        let c = palette::mix(pal::SKY_TOP, pal::SKY_HORIZON, t);
        fb.fill_rect(0, y as i32, w as i32, 1, c);
    }
    fb
}

/// Fill any pixel the terrain left transparent with the colour of the last
/// opaque pixel to its left (or the one above it at the start of a row).
///
/// A tile's top face and the riser beside it meet at exact pixel centres, and on
/// a slope the two can leave a 1-px diagonal line of sky through a hillside.
/// Rather than chase every case in the rasteriser, the layer is sealed here: a
/// pixel copies a neighbouring terrain colour, so the seam is invisible and the
/// colour is always one that belongs to the ground beside it.
fn seal_seams(fb: &mut Framebuffer, r: Rect, key: u16) {
    let r = r.intersect(&fb.bounds());
    if r.is_empty() {
        return;
    }
    let w = fb.w;
    for y in r.y0..r.y1 {
        let mut last: Option<Color> = None;
        // Seed from the pixel above the row, if it is ground.
        if y > 0 {
            let above = fb.px()[(y - 1) as usize * w + r.x0 as usize];
            if above != TRANSPARENT {
                last = Some(above);
            }
        }
        for x in r.x0..r.x1 {
            let i = y as usize * w + x as usize;
            let c = fb.px()[i];
            if c != TRANSPARENT {
                last = Some(c);
                continue;
            }
            if let Some(lc) = last {
                fb.px_mut()[i] = lc;
                if let Some(d) = fb.depth_mut() {
                    d[i] = key;
                }
            }
        }
    }
}

/// B46d: the landforms' bodies throw the shadows (the real massif is smoothed
/// away on the drawing map, the sprite is what the eye sees).
fn stamp_landforms(f: &mut HeightField, lfs: &[crate::landform::Landform]) {
    for lf in lfs {
        let r = lf.site.radius + 1.0;
        let (cx, cy) = (lf.site.cx, lf.site.cy);
        f.stamp_fn(cx - r, cy - r, cx + r, cy + r, &|x, y| lf.top_at(x, y));
    }
}

/// Does this plot draw an open surface a figure may stand on, rather than a
/// solid building? (B65: a park, a churchyard, a civic square.)
fn open_ground(kind: ObjKind) -> bool {
    matches!(
        kind,
        ObjKind::Park
            | ObjKind::Cemetery
            | ObjKind::Landmark(crate::city::LandmarkKind::Plaza)
    )
}

/// B100: one painted piece of a city object. A lot is painted as one piece
/// when a single painter diagonal orders it correctly, and as several vertical
/// slices when it does not: a long or non-square lot is nearer the viewer at
/// one end than at the other, so each screen column of it gets the diagonal of
/// the nearest ground it stands on (`city_slices`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CitySlice {
    /// Index into the scene's city objects.
    pub idx: u32,
    /// The screen columns this piece paints, `x0..x1` (open ends are
    /// `i32::MIN` / `i32::MAX`, so a sprite that overhangs its lot is whole).
    pub x0: i32,
    pub x1: i32,
    /// The painter diagonal of this piece (also its depth key for actors).
    pub d: i32,
    /// The first piece of its object: per-object work (pane bookkeeping)
    /// happens once, here.
    pub first: bool,
    /// An overhang piece: columns past the lot's own ground, where the sprite
    /// leans out over a neighbour. Painted before every real piece of the
    /// same diagonal, so it never covers a neighbour's own wall.
    pub ext: bool,
}

/// B100: the painter pieces of a lot, left to right on screen.
///
/// Screen column band `k` (`ox + 32k .. ox + 32k + 32`) lies over two ground
/// diagonals of cells, `x - y = k` and `x - y = k + 1`. The nearest ground of
/// the lot in that band is the cell with the largest `x + y` on either, and
/// that is the diagonal the band is painted at. Two lots with disjoint
/// footprints are then ordered correctly in **every** band they share, which
/// one key per lot (the far corner's) cannot do for lots of different shapes.
/// Neighbouring bands with the same diagonal merge, so a square lot is
/// typically one piece.
pub fn city_slices(cam: &Camera, o: &CityObj, idx: u32) -> Vec<CitySlice> {
    let whole = |d: i32| {
        vec![CitySlice { idx, x0: i32::MIN, x1: i32::MAX, d, first: true, ext: false }]
    };
    // A/B switch for the before/after numbers and crops (B100).
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let off = *OFF.get_or_init(|| std::env::var("CITYLIVE_NO_SLICES").is_ok());
    if off || o.w <= 0 || o.h <= 0 {
        return whole(o.diagonal());
    }
    let (x0, y0, x1, y1) = (o.x, o.y, o.x + o.w, o.y + o.h);
    // Nearest cell diagonal on each cell column u = x - y.
    let (umin, umax) = (x0 - (y1 - 1), (x1 - 1) - y0);
    let dmax = |u: i32| -> Option<i32> {
        let xm = (x1 - 1).min(y1 - 1 + u);
        (xm >= x0.max(y0 + u)).then(|| 2 * xm - u)
    };
    let mut out: Vec<CitySlice> = Vec::new();
    for k in (umin - 1)..=umax {
        let d = match (dmax(k), dmax(k + 1)) {
            (Some(a), Some(b)) => a.max(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => continue,
        };
        // B154: a column band is one half tile wide: 32 px at the old scale,
        // 64 at the real one (the 32 left the real-scale plots painted in
        // alternate bands, so a car park's far half was bare grass).
        let hw = map::iso_consts::half_w();
        let left = cam.ox + hw * k;
        match out.last_mut() {
            Some(last) if last.d == d => last.x1 = left + hw,
            _ => out.push(CitySlice { idx, x0: left, x1: left + hw, d, first: false, ext: false }),
        }
    }
    if out.is_empty() {
        return whole(o.diagonal());
    }
    if out.len() == 1 {
        return whole(out[0].d);
    }
    // The sprite may lean past the lot's diamond: those columns are painted
    // as separate overhang pieces (see `CitySlice::ext`).
    let (l, r) = (out[0].x0, out[out.len() - 1].x1);
    let (ld, rd) = (out[0].d, out[out.len() - 1].d);
    out[0].first = true;
    out.insert(0, CitySlice { idx, x0: i32::MIN, x1: l, d: ld, first: false, ext: true });
    out.push(CitySlice { idx, x0: r, x1: i32::MAX, d: rd, first: false, ext: true });
    out
}

/// B247: the window glow from which a venue roof's lights are painted (the kit
/// bake records them when `light.night > 0.3`).
const ROOF_LIGHTS_GLOW: f32 = 0.3;

/// Width of one screen-x band of the static index, in pixels.
const BAND: i32 = 64;
/// B76 r2: how many x bands of one painter diagonal a rebuild slice draws. A
/// whole diagonal of a dense downtown is 7 ms on its own; 24 bands (1 536 px)
/// keeps a slice inside the frame budget while drawing enough to amortise the
/// per-call setup.
const SLICE_BANDS: i32 = 12;

/// B303: how long the end-of-pass window repaint may hold one frame. Every wall
/// has just been drawn over its panes, so the field is painted again; at
/// 7040x1440 that is 38-47 ms in one frame (H269 r7), and 4 ms a frame keeps it
/// inside the same budget the diagonals get.
const WIN_SLICE_MS: f64 = 4.0;
/// B303: and how many panes one slice may walk, whatever the clock says. The
/// time budget is what a frame costs; this is the same bound in work, so a test
/// can count panes instead of trusting a machine's speed.
const WIN_SLICE_PANES: usize = 512;

/// How far the world is painted into the sky band before it dissolves into it
/// (B42). Tall enough for the tallest tree on the back row, so nothing is
/// visibly cut; the dissolve itself is `Scene::fade_horizon`.
pub const HORIZON_FADE_1X: i32 = 72;

/// D108: the fade band grows with the tile (a tree on the back row is 2x tall).
#[inline]
pub fn horizon_fade() -> i32 {
    HORIZON_FADE_1X * map::iso_consts::tile_k()
}

/// B105: is this static-layer pixel a lane or a pavement?
///
/// A lane is tagged [`crate::framebuffer::TAG_BUILT`] (it keeps its colour
/// instead of taking the land's distance haze) but it sits on an *odd* painter
/// key — a tile item — where a wall, a roof or a kit sprite sits on an even one.
/// That is the same test the shadow pass uses [`crate::shadow::bake_screen`].
/// The distinction matters above the land line: a road is *ground*, so the
/// highway that runs off the back of the map may not be painted into the sky
/// over the far ridges, and it dissolves into the air at the back of the map
/// with the land under it instead of ending in a cut.
#[inline]
fn is_lane_px(c: crate::palette::Color, depth: Option<&u16>) -> bool {
    crate::palette::alpha(c) == crate::framebuffer::TAG_BUILT
        && depth.is_some_and(|k| k & 1 == 1)
}

/// B90/B250: does this static-layer pixel stand up past the land line (kept
/// by the horizon mask), or is it ground that belongs to the world behind it?
///
/// A prop stands up. So does everything a building paints, on a building's
/// (even) painter key: its walls and roof (`TAG_BUILT`), its lit and open
/// panes (emissive, 0xFE), a construction frame's steel and work lights
/// (`TAG_SITE_STEEL`, `TAG_WORK_LIGHT`), and (B243 round 5) every other tag
/// but plain ground: its unlit night panes (alpha 0) and night floor. A lane
/// is `TAG_BUILT` on a tile's (odd) key and is ground (B105), as is anything
/// else on an odd key.
#[inline]
pub(crate) fn stands_up(c: crate::palette::Color, depth: Option<u16>) -> bool {
    use crate::framebuffer::{TAG_BUILT, TAG_PROP};
    let a = crate::palette::alpha(c);
    if a == TAG_PROP {
        return true;
    }
    let building_key = depth.is_some_and(|k| k != 0 && k & 1 == 0);
    match a {
        TAG_BUILT => !is_lane_px(c, depth.as_ref()),
        // Plain opaque ground.
        0xFF => false,
        // B243 round 5: every other tag a building paints stands up too, not
        // only its lit panes, steel and work lights: its unlit night panes
        // (alpha 0) and its night floor colour (the kit writes a tower's dark
        // faces as 0xFE). On a tile's odd key the same tags are ground (a
        // lamp's pool of light), as before.
        _ => building_key,
    }
}

/// B42b/B197/B250 r2: is this lot behind the horizon, so the static pass
/// skips it whole?
///
/// Something whose ground line is behind the horizon is not in the world any
/// more: it is skipped whole rather than cut (B42b). On a small screen the
/// ground right under the land line is dissolved into the air too, so a low lot
/// (a plaza, a market, a playground, a cottage) rooted there would float over
/// the sky; towers stay, they stand up out of the far land (B197; the product
/// view's land is over 1000 px and keeps the first rule only).
///
/// B250 r2: everything drawn *on* a lot per frame — the residents on its roof,
/// the lights of its roof venue — asks the same question, or a busy roof on a
/// building the static pass skipped (the owner's 11-20 Riocanyon: a roof garden's
/// deck, court and pool and a resident at the stair hut) hangs in the sky with
/// no building under it.
pub(crate) fn behind_horizon(cam: &crate::iso::Camera, o: &CityObj, land_y: i32, frame_h: usize) -> bool {
    let (_, foot) = cam.project(o.x as f32, (o.y + o.h) as f32, o.level as i32 * crate::iso::height_unit());
    let foot = foot as i32;
    if foot < land_y - 4 {
        return true;
    }
    frame_h.saturating_sub(land_y.max(0) as usize) < 1000
        && foot < tree_floor(land_y.max(0) as usize, frame_h)
        && o.wall_height() < 90
}

/// B90: how far above the land line the world is kept at all. A tower on the
/// back row, a crane or a landmark rises well past the horizon and must keep
/// its whole roof: it is drawn over the sky and the far land, never cut by the
/// land line. The tallest thing the city builds is a ~40-storey tower (400 px)
/// plus its roof furniture; bare ground up there is still masked away
/// ([`Scene::mask_above_land`]), only things that stand up are kept.
pub const HORIZON_ROOM: i32 = 460;
/// The cloud height the "has the sun moved its shadows?" probe uses, in px
/// (B57). Any cloud's offset scales with its own `lift`; one representative
/// height answers "did every shadow shift?".
const CLOUD_OFFSET_PROBE: f32 = 150.0;

/// B61f: how far a fresh shadow bake may differ from the plane on screen and
/// still be taken without a repaint, in levels (255 = full shadow). The mean is
/// over every fourth pixel of the frame, so it counts the whole picture, not
/// just the shadowed ground: at 0.6 a bake moves the average pixel by 0.24 % of
/// the darkening, which cannot be seen. `SNAP_DRIFT` caps what a long run of
/// such bakes may accumulate before one of them crossfades (and repaints) as it
/// always did.
const SNAP_MEAN: f32 = 0.6;
const SNAP_DRIFT: f32 = 2.0;

/// B184: a debug probe. While it is on (a tool sets it), every wall, roof or
/// kit-sprite pixel (`TAG_BUILT`, even key) that a ground tile or a landform
/// slice paints over with ground is recorded. Off, it costs one thread-local
/// read per tile.
pub mod cut_probe {
    use crate::framebuffer::{Framebuffer, Rect, TAG_BUILT, TAG_PROP};
    use std::cell::RefCell;

    /// One overpainted pixel: framebuffer index, the ground item (tile x,y, or
    /// `(-1 - landform, diagonal)`), the building pixel's key and the ground's key.
    #[derive(Clone, Copy, Debug)]
    pub struct Hit {
        /// Pixel in the layer it was painted in.
        pub x: i32,
        pub y: i32,
        pub tile: (i32, i32),
        pub built_key: u16,
        pub ground_key: u16,
        /// What painted over it: [`SRC_TILE`], [`SRC_LANDFORM`], [`SRC_FIXTURE`]
        /// (airfield, quay or jetty ground) or [`SRC_FIXTURE_BLOCK`] (terminal,
        /// hangar, container, crane: counted only over something nearer).
        pub src: u8,
    }

    pub const SRC_TILE: u8 = 0;
    pub const SRC_LANDFORM: u8 = 1;
    pub const SRC_FIXTURE: u8 = 2;
    pub const SRC_FIXTURE_BLOCK: u8 = 3;

    /// A wall, roof, chimney or kit-sprite pixel (B184 r2: lit panes, 0xFE, too).
    fn is_built(c: u32, k: u16) -> bool {
        k != 0 && k & 1 == 0 && matches!((c >> 24) as u8, TAG_BUILT | 0xFE)
    }

    thread_local! {
        static ON: RefCell<Option<Vec<Hit>>> = const { RefCell::new(None) };
    }

    thread_local! {
        static WATCH: std::cell::Cell<Option<(i32, i32, u32)>> = const { std::cell::Cell::new(None) };
    }

    /// Debug: report every draw that changes the layer pixel `(x, y)`.
    pub fn watch(p: Option<(i32, i32)>) {
        WATCH.with(|w| w.set(p.map(|(x, y)| (x, y, 0))));
    }

    pub(crate) fn watch_check(fb: &Framebuffer, what: &dyn Fn() -> String) {
        WATCH.with(|w| {
            if let Some((x, y, last)) = w.get() {
                if x >= 0 && y >= 0 && (x as usize) < fb.w && (y as usize) < fb.h {
                    let i = fb.index(x, y);
                    let c = fb.px()[i];
                    if c != last {
                        let k = fb.depth().map_or(0, |d| d[i]);
                        eprintln!("WATCH {x},{y}: {:08x} key {k} <- {}", c, what());
                        w.set(Some((x, y, c)));
                    }
                }
            }
        });
    }

    thread_local! {
        static FIXTURES_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Start recording (clears earlier hits).
    pub fn start() {
        FIXTURES_ONLY.with(|f| f.set(false));
        ON.with(|o| *o.borrow_mut() = Some(Vec::new()));
    }

    /// B184 r2: record only what the whole-surface fixtures paint over (cheap
    /// enough to run over every live repaint).
    pub fn start_fixtures() {
        start();
        FIXTURES_ONLY.with(|f| f.set(true));
    }

    pub(super) fn before_tile(fb: &Framebuffer, r: &Rect) -> Option<Vec<(u32, u16)>> {
        if FIXTURES_ONLY.with(|f| f.get()) {
            return None;
        }
        before(fb, r)
    }

    /// Stop and return what was recorded.
    pub fn take() -> Vec<Hit> {
        ON.with(|o| o.borrow_mut().take().unwrap_or_default())
    }

    pub(crate) fn before(fb: &Framebuffer, r: &Rect) -> Option<Vec<(u32, u16)>> {
        if !ON.with(|o| o.borrow().is_some()) {
            return None;
        }
        let d = fb.depth()?;
        let r = r.expanded(8).intersect(&fb.clip());
        let mut v = Vec::new();
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let i = fb.index(x, y);
                let k = d[i];
                if is_built(fb.px()[i], k) {
                    v.push((i as u32, k));
                }
            }
        }
        Some(v)
    }

    pub(super) fn after(fb: &Framebuffer, saved: Option<Vec<(u32, u16)>>, tile: (i32, i32), ground_key: u16) {
        let src = if tile.0 < 0 { SRC_LANDFORM } else { SRC_TILE };
        after_src(fb, saved, tile, ground_key, src, None);
    }

    /// Like [`after`], for a fixture piece. `old` is the colour of every saved
    /// pixel (a block counts a pixel it changed under a nearer key).
    pub(crate) fn after_src(
        fb: &Framebuffer,
        saved: Option<Vec<(u32, u16)>>,
        tile: (i32, i32),
        ground_key: u16,
        src: u8,
        old: Option<&[u32]>,
    ) {
        let Some(saved) = saved else { return };
        let Some(d) = fb.depth() else { return };
        let mut hits = Vec::new();
        for (n, (i, k)) in saved.into_iter().enumerate() {
            let c = fb.px()[i as usize];
            let a = (c >> 24) as u8;
            let k2 = d[i as usize];
            let changed = k2 != k || old.and_then(|o| o.get(n)).is_some_and(|&o| o != c);
            let hit = if src == SRC_FIXTURE_BLOCK {
                // A block covers what is behind it; only something nearer is cut.
                k > ground_key && changed
            } else if src == SRC_FIXTURE {
                // Fixture ground (its tag and key were whatever the bake left
                // before B184 r2): any change to a wall or roof is a cut.
                changed
            } else {
                !is_built(c, k2) && a != TAG_PROP
            };
            if hit {
                let (x, y) = ((i as usize % fb.w) as i32, (i as usize / fb.w) as i32);
                hits.push(Hit { x, y, tile, built_key: k, ground_key, src });
            }
        }
        if !hits.is_empty() {
            ON.with(|o| {
                if let Some(v) = o.borrow_mut().as_mut() {
                    v.extend(hits);
                }
            });
        }
    }
}

/// B136b: the retaining face under a raised open-ground lot's two near edges.
/// A park on a plot one level above its neighbours drew a flat lawn diamond
/// whose edge cut straight across the road (or the wall of the building below
/// it); the ground it stands on steps down there, and the step is a coursed
/// stone wall now, so the lawn reads as a terrace.
///
/// One quad per cell of the +x and the +y edge, each as deep as the ground
/// just outside that cell is below the lot (`map.surface_level_at`), so a park
/// on a slope steps down the hill instead of floating over it.
fn terrace_face(fb: &mut Framebuffer, map: &TileMap, cam: &Camera, o: &CityObj, look: &'static crate::biome::Ground) {
    if o.level == 0 {
        return;
    }
    let base = o.level as i32 * crate::iso::height_unit();
    let unit = crate::iso::height_unit() as f32;
    let (x1, y1) = ((o.x + o.w) as f32, (o.y + o.h) as f32);
    let stone = look.wall_stone[2];
    // `turn` is the face's own shade: the +y face looks away from the light.
    let face = |fb: &mut Framebuffer, a: (f32, f32), b: (f32, f32), lvl: f32, turn: f32| {
        let drop = (o.level as f32 - lvl) * unit;
        if drop < 5.0 {
            return;
        }
        let (bot_a, bot_b) = ((a.0, a.1 + drop), (b.0, b.1 + drop));
        let c = palette::shade(palette::jitter(stone, 0.5, 0.03), turn);
        fb.fill_poly(&[a, b, bot_b, bot_a], c);
        // Coursed stone: two or three joints down the face and a darker foot,
        // so the band reads as a built wall at 12 px, not a smudge.
        let courses = (drop / 5.0).round().clamp(1.0, 3.0) as i32;
        for k in 1..=courses {
            let t = k as f32 / (courses + 1) as f32;
            let pa = (a.0 + (bot_a.0 - a.0) * t, a.1 + (bot_a.1 - a.1) * t);
            let pb = (b.0 + (bot_b.0 - b.0) * t, b.1 + (bot_b.1 - b.1) * t);
            fb.line(pa, pb, palette::shade(c, 0.86));
        }
        // A pale coping along the top, and the shadow the lawn throws on it.
        fb.line(a, b, palette::shade(look.wall_stone[0], turn));
        fb.line((a.0, a.1 + 1.0), (b.0, b.1 + 1.0), palette::shade(c, 0.80));
    };
    for x in o.x..o.x + o.w {
        let lvl = map.surface_level_at(x as f32 + 0.5, y1 + 0.5);
        face(fb, cam.project(x as f32, y1, base), cam.project(x as f32 + 1.0, y1, base), lvl, 0.94);
    }
    for y in o.y..o.y + o.h {
        let lvl = map.surface_level_at(x1 + 0.5, y as f32 + 0.5);
        face(fb, cam.project(x1, y as f32, base), cam.project(x1, y as f32 + 1.0, base), lvl, 1.0);
    }
}

/// Draw every static item whose bounds touch `clip`, restricted to diagonals
/// `d0..=d1` and the x bands that `bx0..=bx1` covers.
///
/// Candidates come from the index out of order (one item can sit in several x
/// bands), so they are sorted by item index first: item order is the painter
/// order, and repainting out of order would change the result.
#[allow(clippy::too_many_arguments)]
fn draw_items(
    map: &TileMap,
    landforms: &[crate::landform::Landform],
    buildings: &[Building],
    cam: &Camera,
    items: &[Item],
    keys: &[u16],
    bounds: &[Rect],
    index: &[Vec<Vec<u32>>],
    city: &[CityObj],
    city_diag: &[Vec<CitySlice>],
    kit: &[KitSprite],
    holiday: &crate::holiday::HolidayLook,
    market: bool,
    dress: crate::spectacle::Dress,
    fest_host: Option<usize>,
    kit_draws: &mut usize,
    engine_draws: &mut usize,
    glow: f32,
    hour: f32,
    water: &terrain::WaterLook,
    weather: &terrain::WeatherLook,
    season: &terrain::SeasonLook,
    cleared: &terrain::Cleared,
    biome: &crate::biome::Pair,
    plots: &[u16],
    claims: &[u8],
    derived: &[Option<map::Prop>],
    driveways: &terrain::DrivewayLayer,
    fixtures: &crate::rail::Fixtures,
    street: &StreetKey,
    tech: &crate::tech::TechKey,
    civic: &crate::civic::CivicStatic,
    fb: &mut Framebuffer,
    d0: i32,
    d1: i32,
    bx0: i32,
    bx1: i32,
    land_y: i32,
) -> (usize, usize) {
    // B53: the gameday host (stadium, else the biggest park), by index into `city`.
    let host = gameday_host(city);
    let clip = fb.clip();
    let mut drawn = 0usize;
    let mut visited = 0usize;
    let mut cand: Vec<u32> = Vec::new();
    let mut built169_scratch: Vec<(u32, Color, u16)> = Vec::new();
    // Diagonal by diagonal: the ground of a diagonal, then the buildings that
    // stand on it. That keeps hillside plots behind the hill in front of them.
    for d in d0.max(0)..=d1 {
        cand.clear();
        if let Some(row) = index.get(d as usize) {
            for bx in bx0.max(0)..=bx1 {
                if let Some(cell) = row.get(bx as usize) {
                    cand.extend_from_slice(cell);
                }
            }
        }
        visited += cand.len();
        cand.sort_unstable();
        cand.dedup();
        for &i in &cand {
            let i = i as usize;
            if !bounds[i].expanded(ITEM_OVERHANG).intersects(&clip) {
                match items[i] {
                    Item::Tile(x, y) if tech_bounds(tech, x, y, &bounds[i]).is_some_and(|b| b.intersects(&clip)) => {}
                    _ => continue,
                }
            }
            fb.set_depth_key(keys[i]);
            // Ground takes the distance haze; anything standing on it does not
            // (B42b). `draw_tile` re-flags roads and props itself.
            fb.solid = 0;
            match items[i] {
                Item::Tile(x, y) => {
                    // B90: the layer reaches far above the land line so a tower
                    // keeps its roof, but bare ground, lanes and furniture up
                    // there are behind the horizon: only the old band of them
                    // is painted (it is masked and dissolved in the composite).
                    if bounds[i].y1 <= land_y - horizon_fade() {
                        continue;
                    }
                    // B169: ground never paints over a wall or roof drawn before it
                    // (a sprite leans past its lot): remember those pixels here.
                    let flat169 = {
                        let c = map.at(x, y).corner;
                        let flat = c[0] == c[1] && c[1] == c[2] && c[2] == c[3];
                        // B247: nor does a sloped tile that rises no higher
                        // than the ground behind it (the two tiles a building
                        // in front of the camera stands on): it cannot hide
                        // anything standing there, so a wall or roof that
                        // leans over it keeps its pixels, as over flat ground
                        // (tundra s3333 33,19: a 1141 px diagonal slice of a
                        // park building's wall). A slope that rises above the
                        // ground behind (a building in a pit) still covers it.
                        let top = |tx: i32, ty: i32| -> Option<u8> {
                            (tx >= 0 && ty >= 0 && tx < map.w && ty < map.h).then(|| map.at(tx, ty).corner.iter().copied().max().unwrap_or(0))
                        };
                        let own = c.iter().copied().max().unwrap_or(0);
                        let behind = match (top(x - 1, y), top(x, y - 1)) {
                            (Some(a), Some(b)) => Some(a.min(b)),
                            (a, b) => a.or(b),
                        };
                        flat || behind.is_some_and(|b| own <= b)
                    };
                    if flat169 {
                        // A tile paints a little past its diamond (edge lines, shade), so
                        // the diamond is widened by 3 px. Only the ground's own diamond: a tree or a pole standing on the
                        // tile reaches above it and keeps standing in front of a wall.
                        let c = map.at(x, y).corner.map(|c| c as f32);
                        // B247: and the same diamond two levels up: a lot's
                        // paving is laid at its pad's level, above the tile's
                        // own ground (alpine s222 72,76: a paved yard 10 px over
                        // its diamond cut the foot of the apartment beside it,
                        // 512 px). What the tile draws as a prop (a tree, a
                        // pole) still stands in front: `restore_built_unless_prop`.
                        let raised = tile_bounds(cam, x, y, c.map(|v| v + 2.0));
                        fb.save_built_into(&tile_bounds(cam, x, y, c).union(&raised).expanded(3), &mut built169_scratch);
                    } else {
                        built169_scratch.clear();
                    };
                    let probe184 = cut_probe::before_tile(fb, &bounds[i]);
                    terrain::draw_tile(
                        fb, cam, map, x, y, land_y, glow, water, weather, season, holiday, cleared,
                        biome, plots, claims, derived, driveways,
                    );
                    if !fixtures.is_empty() {
                        crate::rail::draw_fixture_tile(fb, cam, map, x, y, land_y, fixtures, glow);
                    }
                    // B41: the street furniture installed on this tile.
                    if let Some(&style) = street.paint.get(&(x, y)) {
                        // B153a round 3: unploughed lanes under deep snow bury
                        // the painted lines; ploughed lanes uncover them.
                        let buried = weather.snow_cover > 0.45 && cleared.at(x, y) < 0.25;
                        if !buried {
                            // B159: no centre line across a level crossing's rails.
                            if !fixtures.crossings.contains(&(x, y)) {
                                crate::street::draw_paint(fb, cam, map, x, y, style);
                            }
                            // B83: the mouth of a junction is where a stop bar and a
                            // zebra belong (a path crossing gets its own zebra).
                            crate::street::draw_mouth(fb, cam, map, x, y);
                        }
                    }
                    // B59: a highway lane is painted as one.
                    if map.at(x, y).aux & map::AUX_HIGHWAY != 0 {
                        crate::street::draw_highway(fb, cam, map, x, y);
                    } else if map.at(x, y).aux & map::AUX_RAMP != 0 {
                        crate::street::draw_ramp(fb, cam, map, x, y);
                    }
                    // B199: the street pass paints over the ballast where the
                    // roads cross the line — a junction's mouth, a highway
                    // lane painted as one, the crossing deck itself covered —
                    // so the bed goes back on top of whatever the street drew.
                    // Nothing to redo when no street surface was painted here.
                    let hw = map.at(x, y).aux & (map::AUX_HIGHWAY | map::AUX_RAMP) != 0;
                    if crate::rail::is_track_tile(fixtures, x, y)
                        && (map.at(x, y).kind.is_lane() || hw || street.paint.contains_key(&(x, y)))
                    {
                        crate::rail::redraw_track_tile(fb, cam, map, x, y, fixtures, glow);
                    }
                    fb.restore_built_unless_prop(&built169_scratch);
                    cut_probe::after(fb, probe184, (x, y), keys[i]);
                    cut_probe::watch_check(fb, &|| format!("tile {x},{y} key {}", keys[i]));
                    if street.lamps.contains(&(x, y)) {
                        // B49/D72: the head the technology crews fitted here.
                        // B52: a blackout puts the district's lamps out.
                        let lamp_glow = if civic.is_dark(x, y) { 0.0 } else { glow };
                        crate::street::draw_lamp(fb, cam, map, x, y, lamp_glow, tech.lamp_level(x, y));
                        // B123: the hydrant at the kerb beside one lamp in
                        // three (the fire crews run their supply hose from it).
                        if map::posts::hydrant(x, y) && !street.no_hydrants {
                            crate::street::draw_hydrant(fb, cam, map, x, y);
                        }
                    }
                    if let Some(&kind) = street.signs.get(&(x, y)) {
                        crate::street::draw_sign(fb, cam, map, x, y, kind);
                    }
                    // B49: the technology installed on this tile. The wires run
                    // to a neighbour that is already down, so a span is drawn
                    // once (the +x or +y pole only).
                    if tech.poles.contains(&(x, y)) {
                        crate::tech::draw_pole(fb, cam, map, x, y);
                        // B49b: the wires run to the next pole down the street
                        // (the crews set one every fourth tile), in +x and +y
                        // only, so each span is drawn once.
                        for (dx, dy) in [(1i32, 0i32), (0, 1)] {
                            let mut k = 1;
                            while k <= 6 {
                                let (nx, ny) = (x + dx * k, y + dy * k);
                                if !map.at(nx, ny).kind.is_lane() {
                                    break;
                                }
                                if tech.poles.contains(&(nx, ny)) {
                                    crate::tech::draw_wire(
                                        fb, cam, map, x, y, nx, ny, k,
                                        weather.glaze.max(0.55 * weather.rime),
                                    );
                                    break;
                                }
                                k += 1;
                            }
                        }
                    }
                    if tech.buried.contains(&(x, y)) {
                        crate::tech::draw_cabinet(fb, cam, map, x, y);
                    }
                    if tech.towers.contains(&(x, y)) {
                        crate::tech::draw_tower(fb, cam, map, x, y);
                    }
                    if tech.cells.contains(&(x, y)) {
                        crate::tech::draw_small_cell(fb, cam, map, x, y);
                    }
                    if tech.farm.contains(&(x, y)) {
                        crate::tech::draw_farm(fb, cam, map, x, y);
                    }
                    if tech.turbines.contains(&(x, y)) {
                        // B49b: the mast and nacelle are static; the rotor turns
                        // every frame (see `draw_turbine_rotor`).
                        crate::tech::draw_turbine_mast(fb, cam, map, x, y);
                    }
                    if tech.chargers.contains(&(x, y)) {
                        crate::tech::draw_charger(fb, cam, map, x, y);
                    }
                }
                Item::Building(b) => {
                    fb.solid = TAG_BUILT;
                    buildings[b].draw_with_snow(fb, cam, weather.roof_cover());
                }
                Item::Landform(l, d) => {
                    // B46d: rock is ground: it takes the distance haze. One
                    // slice per painter diagonal, so a house in front of a flank
                    // still stands in front of it.
                    let probe184 = cut_probe::before_tile(fb, &bounds[i]);
                    landforms[l].blit_slice(fb, cam, d, land_y);
                    cut_probe::after(fb, probe184, (-1 - l as i32, d), keys[i]);
                }
            }
            fb.solid = 0;
            drawn += 1;
        }
        if let Some(list) = city_diag.get(d as usize) {
            for &sl in list {
                let c = sl.idx as usize;
                let o = &city[c];
                let ob = obj_draw_bounds(cam, o, kit);
                let piece = Rect::new(ob.x0.max(sl.x0), ob.y0, ob.x1.min(sl.x1), ob.y1);
                if piece.is_empty() || !clip.intersects(&piece) {
                    continue;
                }

                // B42b/B197: a lot rooted behind the horizon is not drawn
                // (`behind_horizon`, the rule its roof's people and lights
                // follow too).
                if behind_horizon(cam, o, land_y, fb.h) {
                    continue;
                }
                // B100: a sliced lot paints only its own screen columns here.
                fb.set_clip(Rect::new(clip.x0.max(sl.x0), clip.y0, clip.x1.min(sl.x1), clip.y1));
                // Same painter key as the ground: the depth mask hides actors
                // behind the house, and the house behind a hill.
                fb.set_depth_key(static_key(d, true));
                // Engine art keys itself: tell it this piece's diagonal, and
                // let only one piece record windows (B100). B269: the first one *drawn*: a repaint
                // of part of a tower may draw only its later pieces, and left their panes raw
                // glass that no light plan reached.
                fb.set_slice_diag(Some(d));
                let rec = fb.record_windows;
                fb.record_windows = rec && fb.first_seen(sl.idx);
                // A building is solid: the horizon haze leaves it alone, and it
                // is hidden once it is past the horizon (B42b).
                fb.solid = TAG_BUILT;
                {
                    // `SNOW_LOT=x,y`: is this lot drawn by the pass, and with what
                    // snow? (B76 r3, a debug lever for a roof that stays bare.)
                    static WATCH: std::sync::OnceLock<Option<(i32, i32)>> = std::sync::OnceLock::new();
                    let watch = *WATCH.get_or_init(|| {
                        std::env::var("SNOW_LOT").ok().and_then(|v| {
                            let p: Vec<i32> = v.split(',').filter_map(|s| s.parse().ok()).collect();
                            (p.len() == 2).then(|| (p[0], p[1]))
                        })
                    });
                    if watch == Some((o.x, o.y)) {
                        eprintln!(
                            "lot drawn at {},{}+{}x{} kit {} snow {:.2} d{}",
                            o.x, o.y, o.w, o.h, o.kit, weather.roof_cover(), d
                        );
                    }
                }
                let blitted = if o.kit != 0 {
                    if let Some(k) = kit.get(o.kit as usize - 1) {
                        let base = o.level as i32 * crate::iso::height_unit();
                        // B60: no painted ground shadow here — the light casts
                        // the real one from the height field on every bake.
                        let (sx, sy) = cam.project(o.x as f32, o.y as f32, base);
                        // B76: snow lies on the surfaces the builder tagged —
                        // a heated roof (a factory, a block with a plant room)
                        // thaws first (r3).
                        fb.blit_sprite_flat_snow(
                            k,
                            sx as i32 - k.ox,
                            sy as i32 - k.oy,
                            weather.roof_cover(),
                            crate::snow::heat_of(o),
                        );
                        // B78 (D84): the years on this building go on top of it:
                        // grime, moss, spray tags and murals, boards, shutters,
                        // scaffolding. Static art, so nothing per frame.
                        crate::wear::over(fb, o, k, sx as i32 - k.ox, sy as i32 - k.oy);
                        // B72: the sprite's window panes are switchable lights.
                        if !k.panes.is_empty() {
                            fb.push_kit_panes(
                                crate::windows::obj_key(o.x, o.y),
                                &k.panes,
                                sx as i32 - k.ox,
                                sy as i32 - k.oy,
                                o.kit as u32 - 1,
                                &city_slices(cam, o, sl.idx)
                                    .iter()
                                    .map(|s| (s.x0, s.x1, static_key(s.d, true)))
                                    .collect::<Vec<_>>(),
                            );
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !blitted {
                    // B136b: a park (or a square, a churchyard) one level above
                    // its neighbours used to end in a bare lawn edge that cut
                    // across the street or the building below it. Its near edges
                    // are a retaining wall now, so the raised lawn reads as a
                    // terrace held up by stone.
                    if open_ground(o.kind) {
                        terrace_face(fb, map, cam, o, biome.at(map, o.x, o.y));
                    }
                    // D66: the plot's own ground (park lawn, pond, yard) wears
                    // the world's land.
                    o.draw_in_land(fb, cam, glow, hour, weather.roof_cover(), season, biome.at(map, o.x, o.y));
                    if sl.first {
                        *engine_draws += 1;
                    }
                } else if sl.first {
                    *kit_draws += 1;
                }
                // B76: the season on the built city — snow on a kit roof,
                // flowers on a spring windowsill, a summer café on the pavement.
                crate::seasons::building(fb, cam, o, season, hour, holiday);
                cut_probe::watch_check(fb, &|| format!("obj {:?} {},{} {}x{} slice d{} ext {} x {}..{}", o.kind, o.x, o.y, o.w, o.h, d, sl.ext, sl.x0, sl.x1));
                // B49: rooftop solar, fitted by a crew roof by roof. Drawn on
                // the roof of the lot whose anchor tile the sim marked, so it
                // appears the moment the crew reaches it and never floats off a
                // building that has moved.
                if let Some(&style) = tech.solar.get(&(o.x, o.y)) {
                    // B105 item 7: the array's layout comes from the building
                    // itself, so no two roofs get the same panels.
                    let variant = ((o.seed >> 3) ^ (o.x as u32).wrapping_mul(7) ^ (o.y as u32).wrapping_mul(13)) as u8;
                    // A kit building knows its own roof (the array is fitted to
                    // the sprite); the engine's art reports its wall height.
                    match kit.get(o.kit as usize - 1) {
                        Some(k2) if blitted => {
                            let base = o.level as i32 * crate::iso::height_unit();
                            let (sxp, syp) = cam.project(o.x as f32, o.y as f32, base);
                            crate::tech::draw_solar_on_sprite(
                                fb,
                                k2,
                                sxp as i32,
                                syp as i32,
                                style,
                                variant,
                            );
                        }
                        _ => {
                            let top_px =
                                o.wall_height() + if o.kind.is_massing() { 3 } else { 7 };
                            crate::tech::draw_solar_roof(fb, cam, o, style, variant, top_px);
                        }
                    }
                }
                // B52: the government district's flags, lamps and pillar box.
                crate::civic::civic_dressing(fb, cam, o, glow);
                // B36: the holiday dressing goes on top of either art system.
                if holiday.is_decorated() {
                    use crate::city::{LandmarkKind, ObjKind};
                    match o.kind {
                        ObjKind::Landmark(LandmarkKind::Plaza) => {
                            // The city's tree, in the middle of the square.
                            let base = o.level as i32 * crate::iso::height_unit();
                            let (cx, cy) = (
                                o.x as f32 + o.w as f32 * 0.5,
                                o.y as f32 + o.h as f32 * 0.5,
                            );
                            crate::holiday::plaza_tree(fb, cam, cx, cy, o.level, holiday);
                            // Weekend market stalls round the fountain (B36).
                            if market {
                                for i in 0..6 {
                                    let a = i as f32 / 6.0 * std::f32::consts::TAU + 0.4;
                                    crate::holiday::market_stall(
                                        fb,
                                        cam,
                                        cx + a.cos() * 1.6,
                                        cy + a.sin() * 1.6,
                                        o.level,
                                        i as u8,
                                    );
                                }
                            }
                            let _ = base;
                        }
                        ObjKind::Landmark(LandmarkKind::Stadium) => {
                            crate::holiday::stadium_lights(
                                fb,
                                cam,
                                o.x,
                                o.y,
                                o.w,
                                o.h,
                                o.level,
                                glow,
                            );
                            // B53: the crowd at the stadium lot, and the banner.
                            tailgate_row(fb, cam, o, holiday);
                            crate::holiday::banner_sign(
                                fb,
                                cam,
                                o.x as f32 + o.w as f32 * 0.5,
                                o.y as f32 + o.h as f32 * 0.5,
                                o.level,
                                holiday,
                            );
                        }
                        // B53: no stadium in the city: the biggest park is the
                        // gameday host (tailgaters and the banner).
                        ObjKind::Park if host == Some(c as usize) => {
                            tailgate_row(fb, cam, o, holiday);
                            crate::holiday::banner_sign(
                                fb,
                                cam,
                                o.x as f32 + o.w as f32 * 0.5,
                                o.y as f32 + o.h as f32 * 0.5,
                                o.level,
                                holiday,
                            );
                        }
                        ObjKind::House
                        | ObjKind::Store
                        | ObjKind::Shop
                        | ObjKind::Townhouse
                        | ObjKind::Church
                        | ObjKind::Hall => {
                            crate::holiday::house_prop(
                                fb, cam, o.x, o.y, o.w, o.h, o.level, o.front, holiday, o.wall_height(),
                            );
                        }
                        _ => {}
                    }
                }
                // B62: the square dressed for a festival or the night market, and
                // the gameday bunting across it.
                if fest_host == Some(c as usize) {
                    let sq = crate::spectacle::Square {
                        x: o.x as f32 + 0.13,
                        y: o.y as f32 + 0.13,
                        w: o.w as f32 - 0.26,
                        h: o.h as f32 - 0.26,
                        level: o.level,
                    };
                    if dress.any() {
                        crate::spectacle::festival_static(fb, cam, &sq, dress);
                    } else if civic.rally {
                        // B52: the rally and election night.
                        crate::civic::rally_static(fb, cam, &sq, civic.slates);
                    } else if holiday.holiday.is_bills() {
                        crate::spectacle::gameday_static(fb, cam, &sq);
                    } else if holiday.holiday.has_banner() {
                        // A personal date: bunting, a banner and balloons in its colours.
                        crate::spectacle::banner_dress(fb, cam, &sq, [holiday.bulb(0), holiday.bulb(1)], true);
                    }
                }
                fb.set_clip(clip);
                fb.set_slice_diag(None);
                fb.record_windows = rec;
                drawn += 1;
            }
        }
    }
    (drawn, visited)
}

/// B71: a pitched roof as the builder drew it (exact, in tiles from the plot's
/// origin and pixels above the ground), so the shadow field casts from the real
/// eave and ridge instead of a guess. `form`: 1 gable (ridge along x), 2 hip,
/// 3 mansard (hip that reaches its ridge 0.22 tiles in from the wall).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoofInfo {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub eave: f32,
    pub ridge: f32,
    pub form: u8,
}

/// B136b: a lot's fence, wall or hedge as the builder drew it: its rectangle in
/// tiles from the plot's origin (the same terms as [`RoofInfo`]), how tall it
/// stands in pixels, and how much of the light it stops (`1.0` a wall or a
/// hedge, about `0.45` an open picket or rail fence). The shadow bake lays these
/// on the shadow plane the way it lays the field hedges, so a lot's own fence
/// throws the light of the hour and the moon like every other fence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FenceRun {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub h: f32,
    pub solid: f32,
}

/// B195: a flat roof deck people can stand on, as the builder drew it: the/// deck's rectangle in tiles from the plot's origin and its height in pixels
/// above the plot's ground (the same terms as [`RoofInfo`]), and the rooftop
/// venue the kit furnished it as (`map::rooftop::pack`, 0 = none).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Deck {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub z: f32,
    pub venue: u16,
    /// Screen pixels per pixel of the kit's own heights (its height stretch):
    /// something `n` px above the deck in the kit's terms stands `n * hs` up.
    pub hs: f32,
}

/// B72: a window pane on a kit sprite: the glass pixels it owns, in the
/// sprite's own coordinates, and whether it burns warm or cool.
#[derive(Clone, Debug, Default)]
pub struct KitSpritePane {
    pub px: Vec<(i16, i16)>,
    /// Warm tungsten or cool LED.
    pub warm: bool,
    /// B240: sealed glazing (a curtain wall's cell): it lights at night but has
    /// no sash, so it never opens.
    pub sealed: bool,
    /// B240: the storey this window is on, and the building's storey count (1 =
    /// the painter did not say), so a floor shares its light slots.
    pub floor: u8,
    pub floors: u8,
}

/// B109: a kit sprite's pixels, stored as one byte per pixel into a per-sprite
/// palette (index 0 is transparent). A day-120 city's art went from 4 bytes a
/// pixel to a little over 1, which is what lets the 2x world (4x the pixels)
/// fit the process memory budget. A sprite with more than 255 distinct colours
/// has its low colour bits dropped until it fits (alpha tags are kept exactly).
#[derive(Clone, Debug, Default)]
pub struct KitPixels {
    pal: Vec<Color>,
    idx: Vec<u8>,
}

impl KitPixels {
    pub fn from_colors(px: &[Color]) -> Self {
        for drop in 0..8u32 {
            // B161: the low `drop` bits of *each channel*. It used to shift the
            // packed 24-bit value, which only ever thinned the blue channel: a
            // sprite with more than 255 colours (most of them, at the product
            // view's art) never fitted, and fell through to an all-clear
            // sprite, so the building was not drawn at all.
            let ch = (0xFFu32 << drop) & 0xFF;
            let mask: u32 = 0xFF00_0000 | ch << 16 | ch << 8 | ch;
            let mut pal: Vec<Color> = vec![0];
            let mut map = std::collections::HashMap::<Color, u8>::new();
            let mut idx = Vec::with_capacity(px.len());
            let mut ok = true;
            for &c in px {
                if c == 0 {
                    idx.push(0);
                    continue;
                }
                let q = c & mask | (c & 0xFF00_0000);
                let i = match map.get(&q) {
                    Some(&i) => i,
                    None => {
                        if pal.len() >= 256 {
                            ok = false;
                            break;
                        }
                        let i = pal.len() as u8;
                        pal.push(q);
                        map.insert(q, i);
                        i
                    }
                };
                idx.push(i);
            }
            if ok {
                pal.shrink_to_fit();
                return Self { pal, idx };
            }
        }
        // Unreachable in practice (8 dropped bits is one colour per alpha tag).
        Self { pal: vec![0], idx: vec![0; px.len()] }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.idx.len()
    }

    pub fn is_empty(&self) -> bool {
        self.idx.is_empty()
    }

    /// The bytes held.
    pub fn bytes(&self) -> usize {
        self.idx.len() + self.pal.len() * 4
    }

    pub fn iter(&self) -> impl Iterator<Item = Color> + '_ {
        self.idx.iter().map(|&i| self.pal[i as usize])
    }

    pub fn to_vec(&self) -> Vec<Color> {
        self.iter().collect()
    }
}

impl std::ops::Index<usize> for KitPixels {
    type Output = Color;
    #[inline]
    fn index(&self, i: usize) -> &Color {
        &self.pal[self.idx[i] as usize]
    }
}

/// A pre-rendered building from the buildkit catalogue (B33). The renderer never
/// depends on `buildkit`; the caller hands the pixels over in this shape.
#[derive(Clone, Debug, Default)]
pub struct KitSprite {
    pub w: usize,
    pub h: usize,
    /// Anchor: the sprite pixel that sits on the footprint's tile origin.
    pub ox: i32,
    pub oy: i32,
    /// B84: the pixels are **shared** with the builder's cache, not copied into
    /// the scene (`sprites_from` used to clone every one). One copy of the
    /// city's art in RAM instead of two: 83.6 + 83.4 MB on the day-60 bench
    /// world, 1.4 + 1.4 MB on the desktop-like fixture.
    pub px: std::sync::Arc<KitPixels>,
    /// B68: the tallest drawn pixel's true height above the ground (the
    /// builder's own depth plane), which the shadow field casts from. The
    /// anchor offset `oy` is not a height: it also holds the footprint's
    /// screen depth.
    pub top: u16,
    /// B68: where the walls stand, in tiles from the plot's origin corner:
    /// `[x0, y0, x1, y1]`. A kit building does not fill its plot (a 2x2 lot
    /// holds a ~1.15 x 1.05 house in its top corner), and the shadow has to
    /// start at the wall, not at the middle of the lot.
    pub foot: [f32; 4],
    /// B71: the builder's own roof (None for a flat roof or an unknown form).
    pub roof: Option<RoofInfo>,
    /// B195: the rooftop deck the kit furnished (a venue's), if any.
    pub deck: Option<Deck>,
    /// B195 r2: the venue's lights, switched with its session: sprite pixel
    /// (cropped coordinates) and lit colour. Painted per frame by the scene
    /// over a roof in use; the sprite itself is drawn with them off.
    pub lights: Vec<(i16, i16, Color)>,
    /// B72: the window panes whose light the sim switches. The sprite bakes
    /// them dark; the scene paints the lit ones.
    pub panes: Vec<KitSpritePane>,
    /// B76 r3: what surface each pixel is (`crate::snow`'s tags), two pixels
    /// to a byte. The builder stamps it while it draws, so snow lands on the
    /// roof plane it was drawn on rather than on the top rows of the sprite.
    /// Empty only for a sprite built outside the kit.
    pub surf: Vec<u8>,
    /// B136b: the lot's own fence, wall or hedge, in tiles from the plot's
    /// origin (see [`FenceRun`]). Empty when the kit drew none.
    pub fences: Vec<FenceRun>,
    /// B268 (H258 06): the wall height (px above the lot's ground) that the
    /// *ground-floor footprint's* two camera-facing faces (+x, +y) actually
    /// carry. On a setback tower the ground facade stops at the first setback;
    /// signs anchored past it hang in the air. 0 = unknown (fall back to `top`).
    pub face_top: [u16; 2],
}

impl KitSprite {
    /// B76 r3: the surface tag of a pixel in the sprite's own coordinates.
    #[inline]
    pub fn surf_at(&self, sx: usize, sy: usize) -> u8 {
        if sx >= self.w || sy >= self.h {
            return crate::snow::NONE;
        }
        crate::snow::get(&self.surf, sy * self.w + sx)
    }

    /// Read the wall footprint off the sprite's silhouette: the near corner
    /// `(x1, y1)` is where the walls' two base lines meet, and the left/right
    /// extremes are the west `(x0, y1)` and east `(x1, y0)` corners (screen
    /// u = (x-y)*32, v = (x+y)*16 from the anchor).
    ///
    /// B309: the base lines are read from the lowest pixel of every column.
    /// Along the right-hand base `2v + u` is constant, along the left-hand one
    /// `2v - u`; each is taken as the lowest such line that runs along many
    /// columns. The old reading took the sprite's single lowest row as the
    /// corner, so a shop's sign board standing in front of the corner (a few
    /// columns, a few pixels lower) moved the walls a tenth of a tile sideways:
    /// out of the lot and into the neighbour's (the gate's 40-day `outside-lot`
    /// and `overlap` faults), and the shadow and night spill with them.
    pub fn footprint_of(px: &[Color], w: usize, h: usize, ox: i32, oy: i32) -> [f32; 4] {
        let (mut umin, mut umax) = (i32::MAX, i32::MIN);
        let (mut bot, mut sum, mut n) = (-1i32, 0i64, 0i64);
        // the lowest drawn row of each column (-1: an empty column)
        let mut low = vec![-1i32; w];
        for j in 0..h {
            for i in 0..w {
                if px[j * w + i] == TRANSPARENT {
                    continue;
                }
                low[i] = j as i32;
                let u = i as i32 - ox;
                umin = umin.min(u);
                umax = umax.max(u);
                if j as i32 > bot {
                    bot = j as i32;
                    sum = 0;
                    n = 0;
                }
                if j as i32 == bot {
                    sum += u as i64;
                    n += 1;
                }
            }
        }
        if n == 0 {
            return [0.0; 4];
        }
        // the old corner: the middle of the lowest row
        let (mut v, mut u) = ((bot - oy) as f32, sum as f32 / n as f32);
        if let Some((uc, vc)) = Self::base_corner(&low, ox, oy) {
            (u, v) = (uc, vc);
        }
        let (v, u) = (v / 16.0, u / 32.0);
        let (x1, y1) = ((v + u) * 0.5, (v - u) * 0.5);
        let x0 = umin as f32 / 32.0 + y1;
        let y0 = x1 - umax as f32 / 32.0;
        [x0.max(0.0), y0.max(0.0), x1.max(x0 + 0.3), y1.max(y0 + 0.3)]
    }

    /// B309: the near corner (u, v in pixels from the anchor) where the two
    /// base lines of the walls meet, or `None` when either line is too short
    /// to trust (then the caller keeps the lowest row).
    fn base_corner(low: &[i32], ox: i32, oy: i32) -> Option<(f32, f32)> {
        let cols: Vec<(i32, i32)> = low.iter().enumerate().filter(|&(_, &j)| j >= 0).map(|(i, &j)| (i as i32 - ox, j - oy)).collect();
        // a base line must run along this many columns (a 1x1 lot's side is 32)
        let need = ((cols.len() / 8).max(8)) as usize;
        // the lowest line `2v + s*u = k` that `need` columns lie on (within a
        // pixel's stair step), and the mean k of those columns
        let line = |s: i32| -> Option<f32> {
            let mut ks: Vec<i32> = cols.iter().map(|&(u, v)| 2 * v + s * u).collect();
            ks.sort_unstable();
            for &k in ks.iter().rev() {
                let on = &ks[ks.partition_point(|&q| q < k - 1)..ks.partition_point(|&q| q <= k + 1)];
                if on.len() >= need {
                    return Some(on.iter().sum::<i32>() as f32 / on.len() as f32);
                }
            }
            None
        };
        let a = line(1)?; // right-hand base: 2v + u
        let b = line(-1)?; // left-hand base: 2v - u
        Some(((a - b) * 0.5, (a + b) * 0.25))
    }
}

/// B100: how far a sprite reaches past the ground of its own `lw` x `lh` lot,
/// in pixels: the worst of the left and right overshoot of the lot diamond's
/// width and how far below its two front edges any pixel is drawn. `0` means
/// the sprite stands inside its lot; the anchor `(ox, oy)` is the lot's
/// origin corner. `opaque(i)` says whether sprite pixel `i` (row-major) is
/// drawn.
pub fn lot_overhang(
    w: usize,
    h: usize,
    ox: i32,
    oy: i32,
    lw: i32,
    lh: i32,
    opaque: impl Fn(usize) -> bool,
) -> i32 {
    // D108/B109: a tile is 128 px wide at the real scale.
    let k = crate::worldscale::tile_k() as i32;
    let (ul, ub, ur) = (-lh * 32 * k, (lw - lh) * 32 * k, lw * 32 * k);
    let (vl, vb) = (lh * 16 * k, (lw + lh) * 16 * k);
    let mut worst = 0;
    for j in 0..h {
        let v = j as i32 - oy;
        for i in 0..w {
            if !opaque(j * w + i) {
                continue;
            }
            let u = i as i32 - ox;
            let mut over = (ul - u).max(u - ur + 1);
            let edge = if u <= ub { vl + (u - ul) / 2 } else { vb - (u - ub) / 2 };
            over = over.max(v - edge);
            worst = worst.max(over);
        }
    }
    worst.max(0)
}

/// Screen bounds of a city object (its plot plus the height of the building).
fn obj_bounds(cam: &Camera, o: &CityObj) -> Rect {
    let base = o.level as i32 * crate::iso::height_unit();
    let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (x, y) in [
        (o.x as f32, o.y as f32),
        ((o.x + o.w) as f32, o.y as f32),
        ((o.x + o.w) as f32, (o.y + o.h) as f32),
        (o.x as f32, (o.y + o.h) as f32),
    ] {
        for z in [base, base + 48.max(o.wall_height() + 34)] {
            let p = cam.project(x, y, z);
            r.x0 = r.x0.min(p.0.floor() as i32);
            r.y0 = r.y0.min(p.1.floor() as i32);
            r.x1 = r.x1.max(p.0.ceil() as i32);
            r.y1 = r.y1.max(p.1.ceil() as i32);
        }
    }
    r.expanded(2)
}

/// B184: the screen area a city object really paints. [`obj_bounds`] is the lot's
/// box up to its engine wall height; a kit sprite (the product view draws buildings
/// at the person's ratio) is taller and wider than that box, so the sprite's own
/// rect is added. Every "does this object touch the rect being repainted?" test
/// must use this: a repaint of the field behind a tower that only reached the box
/// skipped the tower and painted the field over its top half (the owner, 2026-11-18).
/// A few px of slack cover what is painted on the sprite's edge (rooftop solar,
/// the season's dressing).
fn obj_draw_bounds(cam: &Camera, o: &CityObj, kit: &[KitSprite]) -> Rect {
    let r = obj_bounds(cam, o);
    if b184_off() {
        return r;
    }
    // The street dressing (`seasons::building`: café tables and parasols half a
    // tile out on the pavement, holiday lights) stands within a tile of the lot.
    let r = r.union(&dressing_ring(cam, o));
    match kit_rect(cam, o, kit) {
        Some(k) => r.union(&k.expanded(4)),
        None => r,
    }
}

/// B184: the lot grown by one tile on every side, from its ground up to a
/// parasol's height (16 px), on screen.
fn dressing_ring(cam: &Camera, o: &CityObj) -> Rect {
    const PARASOL: i32 = 16;
    let base = o.level as i32 * crate::iso::height_unit();
    let (x0, y0, x1, y1) = ((o.x - 1) as f32, (o.y - 1) as f32, (o.x + o.w + 1) as f32, (o.y + o.h + 1) as f32);
    let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
        for z in [base, base + PARASOL] {
            let p = cam.project(x, y, z);
            r.x0 = r.x0.min(p.0.floor() as i32);
            r.y0 = r.y0.min(p.1.floor() as i32);
            r.x1 = r.x1.max(p.0.ceil() as i32);
            r.y1 = r.y1.max(p.1.ceil() as i32);
        }
    }
    r.expanded(2)
}

static B184_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// B184 A/B lever for the before/after sweep (tools only): `true` puts back the
/// old repaint bounds and the old flush (no whole-surface fixtures). Takes effect
/// for scenes built after the call.
pub fn set_b184_off(off: bool) {
    B184_OFF.store(off, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn b184_off() -> bool {
    B184_OFF.load(std::sync::atomic::Ordering::Relaxed)
}

/// B184: where a kit object's sprite is blitted (the same projection as `draw_items`).
fn kit_rect(cam: &Camera, o: &CityObj, kit: &[KitSprite]) -> Option<Rect> {
    if o.kit == 0 {
        return None;
    }
    let k = kit.get(o.kit as usize - 1)?;
    let base = o.level as i32 * crate::iso::height_unit();
    let (sx, sy) = cam.project(o.x as f32, o.y as f32, base);
    let (x0, y0) = (sx as i32 - k.ox, sy as i32 - k.oy);
    Some(Rect::new(x0, y0, x0 + k.w as i32, y0 + k.h as i32))
}

/// B58c: the airfield and the harbour quay are drawn as whole surfaces after
/// every tile (per-tile drawing left seams), then the jetties, the containers on
/// the quay and the port's cranes. B184: the full bake and the dirty-rect flush
/// both call this, so a repaint keeps them.
fn draw_whole_fixtures(
    layer: &mut Framebuffer,
    cam: &Camera,
    map: &TileMap,
    fixtures: &crate::rail::Fixtures,
    glow: f32,
    land_y: i32,
) {
    // B260 (the owner's "random thing in the sky", 11-20 and again 11-23): a port's
    // container stacks and cranes on the far bank, behind the land line, were
    // drawn as built things over the sky band with no ground under them (the
    // horizon mask keeps `TAG_BUILT` on a building key). The lots there are
    // skipped whole (`behind_horizon`, B42b/B250 r2); a fixture now asks the
    // same question: is the front of its ground behind the land line?
    let behind = |tiles: &mut dyn Iterator<Item = (i32, i32)>| -> bool {
        let mut foot = i32::MIN;
        for (x, y) in tiles {
            let (fx, fy) = ((x + 1) as f32, (y + 1) as f32);
            let (_, sy) = cam.project(fx, fy, map.ground_px(fx - 0.5, fy - 0.5));
            foot = foot.max(sy as i32);
        }
        foot != i32::MIN && foot < land_y - 4
    };
    let zone_tiles = |z: (i32, i32, i32, i32)| (z.0..z.0 + z.2.max(1)).flat_map(move |x| (z.1..z.1 + z.3.max(1)).map(move |y| (x, y)));
    if let Some(ap) = fixtures
        .transit
        .airport
        .as_ref()
        .filter(|ap| !behind(&mut ap.runway.iter().chain(&ap.paved).chain(&ap.taxiway).chain(&ap.access).copied().chain(zone_tiles(ap.terminal))))
    {
        match &ap.field {
            // B216: the working airport.
            Some(f) => crate::airfield::draw_field(layer, cam, map, f, glow),
            None => crate::transit::draw_airport(layer, cam, map, ap, glow),
        }
        // B199: where the line crosses the airfield's drive, the pavement
        // pass painted the tarmac over the ballast. The deck goes back on top:
        // a level crossing on the drive.
        for &(x, y) in &ap.access {
            if crate::rail::is_track_tile(fixtures, x, y) {
                crate::rail::redraw_crossing_deck(layer, cam, map, x, y, fixtures, glow);
            }
        }
    }
    use crate::transit::{BLOCK_RISE, block_key, ground_key, guarded, zone_rect};
    // B184: the quay and a jetty are drawn in one piece each, keyed by their
    // front-most tile: a building nearer than that, and every wall or roof,
    // stays on top (the airfield is guarded tile by tile in `draw_airport`).
    let span = |tiles: &mut dyn Iterator<Item = (i32, i32)>, rise: i32| -> Option<(Rect, u16)> {
        let mut out: Option<(Rect, u16)> = None;
        for (x, y) in tiles {
            let r = zone_rect(cam, map, (x, y, 1, 1), rise);
            let k = ground_key(x, y);
            out = Some(out.map_or((r, k), |(a, ka)| (a.union(&r), ka.max(k))));
        }
        // The quay's wall drops to the water and its coping, bollards and the
        // jetty's posts stand past the tiles' boxes: a wide margin (the guard
        // only keeps pixels, so a larger box is safe, just a little slower).
        out.map(|(r, k)| (r.expanded(48), k))
    };
    if let Some(h) = fixtures
        .transit
        .harbour
        .as_ref()
        .filter(|h| !behind(&mut h.quay.iter().chain(h.piers.iter().flatten()).chain(&h.moored).chain(&h.cranes).copied()))
    {
        let mut tiles = h.quay.iter().chain(h.piers.iter().flatten()).chain(&h.moored).chain(&h.cranes).copied();
        let shed = zone_rect(cam, map, h.shed, BLOCK_RISE);
        match span(&mut tiles, 120) {
            Some((r, k)) => {
                let r = if h.shed.2 > 0 && h.shed.3 > 0 { r.union(&shed) } else { r };
                guarded(layer, r, k, true, |fb| crate::transit::draw_harbour(fb, cam, map, h, glow));
            }
            None => crate::transit::draw_harbour(layer, cam, map, h, glow),
        }
    }
    for j in fixtures.transit.jetties.iter().filter(|j| !behind(&mut j.deck.iter().copied().chain(std::iter::once(j.shore)))) {
        let mut tiles = j.deck.iter().copied().chain(std::iter::once(j.shore));
        match span(&mut tiles, 80) {
            Some((r, k)) => guarded(layer, r, k, true, |fb| crate::jetty::draw_jetty(fb, cam, map, j, glow)),
            None => crate::jetty::draw_jetty(layer, cam, map, j, glow),
        }
    }
    // Containers stand on the quay: static, drawn over the tiles.
    for &(x, y, pick) in &fixtures.containers {
        if behind(&mut std::iter::once((x, y))) {
            continue;
        }
        guarded(layer, zone_rect(cam, map, (x, y, 1, 1), 80), block_key(x, y), false, |fb| {
            crate::rail::draw_container(fb, cam, map, x, y, pick)
        });
    }
    if let Some(p) = fixtures.port.filter(|&p| !behind(&mut zone_tiles(p))) {
        let key = block_key(p.0 + p.2 - 1, p.1 + p.3 - 1);
        guarded(layer, zone_rect(cam, map, p, BLOCK_RISE), key, false, |fb| crate::rail::draw_cranes(fb, cam, map, p));
    }
}

/// B184: a generous screen box round everything [`draw_whole_fixtures`] paints,
/// so a flush only redraws them for a rectangle that can touch them. Each tile
/// is taken from its ground up to `RISE` px above it (the terminal, the control
/// tower and the port's cranes stand on their tiles); `None` when there are none.
fn whole_fixtures_box(cam: &Camera, map: &TileMap, f: &crate::rail::Fixtures) -> Option<Rect> {
    const RISE: i32 = 260;
    let mut tiles: Vec<(i32, i32)> = Vec::new();
    let mut zone = |z: (i32, i32, i32, i32), out: &mut Vec<(i32, i32)>| {
        if z.2 > 0 && z.3 > 0 {
            out.push((z.0, z.1));
            out.push((z.0 + z.2 - 1, z.1 + z.3 - 1));
            out.push((z.0 + z.2 - 1, z.1));
            out.push((z.0, z.1 + z.3 - 1));
        }
    };
    if let Some(ap) = &f.transit.airport {
        tiles.extend(ap.runway.iter().chain(&ap.paved).chain(&ap.taxiway).chain(&ap.access).copied());
        // B216: the whole frame (fence to car park) and the approach lights.
        if let Some(fl) = &ap.field {
            let i1 = fl.len.max(fl.service.1) + 1 + fl.approach;
            for (i, a) in [(-2 - fl.approach, -3), (i1, -3), (-2 - fl.approach, 18), (i1, 18)] {
                let (x, y) = fl.tile(i, a);
                tiles.push((x.clamp(0, map.w - 1), y.clamp(0, map.h - 1)));
            }
        }
        zone(ap.terminal, &mut tiles);
        zone(ap.apron, &mut tiles);
        if let Some(h) = ap.hangar {
            zone(h, &mut tiles);
        }
        if let Some((x, y, _)) = ap.tower {
            tiles.push((x, y));
        }
        tiles.push(ap.windsock);
    }
    if let Some(h) = &f.transit.harbour {
        tiles.extend(h.quay.iter().chain(h.piers.iter().flatten()).chain(&h.moored).chain(&h.cranes).copied());
        zone(h.shed, &mut tiles);
    }
    for j in &f.transit.jetties {
        tiles.extend(j.deck.iter().copied());
        tiles.push(j.shore);
    }
    tiles.extend(f.containers.iter().map(|&(x, y, _)| (x, y)));
    if let Some(p) = f.port {
        zone(p, &mut tiles);
    }
    let mut r: Option<Rect> = None;
    for (x, y) in tiles {
        let t = tile_bounds(cam, x, y, [map.at(x, y).max_level() as f32; 4]);
        let t = Rect::new(t.x0, t.y0 - RISE, t.x1, t.y1);
        r = Some(r.map_or(t, |a| a.union(&t)));
    }
    r.map(|r| r.expanded(64))
}

/// Merge rectangles that overlap (or come within `slack` px of each other) so a
/// burst of dirty tiles costs one repaint per cluster instead of one each.
pub fn merge_rects(mut rects: Vec<Rect>, slack: i32) -> Vec<Rect> {
    loop {
        let mut merged = false;
        let mut out: Vec<Rect> = Vec::with_capacity(rects.len());
        'outer: for r in rects.drain(..) {
            for o in out.iter_mut() {
                if r.expanded(slack).intersects(o) {
                    *o = o.union(&r);
                    merged = true;
                    continue 'outer;
                }
            }
            out.push(r);
        }
        rects = out;
        if !merged {
            return rects;
        }
    }
}

#[inline]
fn band_of(x: i32) -> i32 {
    x.div_euclid(BAND)
}

#[inline]
fn cfg_bands(width: usize) -> usize {
    width / BAND as usize + 2
}

/// The installed street furniture, keyed by tile so the static pass is O(1)
/// per tile (B41).
#[derive(Clone, Debug, Default)]
pub struct StreetKey {
    pub paint: std::collections::BTreeMap<(i32, i32), u8>,
    pub lamps: std::collections::BTreeSet<(i32, i32)>,
    pub signs: std::collections::BTreeMap<(i32, i32), u8>,
    pub lights: std::collections::BTreeSet<(i32, i32)>,
    /// B123 stage 2: no hydrants before the town era's water mains
    /// ([`Scene::set_hydrants`]); on by default (the tools).
    pub no_hydrants: bool,
}


/// B109c: how deep, in px, the fully hazed plateau at the top of the band runs.
/// The back rows of the map hold hills a few levels above the plain (about 110
/// px of relief at Real on the review's seed), and they must be air like the far
/// ground they stand on, not a dark ridge against it.
#[inline]
/// B192: the row above which a tree is not drawn. On a small screen the back rows'
/// ground is dissolved into the air a little below the land line, so a tree
/// rooted there stands in the sky. The product view (land over 1000 px) keeps the
/// land line itself, as before.
pub(crate) fn tree_floor(sky_h: usize, height: usize) -> i32 {
    let land = height.saturating_sub(sky_h);
    if land >= 1000 {
        return sky_h as i32;
    }
    sky_h as i32 + (land as f32 * 0.3175 * 0.12) as i32
}

fn haze_flat() -> i32 {
    0
}

/// B109c item 4: the colour of a site work light at night (a bulb on a mast, not
/// a street lamp: dimmer and warmer than `LAMP_GLOW`).
fn glow_bulb() -> Color {
    crate::palette::rgb(0xF0, 0xC8, 0x78)
}

/// B109c item 3: how much of the distance haze a *solid* feature takes. A wall,
/// a roof or a canopy keeps its colour through the band (B42b), but the last
/// rows of the world must dissolve into the far ground and treeline: a row of
/// full-size, crisp trees at the map's edge over a small painted treeline is
/// the hard horizontal band the review saw. 0 below half the band, ramping
/// smoothly to 1 at the back, so a hill's canopy nearer the viewer stays crisp.
/// B162: the most a solid feature is hazed (a tall tower at the back stays opaque, detailed, only lightly veiled).
const SOLID_HAZE_MAX: f32 = 0.30;

#[inline]
fn solid_haze(amount: f32) -> f32 {
    let t = ((amount - 0.10) / 0.30).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// B109c item 2: how high the ground stands above the plain, per 8 px cell of
/// the frame (pixels, smoothed). The distance haze is a function of *depth*,
/// and a pixel's screen row is its depth row minus its height: a hill that
/// stands 200 px tall sits 200 rows nearer the horizon than the ground under
/// it, and hazing it by its own row washed it out. The haze therefore looks its
/// amount up at `y + elevation`, so a tall near hill is hazed like the ground at
/// its own depth instead of like the far rows it reaches into.
///
/// Built from the drawing map (flattened landform footprints included) plus the
/// landform sprites themselves, whose summits stand hundreds of px above the
/// level the footprints were pulled down to. Built only when the map changes,
/// never per frame.
#[derive(Clone, Default)]
pub(crate) struct HazeElev {
    cw: usize,
    ch: usize,
    cells: Vec<f32>,
}

/// Cell size of the elevation map, in px.
const HAZE_CELL: usize = 8;
/// Relaxation passes and radius (cells): about 50 px of smear at Real, enough
/// that no tile edge shows as a step in the haze.
const HAZE_BLUR: usize = 3;
const HAZE_BLUR_R: i32 = 3;

impl HazeElev {
    pub(crate) fn build(
        cam: &Camera,
        map: &TileMap,
        landforms: &[crate::landform::Landform],
        w: usize,
        h: usize,
    ) -> Self {
        let (cw, ch) = (w.div_ceil(HAZE_CELL), h.div_ceil(HAZE_CELL));
        let mut cells = vec![0.0f32; cw * ch];
        if w == 0 || h == 0 || map.tiles.is_empty() {
            return Self { cw, ch, cells };
        }
        let hu = map::iso_consts::height_unit() as f32;
        // Heights are measured from the plain (the mean tile level), not from
        // level 0: a world whose whole floor stands high is hazed like one
        // whose floor is the sea, and only what rises *above its neighbours*
        // is treated as standing forward of the ground it is on.
        let mean_px = {
            let mut sum = 0.0f64;
            for t in &map.tiles {
                sum += t.corner.iter().map(|&c| c as f64).sum::<f64>() / 4.0;
            }
            (sum / map.tiles.len() as f64) as f32 * hu
        };
        let (hw, hh) = (map::iso_consts::half_w() as f32, map::iso_consts::half_h() as f32);
        // Painter order (increasing x + y), so a tile in front overwrites the
        // cells of the ones behind it.
        for d in 0..(map.w + map.h - 1) {
            for x in (d - (map.h - 1)).max(0)..=d.min(map.w - 1) {
                let y = d - x;
                let t = map.at(x, y);
                let lv = t.corner.iter().map(|&c| c as f32).sum::<f32>() / 4.0;
                let z = lv * hu;
                let e = (z - mean_px).max(0.0);
                let (sx, sy) = cam.project(x as f32 + 0.5, y as f32 + 0.5, z as i32);
                let (x0, x1) = (
                    ((sx - hw).floor() as i32).max(0),
                    ((sx + hw).ceil() as i32).min(w as i32 - 1),
                );
                let (y0, y1) = (
                    ((sy - hh).floor() as i32).max(0),
                    ((sy + hh).ceil() as i32).min(h as i32 - 1),
                );
                if x1 < x0 || y1 < y0 {
                    continue;
                }
                for cy in (y0 as usize / HAZE_CELL)..=(y1 as usize / HAZE_CELL) {
                    for cx in (x0 as usize / HAZE_CELL)..=(x1 as usize / HAZE_CELL) {
                        let px = (cx * HAZE_CELL + HAZE_CELL / 2) as f32;
                        let py = (cy * HAZE_CELL + HAZE_CELL / 2) as f32;
                        if (px - sx).abs() / hw + (py - sy).abs() / hh <= 1.0 {
                            cells[cy * cw + cx] = e;
                        }
                    }
                }
            }
        }
        // The landform sprites: their footprint is flattened to the foot level
        // in the drawing map, so the tiles above say nothing about a summit
        // that stands 300 px high. Read the body's own height field (the one
        // the cast shadows use) and take its surface point.
        for lf in landforms {
            let base_px = lf.site.base * hu;
            let r = lf.site.radius + 1.0;
            let n = ((r * 2.0 * 8.0) as i32).max(2);
            for j in 0..=n {
                for i in 0..=n {
                    let x = lf.site.cx - r + 2.0 * r * i as f32 / n as f32;
                    let y = lf.site.cy - r + 2.0 * r * j as f32 / n as f32;
                    let body = lf.top_at(x, y);
                    if body <= 0.0 {
                        continue;
                    }
                    let z = base_px + body;
                    let e = (z - mean_px).max(0.0);
                    let (sx, sy) = cam.project(x, y, z as i32);
                    let (cx, cy) = (sx as i32 / HAZE_CELL as i32, sy as i32 / HAZE_CELL as i32);
                    if cx < 0 || cy < 0 || cx as usize >= cw || cy as usize >= ch {
                        continue;
                    }
                    // Dilate one cell: a 1/8-tile sample lands about one cell
                    // apart in y, and a ridge must not fall between them.
                    for dy in 0..=1usize {
                        for dx in 0..=1usize {
                            let (ax, ay) = (cx as usize + dx, cy as usize + dy);
                            if ax < cw && ay < ch {
                                let c = &mut cells[ay * cw + ax];
                                *c = c.max(e);
                            }
                        }
                    }
                }
            }
        }
        // Smooth it: no tile may show in the haze. Separable box blur (7 taps
        // across, then down): a 2D 7x7 pass over 158k cells three times would
        // cost twice as much for the same result.
        let mut tmp = cells.clone();
        for _ in 0..HAZE_BLUR {
            let r = HAZE_BLUR_R as usize;
            // Rows.
            for cy in 0..ch {
                let row = cy * cw;
                for cx in 0..cw {
                    let lo = cx.saturating_sub(r);
                    let hi = (cx + r).min(cw - 1);
                    let mut a = 0.0f32;
                    for k in lo..=hi {
                        a += cells[row + k];
                    }
                    tmp[row + cx] = a / (hi - lo + 1) as f32;
                }
            }
            std::mem::swap(&mut cells, &mut tmp);
            // Columns.
            for cx in 0..cw {
                for cy in 0..ch {
                    let lo = cy.saturating_sub(r);
                    let hi = (cy + r).min(ch - 1);
                    let mut a = 0.0f32;
                    for k in lo..=hi {
                        a += cells[k * cw + cx];
                    }
                    tmp[cy * cw + cx] = a / (hi - lo + 1) as f32;
                }
            }
            std::mem::swap(&mut cells, &mut tmp);
        }
        Self { cw, ch, cells }
    }

    #[inline]
    fn at(&self, x: usize, y: usize) -> f32 {
        if self.cells.is_empty() {
            return 0.0;
        }
        let (cx, cy) = ((x / HAZE_CELL).min(self.cw - 1), (y / HAZE_CELL).min(self.ch - 1));
        self.cells[cy * self.cw + cx]
    }

    /// The haze at pixel (x, y): the profile read at the pixel's depth row.
    #[inline]
    pub(crate) fn amount(&self, profile: &[f32], x: usize, y: usize) -> f32 {
        let row = profile.get(y).copied().unwrap_or(0.0);
        if row <= 0.0 {
            return 0.0;
        }
        let deep = (y + self.at(x, y) as usize).min(profile.len().saturating_sub(1));
        let by_depth = profile.get(deep).copied().unwrap_or(0.0);
        // B109d: the world's last rows meet the painted far ground, and that
        // seam is a *screen* row whatever the relief: ground standing on a hill
        // there must be fully dissolved at the line itself, or it ends on a
        // hard edge. Only the top of the strip reads by screen row.
        let seam = ((row - 0.6) / 0.4).clamp(0.0, 1.0);
        by_depth.max(seam * seam)
    }
}

pub struct Scene {
    pub cam: Camera,
    /// B46d: the map the static layer draws: the real map with each landform's
    /// footprint flattened (the sim and the shadows keep `map`).
    draw_map: TileMap,
    /// B154: lane tiles a vehicle cannot be shown on: inside a landform's
    /// footprint (the road runs under the mountain sprite) or drawn as a ramp
    /// steeper than the street art (the footprint's flattening cut it). A car
    /// there is in a tunnel; it is not drawn.
    tunnel: Vec<bool>,
    /// B124: the tiles of `tunnel` that lie inside a landform's own footprint
    /// (the rest are only drawn as a steep ramp: a car *parked* there stands
    /// on the ramp as it is drawn).
    tunnel_core: Vec<bool>,
    /// B154: the heights things that move stand at: the drawn ground, except
    /// under a plot, which is drawn at the lot's own level (the real map's),
    /// whatever the smoothed hill under it says.
    actor_map: TileMap,
    /// B46d: the composite landform sprites, baked for the light in force.
    landforms: Vec<crate::landform::Landform>,
    landform_ms: f64,
    pub viewport: Viewport,
    pub map: TileMap,
    pub buildings: Vec<Building>,
    pub life: Life,
    pub rain: Option<Rain>,
    pub stats: SceneStats,
    /// How actors are tested against the depth plane.
    pub depth_mode: DepthMode,
    seed: u64,
    /// The sky, only as tall as the sky band (B34): below it the static layer is
    /// opaque, so the rest of the frame never needed a sky.
    sky: Framebuffer,
    /// Sky band height in pixels (D43).
    sky_h: usize,
    /// B90: the highest row above the old painted band that anything standing
    /// (a tall building) can occupy; rows above it are known empty, so the
    /// composite does not scan them.
    above_top: i32,
    /// B42: what stands beyond the map's far edge (D64), chosen per seed.
    horizon: Horizon,
    /// The air colour the far ground fades into (the backdrop's own haze
    /// colour): what makes distance read at any hour.
    haze_air: Color,
    /// Per column, the colour the far ground fades into: the sky band's own
    /// bottom pixel, pulled half-way to `haze_air`. Sampled whenever the sky is
    /// re-baked, so the fade matches a treeline, farmland or a sea horizon, and
    /// goes dark at dusk instead of glowing pale.
    haze_row: Vec<Color>,
    /// B183: recolour the band's far plain from the land (on by default; a test
    /// that reads the haze through a flat band colour turns it off).
    far_plain_regrade: bool,
    /// B183: the last land colours the far plain was recoloured with (broad,
    /// at the line), reused while the static layer is being redrawn.
    far_land: Option<(Vec<Color>, Vec<Color>)>,
    /// B207 r3: the light the far plain was last graded in.
    far_tint: [f32; 3],
    far_grade: (f32, f32),
    /// B220: the rivers and lakes that leave the map at the back, and the
    /// colour their water fades into at the land line (the far plain draws
    /// their continuation in it). `None`: no water reaches the line, or no
    /// regrade (a coast horizon, a test).
    far_water: Option<FarWater>,
    /// B268: cached per-column upper edge (screen y) of the horizon plain /
    /// coast sea in `self.sky`, so cloud shadows fade out softly along the
    /// hills' feet with no straight cut at the land line. Empty when no far
    /// ground/sea is drawn on `self.sky`.
    far_shadow_top: Vec<f32>,
    /// B109c: the ground's height above the plain, for the depth-based haze.
    haze_elev: HazeElev,
    /// The drawing map changed (a tile was replaced): `haze_elev` is stale and
    /// is rebuilt once, at the next re-tint, not once per tile.
    haze_dirty: bool,
    /// The haze profile by row, cached: it depends only on the frame's height
    /// and the sky band, and the per-frame tree pass reads it without an
    /// allocation.
    haze_prof: Vec<f32>,
    /// Bumped whenever the elevation map is rebuilt; the cast-shadow plane is
    /// baked with that haze in it, so it is stale when the two differ.
    haze_gen: u64,
    shadow_gen: u64,
    /// The static layer with the ambient tint baked in, refreshed only for the
    /// rectangles a flush repainted (B13). B34 tried tinting during the
    /// composite instead — 40 MB smaller, but every frame's damage paid the
    /// per-pixel multiply, which cost more CPU than the memory was worth
    /// (measured: composite 1.0 -> 3.0 ms at 5 fps).
    tinted_static: Framebuffer,
    /// B167/D157: the layer being re-tinted while `tinted_static` still holds
    /// the light on screen. A light change is baked into this a few rows a
    /// frame and swapped in on one frame, so no frame ever shows two lights
    /// meeting along a row — the sweep the owner saw, and the same seam the band job
    /// left on the ground. Only allocated while a re-tint is actually running.
    tinted_next: Option<Framebuffer>,
    /// B167/D157: 0..=1 crossfade from the layer `tinted_next` holds (the light
    /// last published) to `tinted_static` (the light just published). 1 = settled;
    /// the whole frame eases by the same step, so the ground never jumps.
    tint_fade: f32,
    /// B167: a light change arrived while the fade (or the job) was running and
    /// still wants baking.
    tint_again: bool,
    /// B167 r2/D157: a sky band that arrived while the ground was still being
    /// re-tinted (or was still easing). The band and the ground carry the same
    /// light, so the sky waits here and is published in the same frame as the
    /// new ground layer — otherwise the band jumps a whole light step ahead and
    /// leaves a hard edge along the land line for the seconds the bake takes.
    sky_hold: Option<Framebuffer>,
    /// B255: the un-regraded far-plain rows of `sky` and `sky_hold`, kept so
    /// later light/air/weather updates re-grade from the backdrop rather than
    /// leaving the far field stuck at an earlier light.
    sky_far_raw: Option<SkyFarStrip>,
    sky_hold_far_raw: Option<SkyFarStrip>,
    /// B167 r2/D157: the band the frame is easing *from*, in step with
    /// `tinted_next` while `tint_fade` runs. None when the sky did not move.
    sky_prev: Option<Framebuffer>,
    /// B50: the world's ending, if it is on, and what it draws with.
    ending: Option<crate::ending::Fx>,
    /// B251 stage 3: a wildfire burning (flames, smoke, the bombers and crews),
    /// and the boxes it touched last frame.
    wildfire: Option<crate::wildfire::Fx>,
    wildfire_rects: Vec<Rect>,
    /// D211: the fire lights the world (on except for a before/after frame).
    wildfire_light: bool,
    ending_key: u64,
    sky_clean: Option<Framebuffer>,
    ending_rects: Vec<Rect>,
    ending_gbb: Rect,
    ending_wbb: Rect,
    ending_slices: Vec<Rect>,
    ending_slow: u64,
    ending_clock: Option<f32>,
    ending_tiles: Vec<(i32, i32, f32)>,
    ending_marks: Vec<(f32, f32, u8, f32)>,
    ending_drones: Vec<(f32, f32)>,
    /// The ambient multiply baked into `tinted_static`.
    tint: [f32; 3],
    /// B167 r2/D157: the tint the layer on screen was baked at. `tint` is the
    /// light *now*; while a bake is in flight the frame still shows this one, so
    /// the per-frame layers that the composite draws from the tint (the tree
    /// canopies) keep to it and ease with it, instead of changing colour a bake
    /// before the ground under them.
    tint_shown: [f32; 3],
    /// B167 r2/D157: the tint the layer the frame is easing *from* was baked
    /// at, so the canopies ease over the same 1.5 s the ground does.
    tint_from: [f32; 3],
    /// Per row of `tinted_static`: is the row fully opaque? (D71 — the
    /// composite copies those rows with one memcpy instead of scanning them
    /// for transparent pixels first, which was the biggest single cost of a
    /// full-frame composite: a rainy frame at 7040x1440.)
    static_opaque: Vec<bool>,
    /// The whole light model for this instant (D74): sun, moon, sky ambient,
    /// window glow, cloud. Everything that is lit reads it.
    light: LightState,
    /// Terrain + casters in tile space (D74): geometry only, so it survives
    /// every light change and is rebuilt only when the city moves.
    field: HeightField,
    /// Does the field no longer match the geometry?
    field_dirty: bool,
    /// B269: pieces of earlier flushes still to repaint.
    flush_queue: Vec<Rect>,
    /// The lamps ([`Scene::lamp_sig`]) whose pools are all in the static layer.
    lamp_drawn: u64,
    /// The spread flush halves its next piece: the last one took more than [`FLUSH_SLOW_MS`].
    flush_halve: bool,
    /// Tools: cut a flush's big rectangles up as the wallpaper does.
    flush_chunks: bool,
    /// B269: how often the static layer has been painted (`layer_gen`).
    layer_gen: u32,
    /// B303: panes the last end-of-pass window slice walked, and the slices that
    /// pass has taken (the wallpaper never reads these; a test does).
    win_slice_panes: usize,
    win_slice_count: u32,
    /// B261: the map changed (a `set_tile`) since the claims and derived trees were built.
    planting_stale: bool,
    /// Per-sample shadow coverage (0 = sun, 255 = shadow) and the frame-sized
    /// plane it is projected onto.
    shadow_mask: Vec<u8>,
    shadow: Vec<u8>,
    /// B57: the cloud field over the world and in the sky band. It owns its own
    /// sprites, so the cast geometry can stay bakes-and-crossfades while the
    /// weather moves every frame.
    clouds: crate::clouds::Clouds,
    /// The hour's cloud colour (B57), the multiply its shadows take, and its
    /// strength relative to the cast shadow's (0 = no cloud shadows at all).
    cloud_ink: crate::clouds::Ink,
    cloud_lut: Box<ShadowLut>,
    cloud_k: f32,
    /// The shadow offset last seen, so a sun that has moved is noticed (the
    /// shadows are drawn per frame, so nothing else has to be re-stamped).
    cloud_off: Option<(i32, i32)>,
    /// Scratch for the cloud damage rectangles (no allocation per frame).
    cloud_damage: Vec<Rect>,
    /// B57: do the clouds paint their shadows? (Off only for the before/after
    /// renders and the tests that need a cloudless ground.)
    cloud_shadows: bool,
    /// The plane the crossfade is heading for (B60: shadows never jump).
    /// B61f: only held while a fade is actually running — a bake whose picture
    /// has not visibly moved is adopted at once (see [`Self::adopt_shadow`]),
    /// which keeps the 9.7 MB second plane out of the resting footprint.
    shadow_to: Option<Vec<u8>>,
    /// 0..=1 crossfade progress; 1 means settled.
    shadow_fade: f32,
    /// B61f: how far (in levels, summed) the plane on screen has drifted from
    /// the bakes adopted without a repaint, so an unbroken run of invisible
    /// bakes cannot creep away from the picture.
    shadow_drift: f32,
    /// The shadow multiply for its current strength.
    shadow_lut: Box<ShadowLut>,
    /// The strength the baked shadows were made for (so a dimmer sun re-bakes).
    shadow_strength: f32,
    /// Cost of the last shadow bake, ms (reported by the bench).
    shadow_ms: f64,
    /// B167: CPU the last sliced re-tint took in total, ms (reported by the
    /// bench and the probe; one light step costs this much however it is spread).
    retint_ms: f64,
    /// B67: a shadow bake in progress, a few rows a frame (the live wallpaper's
    /// way: the whole bake is 270 ms at 7040x1440, which froze every mover for
    /// eight frames once a minute).
    shadow_job: Option<ShadowJob>,
    /// B67: a light change arrived while a bake was running; bake again after.
    shadow_again: bool,
    /// B67: bake in slices (the wallpaper) instead of at once (tools, tests).
    async_shadow: bool,
    /// B269: see [`Self::hold_regrade`].
    regrade_held: bool,
    /// B67: a re-tint of the static layer in progress, a band of rows a frame.
    retint_job: Option<RetintJob>,
    /// B76 r2: a re-rasterise of the static layer in progress, a few diagonals
    /// a frame (the wallpaper's way: a whole pass is ~450 ms at 7040x1440,
    /// which was one visible stall on every snow step and every December night).
    rebuild_job: Option<RebuildJob>,
    /// B269 r7: the static layer's rows above the land line (first row, pixels, depth) as the last
    /// whole pass left them. `mask_above_land` reads these while a paint-over pass runs: it had read
    /// the half-drawn layer, where the back rows' ground lay over tower bodies, and showed the far
    /// plain through them (tower tops floating in the sky).
    mask_hold: Option<(i32, Vec<Color>, Vec<u16>)>,
    /// B76 r2: street tiles the winter service has cleared, and how far.
    cleared: terrain::Cleared,
    /// 0..=1 night lighting for the windows (D25).
    glow: f32,
    /// How water is lit and animated (B21).
    water: terrain::WaterLook,
    /// Rain, snow, fog and wind (B27). `weather` alone is cheap: it is only read
    /// when a tile or the static layer is drawn.
    weather: terrain::WeatherLook,
    /// The season (B28): canopy colour, bareness, grass and field stage.
    season: terrain::SeasonLook,
    /// Which land the world is (D66): the ground, water and vegetation tables,
    /// plus the neighbour blending in at one edge.
    biome: crate::biome::Pair,
    /// B41: the street furniture installed so far — paint, lamps, signs and
    /// traffic lights, keyed by tile for the static pass.
    street: StreetKey,
    /// B175 #10: phase bin of the traffic lights (0..=3) when damage was last checked.
    traffic_light_phase: u8,
    /// B49: what the technology crews have installed, keyed by tile.
    tech: crate::tech::TechKey,
    /// The crews at work, drawn per frame over the road.
    street_crews: Vec<(i32, i32, u8)>,
    /// B49: delivery drones, in tile space, drawn per frame (near-future days).
    drones: Vec<(f32, f32)>,
    /// B49b: the wind farm — the masts are static, these rotors turn per frame.
    turbines: Vec<(i32, i32)>,
    /// B243: a themed world's grade and motion (`None` for the realistic world).
    theme_live: Option<crate::theme::Live>,
    /// B243: the ambient as the caller gave it, before the theme's grade (so
    /// `light_state` round-trips without grading twice).
    raw_ambient: [f32; 3],
    /// B49b: the technology crews, drawn per frame with the depth plane.
    tech_crews: Vec<(i32, i32, u8)>,
    /// B52: the civic picture (static part baked, dynamic part per composite).
    civic: crate::civic::CivicLook,
    /// The boxes the civic overlay painted last frame (for damage).
    civic_drawn: Vec<Rect>,
    /// The civic layer's own animation clock, in seconds.
    civic_t: f32,
    /// D211: the fires light the frame (off only for a before/after frame).
    fire_light: bool,
    /// D211: the light step the fires' boxes were last marked for.
    fire_light_step: i64,
    /// D211: each fire's light for the current step (fire, camera, step).
    #[allow(clippy::type_complexity)]
    fire_lights_held: std::sync::Mutex<Vec<((i32, i32, u8, i32, i32, i64), Option<crate::firelight::FireLight>)>>,
    /// Last eighth-second the chimney plumes were damaged for.
    civic_stack_q: i64,
    /// B66: the smog veil's thickness bucket (0 = no smog), so the land band is
    /// only repainted when the veil changes.
    civic_haze: i32,
    /// B39: the settler party, the camp and the felled logs, drawn per frame
    /// (they move) on top of the static layer.
    settlers: Vec<(f32, f32, u8, f32)>,
    /// B40: trees on their way down — (x, y, fraction, dir, size, variant).
    falling: Vec<(i32, i32, f32, i8, u8, u8)>,
    camp: Option<(i32, i32, Vec<(i32, i32)>, Option<(i32, i32)>)>,
    logs: Vec<(i32, i32, u8)>,
    /// The holiday the city is dressed for (B36), and the fireworks clock.
    holiday: crate::holiday::HolidayLook,
    holiday_t: f32,
    /// Is today a market day (a weekend, by day)? Set by the caller, which owns
    /// the calendar (B36).
    market: bool,
    /// Is a parade running (a holiday, late morning), and where along the
    /// avenue it has got to (0..1 over its length).
    parade: Option<f32>,
    /// B62: festivals, balloons, rainbow, bolts, side-monitor moments.
    spec: spec::SpecState,
    /// The bucket tuple last baked into the static layer, so a weather change
    /// re-rasterises the ground once per visible step, not per frame.
    weather_baked: (i32, i32, i32, i32, i32, i32, i32, i32, i32),
    /// The same for the season (B28).
    season_baked: (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
    /// Villagers to draw this frame (D45): tile position + walk frame.
    walkers: Vec<(f32, f32, u8)>,
    /// The residents' layer (B43/D65): everyone doing something.
    people: Vec<crate::people::Figure>,
    /// Scratch for `set_people` (D71): the previous frame's list, recycled so a
    /// per-frame update allocates nothing.
    people_buf: Vec<crate::people::Figure>,
    /// B210: this frame's people after the give-way pass, and the clock of the
    /// last frame (for the sim seconds between two frames).
    give_buf: Vec<crate::people::Figure>,
    traffic_shapes: Vec<u8>,
    last_people_t: f32,
    /// B210: what the give-way pass did on the last frame (for the shot tools).
    pub give_report: crate::giveway::Report,
    /// B210: the give-way pass on (the default); a shot tool turns it off to
    /// show the same moment as the schedule alone places the bodies.
    pub give_way: bool,
    /// Each resident's screen position, computed once per frame (B61c): a
    /// damage-limited composite draws the people once per damaged rectangle and
    /// re-projecting every figure for every rectangle was most of a rush-hour
    /// frame.
    people_px: Vec<(i32, i32)>,
    /// Scratch for the same.
    people_px_buf: Vec<(i32, i32)>,
    /// B103: what the people layer was last told about the lamps: the glow
    /// bucket and the lamp count. Changes rebuild the lit-tile grid.
    people_lamp_key: (u32, usize),
    /// B75: the frame's figures in painter order (by screen y), so the band
    /// index and a straight list walk draw them in the same order.
    people_sorted: Vec<(i32, i32, crate::people::Figure)>,
    /// Vehicles' and movers' screen positions, cached beside their list (B61d):
    /// `draw_moving_shadows` runs once per damaged rectangle, and projecting
    /// every vehicle for every rectangle was 3 ms of a rush-hour frame.
    traffic_px: Vec<(i32, i32)>,
    movers_px: Vec<(i32, i32)>,
    /// B269: the furthest any mover paints above or below its `movers_px` row (a ship's wake, a set's
    /// last wagon), for the band index: a fixed 80 left the ends out of a small rectangle.
    mover_pad: i32,
    /// Scratch for the "did it move" comparison, so it allocates nothing.
    traffic_px_buf: Vec<(i32, i32)>,
    movers_px_buf: Vec<(i32, i32)>,
    /// B61e: the screen-row index of each per-frame list, so a damaged
    /// rectangle visits only its own rows instead of the whole list.
    people_bands: crate::bands::Bands,
    traffic_bands: crate::bands::Bands,
    parked_px: Vec<(i32, i32)>,
    parked_bands: crate::bands::Bands,
    /// B101: the same cars bucketed by their ground (z = 0) screen row, which
    /// is what the shadow pass culls on.
    parked_shadow_bands: crate::bands::Bands,
    mover_bands: crate::bands::Bands,
    /// B124: the police helicopter over a chase (it comes in with the movers).
    copter: Option<crate::rail::Body>,
    /// The animated water: tile, screen position, and its row index (static, so
    /// it is rebuilt with the static layer rather than per frame).
    water_px: Vec<(i32, i32, i32, i32)>,
    /// B269: the frame row each tile of `water_px` is drawn at (raised water stands above its ground
    /// position): what the row index and the culls go by.
    water_row: Vec<i32>,
    water_bands: crate::bands::Bands,
    /// Street lamps and their screen rows (static, like the water).
    lamp_px: Vec<(i32, i32, i32, i32)>,
    lamp_bands: crate::bands::Bands,
    /// B61e: did a moving layer (residents, traffic, movers) change this frame?
    /// The presenter can then skip the pixel hash: the scene already knows the
    /// rectangle changed, which is what the hash was there to find out.
    moving_changed: bool,
    /// B104g: how many figures moved a whole pixel on the last `set_people`
    /// (a bench number: what the actor passes actually have to redraw).
    people_moved: usize,
    /// Materials at construction sites (B43): x, y, kind.
    sites: Vec<(f32, f32, u8)>,
    /// B43c: cranes, diggers, trucks and site facilities, and the work clock
    /// that drives them (it stops when the crews go home).
    rigs: Vec<crate::rigs::Rig>,
    rig_clock: f64,
    rig_last_t: f32,
    rig_work: bool,
    /// Per tile: the painter key of the city object standing on it (B43). A
    /// figure on a park or a construction pad must beat the plot's own key.
    city_key: Vec<u16>,
    /// B195: the city object (index) whose roof covers each tile of a lot
    /// with a rooftop venue, so a figure the sim put on a roof is stood on
    /// the deck the kit drew.
    roof_lots: std::collections::HashMap<(i32, i32), u32>,
    /// B195 r2: the venue roofs whose session is on (city object indices,
    /// sorted), from the sim's marker figures: their lights are painted per
    /// frame over the static layer, so an idle bar stays dark.
    roof_lit: Vec<u32>,
    /// B74: per-tile claim bits for draw-time cleaning and planting.
    claims: Vec<u8>,
    /// B207: sledge runs and snowman spots, and this frame's winter figures.
    winter: crate::winter::Winter,
    winter_figs: Vec<crate::people::Figure>,
    /// B207: hours since snow last fell on the lying pack (the snowmen go up
    /// the day after). Set by the wallpaper from its weather book.
    snow_age_h: f32,
    /// B207 stage 2 / r3: the flash lights the whole city. Per-column gains
    /// for the flash on screen now ([`FlashCol`]), which strike side's shadow
    /// mask applies, the two shadow masks (a strike on the left / right half
    /// of the frame, one bit per pixel) and the face plane (which way each
    /// building pixel faces, 2 bits per pixel), baked once per storm.
    flash_cols: Vec<FlashCol>,
    flash_side: Option<usize>,
    flash_masks: [Option<Vec<u64>>; 2],
    flash_faces: Option<Vec<u8>>,
    /// B207 r3: the flash's class per pixel for the strike side it was made
    /// for (`None` = light from above), built at a flash's first relight from
    /// the face plane, the side's mask and the static layer, so the hot loop
    /// reads one byte: 0-2 the class, [`FLASH_OWN`] a pixel with its own
    /// light; in the band, [`FLASH_BUILT`]` | class` a kit building and
    /// [`FLASH_BAND`] the rest.
    flash_plane: Option<(Option<usize>, bool, Vec<u8>)>,
    /// B207 r3: the flash level the scene is lit with. It follows the strike
    /// only at its stroke peaks (at most [`FLASH_RELIGHTS`] lit relights a
    /// flash), and goes dark between strokes; every relight is a whole-frame
    /// composite, so following the 25-40 ms decay frame by frame cost >5 % of
    /// a core at codes 96-99 (D14).
    flash_hold: FlashHold,
    flash_mask_key: u64,
    flash_job: Option<FlashJob>,
    /// B74: the derived garden/street trees, per tile (drawn over the terrain).
    derived: Vec<Option<map::Prop>>,
    /// B173: residential driveways and dropped-kerb cuts, built with the city.
    driveways: terrain::DrivewayLayer,
    /// Vehicles on the streets this frame (B29).
    traffic: Vec<crate::traffic::Body>,
    /// B150 stage 2: what stands at the open emergency scenes (the cordon, the
    /// crews, the trolley, the town's memorials).
    em: Vec<crate::emergency::Item>,
    /// B59: cars standing in their bays (a car park, a forecourt, a driveway).
    parked: Vec<crate::traffic::Body>,
    /// Rail/station/port fixtures and the movers (B31).
    fixtures: crate::rail::Fixtures,
    movers: Vec<crate::rail::Body>,
    /// B101: the boats' distance-haze rows (empty when no boat is on screen),
    /// built when the movers are set instead of once per damaged rectangle.
    mover_haze: Vec<f32>,
    mover_sprites: crate::rail::MoverRenderer,
    /// What changed since the last composite, in framebuffer space (B30). `None`
    /// (via `full_pending`) means "redraw everything".
    pending: Vec<Rect>,
    /// B87: what the water overlay painted at the last tick, per entry of
    /// `water_px`. The next tick paints nothing new and damages only the
    /// boxes of strokes that are not the same as before. Empty = unknown (the
    /// next tick damages the whole visible water, as before B87).
    water_prims: Vec<terrain::TilePrims>,
    /// The boxes of the strokes that moved, merged onto a grid at `take_pending`.
    water_pending: Vec<Rect>,
    /// The haze rows (`strong`) the strokes were taken with.
    water_haze: i32,
    /// B69b: the sway layer's damage. Many small boxes (a crown's moved rows),
    /// coalesced on a fine grid in `take_pending`, so a breeze costs the pixels
    /// that moved and not a 64x60 cell per tree.
    tree_pending: Vec<Rect>,
    full_pending: bool,
    /// B261: who asked for the full frame now pending (callers of `mark_full`), and whether
    /// `take_pending` fell back to one because the boxes covered too much.
    full_from: Vec<&'static std::panic::Location<'static>>,
    full_too_big: bool,
    traffic_sprites: crate::traffic::TrafficRenderer,
    /// Residents at true scale (B43): pre-rasterised poses, retinted on a
    /// palette change like the peds.
    people_sprites: crate::people::PeopleRenderer,
    /// B61b: the weather's static contribution — whole-frame washes and the
    /// drifting cloud-shadow blobs. Applied inside `composite_rect`, so it is
    /// re-done only where the scene repaints (and once when the weather
    /// changes), instead of over the whole frame every frame.
    ambient: crate::weather::Ambient,

    /// Water tiles currently in the item list (kept live for `water_live`).
    water_count: usize,
    /// The same tiles as a plain list (D71): the animated composite walks this
    /// instead of every item in the viewport, which was the hot path (perf:
    /// `map.at` + `Item` matching, 13.7 % of a busy frame).
    water_tiles: Vec<(i32, i32)>,
    /// B136: one bit per static-layer pixel that lies on a water tile, so the
    /// night grade of the ground leaves the sea and lakes to their own look.
    water_mask: Vec<u64>,
    /// B92: open sea tiles per 64-px screen column, so the sun's glitter path
    /// can slide to the sea when its own column is under land.
    sea_cols: Vec<u16>,
    /// B92: the smooth coast of each water tile in `water_px` order.
    water_coast: Vec<Option<terrain::Coast>>,
    /// B101: the land look that owns each water tile (same order).
    water_ground: Vec<&'static crate::biome::Ground>,
    /// Scratch for `animate_water` (B61): the visible water tiles are collected
    /// here and reused, so a per-frame water tick allocates nothing.
    water_scratch: Vec<(i32, i32)>,
    /// B64: the water night step the static layer was last rasterised with.
    water_baked_night: u8,
    /// B69: the trees that sway with the wind (drawn over the static layer).
    trees: crate::sway::TreeLayer,
    /// B69: are trees captured for sway (true) or painted into the static
    /// layer as before (false: only for A/B comparisons and tests)?
    sway_on: bool,
    static_layer: Framebuffer,
    /// B72 (D78): every building's windows and which of them are lit.
    windows: crate::windows::Field,
    /// B72: the latest lights plan from the sim, keyed by lot anchor. Applied to
    /// the field when the city changes too, so a plan that arrives before the
    /// buildings do is not lost.
    window_plan: Vec<(i32, i32, u64)>,
    /// B170: the latest open-window plan (lot anchor, open slots), kept the same way.
    window_open: Vec<(i32, i32, u64)>,
    /// B252 stage C: who is inside each building (customers, guests), by
    /// the windows' object key, from the sim's plans.
    win_company: std::collections::HashMap<u32, (u8, u8)>,
    /// B170: sashes mid-swing: (building index, pane index, kit pane?, seconds left).
    win_swing: Vec<(u32, u32, bool, f32)>,
    /// B170: false until the first open plan has landed, so a world that loads
    /// with windows open does not swing hundreds of them at once.
    win_anim: bool,
    /// B170: whether the curtains were last drawn blown out (the wind crossed the threshold).
    win_billow_on: bool,
    /// B249: the rooms' own clock (seconds of animation) and the time since the
    /// last step of it.
    interior_t: f64,
    interior_acc: f32,
    items: Vec<Item>,
    item_keys: Vec<u16>,
    item_bounds: Vec<Rect>,
    /// Static index: `index[d][band]` = item indices on painter diagonal `d`
    /// whose bounds touch that 64 px screen-x band.
    index: Vec<Vec<Vec<u32>>>,
    /// How far above its base line the tallest item can reach, in pixels (the
    /// flush needs it to know which diagonals can touch a rectangle).
    reach_px: i32,
    /// B169: how far past `half_h()` below its painter diagonal's base line any
    /// item reaches (a sprite leans past its lot), and how far above it a city
    /// object reaches. A repaint scans the diagonals that can touch its rect.
    reach_down_px: i32,
    reach_up_city_px: i32,
    /// B184: the depth key and solid tag the full bake painted the whole-surface
    /// fixtures with (they take what the last item left); the flush and the
    /// sliced rebuild paint them the same way, so a repaint matches the bake.
    fixture_paint: (u16, u8),
    /// Per tile: does it touch the framebuffer at all? (B3/Q2 — later the sim
    /// skips invisible tiles.)
    visible: Vec<bool>,
    /// City objects (plots, civic buildings), indexed by painter diagonal.
    city: Vec<CityObj>,
    /// B73/D80: the nightlife plan (signs, crowns, beacons) for this city, with
    /// its screen positions. Rebuilt only when the city changes.
    night: crate::nightlife::Plan,
    /// B73r2: the sim's own town facts (D80 gating by population and era).
    town_stats: crate::nightlife::TownStats,
    /// The nightlife's animation clock and the 1/ANIM_HZ slot it was damaged for.
    sign_clock: f64,
    sign_slot: i64,
    /// Scratch for the animated panels' damage (no allocation per tick).
    sign_rects: Vec<Rect>,
    city_diag: Vec<Vec<CitySlice>>,
    /// Pre-rendered building sprites (B33 buildkit), indexed by `CityObj::kit - 1`.
    kit: Vec<KitSprite>,
    dirty: Vec<Rect>,
}

impl Scene {
    /// No sky band: the world fills the frame (the historical behaviour).
    pub fn new(cfg: SceneConfig) -> Self {
        Self::new_with_map(cfg, None, 0.0)
    }

    /// With a sky band at the top (D43).
    pub fn new_with_sky(cfg: SceneConfig, sky_frac: f32) -> Self {
        Self::new_with_map(cfg, None, sky_frac)
    }

    fn new_with_map(cfg: SceneConfig, supplied: Option<TileMap>, sky_frac: f32) -> Self {
        let scene = Self::new_with_map_deferred(cfg, supplied, sky_frac, (0, 0));
        let mut scene = scene;
        scene.rebuild_static();
        scene.retint_static();
        scene
    }

    fn new_with_map_deferred(
        cfg: SceneConfig,
        supplied: Option<TileMap>,
        sky_frac: f32,
        shift: (i32, i32),
    ) -> Self {
        let sky_h = sky_pixels(cfg.height, sky_frac);
        let land_h = cfg.height.saturating_sub(sky_h).max(64);
        // The world is built for the *land* band only (P3: nothing simulated that
        // cannot be seen); the camera is then pushed down by the sky band.
        let vp = world_for_viewport(cfg.width as i32, land_h as i32);
        let mut cam = Camera::for_viewport(&vp);
        cam.oy += sky_h as i32;
        // A still of a place away from the wallpaper's strip (tools): the
        // camera is moved *before* anything is baked, so nothing is stale.
        cam.ox += shift.0;
        cam.oy += shift.1;
        let mut map = supplied.unwrap_or_else(|| generate(cfg.seed, vp.w, vp.h));
        // D66: what stands beyond the map's far edge is the land's own horizon,
        // and the ground/vegetation tables come from the same place.
        let horizon = Horizon::for_biome(map.biome, cfg.seed, map.ocean.is_some());
        let biome = crate::biome::Pair::of(&map);

        let (buildings, life) = match cfg.mode {
            SceneMode::Empty | SceneMode::Sim => (Vec::new(), Life::empty(cfg.seed)),
            SceneMode::Test => {
                let ts =
                    testscene::build(&mut map, &cam, cfg.seed, cfg.buildings, cfg.cars, cfg.peds);
                (ts.buildings, ts.life)
            }
        };

        // B46d: the big landforms are composite sprites on a flattened footprint.
        let (sites, hills) = crate::landform::place(&map);
        let mut draw_map = map.clone();
        crate::landform::flatten(&mut draw_map, &sites, &hills);
        let tunnel: Vec<bool> = (0..map.h)
            .flat_map(|y| (0..map.w).map(move |x| (x, y)))
            .map(|(x, y)| {
                let k = map.at(x, y).kind;
                if !(k.is_lane() || k == map::Kind::Sidewalk) {
                    return false;
                }
                let c = draw_map.at(x, y).corner;
                // The flattening moved this road: what is drawn is not the road
                // the sim built, and a vehicle on it would float or sink.
                let steep = c != map.at(x, y).corner;
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                steep || sites.iter().any(|s| (fx - s.cx).powi(2) + (fy - s.cy).powi(2) <= (s.radius + 0.5).powi(2))
            })
            .collect();
        let tunnel_core: Vec<bool> = (0..map.h)
            .flat_map(|y| (0..map.w).map(move |x| (x, y)))
            .map(|(x, y)| {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                sites.iter().any(|s| (fx - s.cx).powi(2) + (fy - s.cy).powi(2) <= (s.radius + 0.5).powi(2))
            })
            .collect();
        let sun0 = crate::landform::Sun::default_day();
        let landforms: Vec<crate::landform::Landform> = sites
            .iter()
            .map(|&site| crate::landform::Landform::bake(site, &sun0))
            .collect();

        let mut items: Vec<(u16, Item)> =
            Vec::with_capacity((map.w * map.h) as usize + buildings.len());
        for y in 0..map.h {
            for x in 0..map.w {
                items.push((static_key(x + y, false), Item::Tile(x, y)));
            }
        }
        for (i, b) in buildings.iter().enumerate() {
            let d = b.tx + b.fw - 1 + b.ty + b.fh - 1;
            items.push((static_key(d, true), Item::Building(i)));
        }
        for (i, lf) in landforms.iter().enumerate() {
            for d in lf.d_min..=lf.d_max {
                items.push((static_key(d, true), Item::Landform(i, d)));
            }
        }
        items.sort_by_key(|(k, _)| *k);

        let keys: Vec<u16> = items.iter().map(|(k, _)| *k).collect();
        let items_only: Vec<Item> = items.into_iter().map(|(_, it)| it).collect();

        let mut item_bounds: Vec<Rect> = Vec::with_capacity(items_only.len());
        let mut reach_px = half_h();
        let mut reach_down_px = 0;
        for (i, item) in items_only.iter().enumerate() {
            let b = match *item {
                Item::Tile(x, y) => {
                    let t = map.at(x, y);
                    let mut r = tile_bounds(&cam, x, y, t.corner.map(|c| c as f32));
                    let rise = terrain::prop_rise(&t);
                    if rise > 0 {
                        r.y0 -= rise;
                        // B109: a real-scale crown is wider than its tile.
                        if matches!(t.prop, map::Prop::Tree { .. }) && crate::worldscale::is_real() {
                            r.x0 -= 48;
                            r.x1 += 48;
                        }
                    }
                    // 1 px of slack: water bank lines and shade edges can land
                    // just outside the diamond; 6 more above for B70's smoothed
                    // corners (at most half a level up).
                    r.y0 -= 6;
                    r.expanded(1)
                }
                Item::Building(bi) => buildings[bi].bounds,
                Item::Landform(li, _) => landforms[li].bounds(&cam),
            };
            // Base line of a diagonal d is `oy + d * HALF_H`.
            let base_y = cam.oy + key_diagonal(keys[i]) * half_h();
            reach_px = reach_px.max(base_y - b.y0 + half_h());
            reach_down_px = reach_down_px.max(b.y1 - base_y - half_h());
            item_bounds.push(b);
        }

        // Which tiles touch the framebuffer at all (B3/Q2). The list is
        // row-major (`y * w + x`) because that is how `is_visible` indexes it —
        // the item list itself is in painter (diagonal) order, so it cannot be
        // reused for this.
        let frame_bounds = Rect::from_size(cfg.width, cfg.height);
        let mut visible = vec![false; (map.w * map.h) as usize];
        for (i, item) in items_only.iter().enumerate() {
            if let Item::Tile(x, y) = *item {
                visible[(y * map.w + x) as usize] = item_bounds[i].intersects(&frame_bounds);
            }
        }

        let diagonals = (vp.w + vp.h + 2) as usize;
        let bands = (cfg.width / BAND as usize) + 2;
        let mut index: Vec<Vec<Vec<u32>>> = vec![vec![Vec::new(); bands]; diagonals];
        for (i, k) in keys.iter().enumerate() {
            let d = key_diagonal(*k) as usize;
            if d >= diagonals {
                continue;
            }
            let b = &item_bounds[i];
            let lo = band_of(b.x0).clamp(0, bands as i32 - 1);
            let hi = band_of(b.x1).clamp(0, bands as i32 - 1);
            for band in lo..=hi {
                index[d][band as usize].push(i as u32);
            }
        }

        let rain = cfg
            .rain
            .then(|| Rain::new(cfg.width, cfg.height, cfg.seed, crate::rain::DEFAULT_DROPS));

        let field = {
            let mut f = HeightField::new(&draw_map);
            stamp_landforms(&mut f, &landforms);
            f
        };
        // B57: the cloud field knows the frame and the world it hangs over.
        let mut clouds = crate::clouds::Clouds::new(cfg.seed);
        clouds.set_bounds(cfg.width, cfg.height, sky_h, &map);

        // B61f: the city key is per *tile* (B43). Allocating the frame's
        // 10.1 Mpx here only to replace it with 26 KB at the first
        // `install_city` put a 20 MB spike in the startup peak.
        let tiles = (map.w * map.h).max(0) as usize;
        let mut scene = Self {
            cam,
            actor_map: draw_map.clone(),
            draw_map,
            tunnel,
            tunnel_core,
            landforms,
            landform_ms: 0.0,
            viewport: vp,
            map,
            buildings,
            life,
            rain,
            stats: SceneStats::default(),
            depth_mode: DepthMode::PerPixel,
            seed: cfg.seed,
            sky: build_sky(cfg.width, sky_h),
            tinted_static: Framebuffer::new(cfg.width, cfg.height),
            tinted_next: None,
            tint_fade: 1.0,
            tint_again: false,
            sky_hold: None,
            sky_far_raw: None,
            sky_hold_far_raw: None,
            sky_prev: None,
            ending: None,
            wildfire: None,
            wildfire_rects: Vec::new(),
            wildfire_light: true,
            ending_key: 0,
            sky_clean: None,
            ending_rects: Vec::new(),
            ending_gbb: Rect::EMPTY,
            ending_wbb: Rect::EMPTY,
            ending_slices: Vec::new(),
            ending_slow: 0,
            ending_clock: None,
            ending_tiles: Vec::new(),
            ending_marks: Vec::new(),
            ending_drones: Vec::new(),
            sky_h,
            above_top: (sky_h as i32 - horizon_fade() - 160 * map::iso_consts::tile_k()).max(0),
            horizon,
            haze_air: 0xFFFF_FFFF,
            haze_row: Vec::new(),
            far_plain_regrade: true,
            far_land: None,
            far_tint: [1.0; 3],
            far_grade: (0.0, 0.0),
            far_water: None,
            far_shadow_top: Vec::new(),
            haze_elev: HazeElev::default(),
            haze_dirty: false,
            haze_prof: Vec::new(),
            haze_gen: 0,
            shadow_gen: 0,
            tint: [1.0, 1.0, 1.0],
            tint_shown: [1.0, 1.0, 1.0],
            tint_from: [1.0, 1.0, 1.0],
            static_opaque: Vec::new(),
            light: LightState::default(),
            field,
            field_dirty: true,
            flush_queue: Vec::new(),
            lamp_drawn: 0,
            flush_halve: false,
            flush_chunks: false,
            layer_gen: 0,
            win_slice_panes: 0,
            win_slice_count: 0,
            planting_stale: false,
            shadow_mask: Vec::new(),
            shadow: vec![0; cfg.width * cfg.height],
            shadow_to: None,
            shadow_drift: 0.0,
            shadow_fade: 1.0,
            shadow_lut: ShadowLut::none(),
            shadow_strength: 0.0,
            shadow_ms: 0.0,
            retint_ms: 0.0,
            shadow_job: None,
            shadow_again: false,
            async_shadow: false,
            regrade_held: false,
            retint_job: None,
            rebuild_job: None,
            mask_hold: None,
            cleared: terrain::Cleared::default(),
            clouds,
            cloud_ink: crate::clouds::Ink::default(),
            cloud_lut: ShadowLut::none(),
            cloud_k: 0.0,
            cloud_off: None,
            cloud_damage: Vec::new(),
            cloud_shadows: true,
            glow: 0.0,
            water: terrain::WaterLook::default(),
            weather: terrain::WeatherLook::default(),
            season: terrain::SeasonLook::default(),
            biome,
            street: StreetKey::default(),
            traffic_light_phase: u8::MAX,
            tech: crate::tech::TechKey::default(),
            street_crews: Vec::new(),
            drones: Vec::new(),
            turbines: Vec::new(),
            theme_live: None,
            raw_ambient: [1.0, 1.0, 1.0],
            tech_crews: Vec::new(),
            civic: crate::civic::CivicLook::default(),
            civic_drawn: Vec::new(),
            civic_t: 0.0,
            fire_light: true,
            fire_light_step: i64::MIN,
            fire_lights_held: std::sync::Mutex::new(Vec::new()),
            civic_stack_q: i64::MIN,
            civic_haze: 0,
            settlers: Vec::new(),
            falling: Vec::new(),
            camp: None,
            logs: Vec::new(),
            holiday: crate::holiday::HolidayLook::default(),
            holiday_t: 0.0,
            market: false,
            parade: None,
            spec: spec::SpecState::default(),
            weather_baked: (-1, -1, -1, -1, -1, -1, -1, -1, -1),
            season_baked: (-1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1),
            walkers: Vec::new(),
            people: Vec::new(),
            people_buf: Vec::new(),
            give_buf: Vec::new(),
            traffic_shapes: Vec::new(),
            last_people_t: f32::NAN,
            give_report: crate::giveway::Report::default(),
            give_way: true,
            people_px: Vec::new(),
            people_px_buf: Vec::new(),
            people_lamp_key: (0, 0),
            people_sorted: Vec::new(),
            traffic_px: Vec::new(),
            movers_px: Vec::new(),
            mover_pad: 0,
            traffic_px_buf: Vec::new(),
            movers_px_buf: Vec::new(),
            people_bands: crate::bands::Bands::default(),
            traffic_bands: crate::bands::Bands::default(),
            parked_px: Vec::new(),
            parked_bands: crate::bands::Bands::default(),
            parked_shadow_bands: crate::bands::Bands::default(),
            mover_bands: crate::bands::Bands::default(),
            copter: None,
            water_px: Vec::new(),
            water_row: Vec::new(),
            water_bands: crate::bands::Bands::default(),
            lamp_px: Vec::new(),
            lamp_bands: crate::bands::Bands::default(),
            moving_changed: false,
            people_moved: 0,
            sites: Vec::new(),
            rigs: Vec::new(),
            rig_clock: 0.0,
            rig_last_t: f32::NAN,
            rig_work: false,
            city_key: vec![0; tiles],
            roof_lots: std::collections::HashMap::new(),
            roof_lit: Vec::new(),
            claims: Vec::new(),
            winter: Default::default(),
            winter_figs: Vec::new(),
            snow_age_h: 0.0,
            flash_cols: Vec::new(),
            flash_side: None,
            flash_masks: [None, None],
            flash_faces: None,
            flash_plane: None,
            flash_hold: FlashHold::default(),
            flash_mask_key: 0,
            flash_job: None,
            derived: Vec::new(),
            driveways: terrain::DrivewayLayer::default(),
            traffic: Vec::new(),
            em: Vec::new(),
            parked: Vec::new(),
            fixtures: crate::rail::Fixtures::default(),
            movers: Vec::new(),
            mover_haze: Vec::new(),
            mover_sprites: crate::rail::MoverRenderer::new(),
            people_sprites: crate::people::PeopleRenderer::new(),
            pending: Vec::new(),
            water_prims: Vec::new(),
            water_pending: Vec::new(),
            water_haze: 0,
            tree_pending: Vec::new(),
            full_pending: true,
            full_from: Vec::new(),
            full_too_big: false,
            traffic_sprites: crate::traffic::TrafficRenderer::new(),
            ambient: crate::weather::Ambient::default(),

            water_count: 0,
            water_tiles: Vec::new(),
            water_mask: Vec::new(),
            sea_cols: Vec::new(),
            water_coast: Vec::new(),
            water_ground: Vec::new(),
            water_scratch: Vec::new(),
            water_baked_night: 0,
            trees: crate::sway::TreeLayer::default(),
            sway_on: true,
            static_layer: Framebuffer::with_depth(cfg.width, cfg.height),
            windows: Default::default(),
            window_plan: Vec::new(),
            window_open: Vec::new(),
            win_company: std::collections::HashMap::new(),
            win_swing: Vec::new(),
            win_anim: false,
            win_billow_on: false,
            interior_t: 0.0,
            interior_acc: 0.0,
            items: items_only,
            item_keys: keys,
            item_bounds,
            index,
            reach_px,
            reach_down_px,
            reach_up_city_px: 0,
            fixture_paint: (0, 0),
            visible,
            city: Vec::new(),
            city_diag: vec![Vec::new(); (vp.w + vp.h + 2) as usize],
            night: crate::nightlife::Plan::default(),
            town_stats: crate::nightlife::TownStats::default(),
            sign_clock: 0.0,
            sign_slot: -1,
            sign_rects: Vec::new(),
            kit: Vec::new(),
            dirty: Vec::new(),
        };
        // B42d: the per-column horizon colour exists from the first frame (the
        // far-floor fill and the haze both read it), not only after a sky bake.
        scene.resample_haze();
        let t_haze = std::time::Instant::now();
        scene.haze_elev = HazeElev::build(
            &scene.cam,
            &scene.draw_map,
            &scene.landforms,
            cfg.width,
            cfg.height,
        );
        if std::env::var("B109_HAZE").is_ok() {
            eprintln!(
                "haze elevation: {}x{} cells, {} tiles, {} landforms, {:.2} ms",
                scene.haze_elev.cw,
                scene.haze_elev.ch,
                scene.draw_map.tiles.len(),
                scene.landforms.len(),
                t_haze.elapsed().as_secs_f64() * 1000.0
            );
        }
        scene.haze_prof = scene.haze_profile();
        scene.refresh_soft();
        scene
    }

    /// B70: recompute the smooth-ground layer of the drawing map from the tiles
    /// and the lots standing on them. Returns the tiles whose look changed.
    fn refresh_soft(&mut self) -> Vec<(i32, i32)> {
        let (w, h) = (self.draw_map.w, self.draw_map.h);
        let mut occ = vec![false; (w * h) as usize];
        let mut mark = |x0: i32, y0: i32, fw: i32, fh: i32| {
            // One tile of margin: a wall, a yard and a kerb want flat ground.
            for y in (y0 - 1).max(0)..(y0 + fh + 1).min(h) {
                for x in (x0 - 1).max(0)..(x0 + fw + 1).min(w) {
                    occ[(y * w + x) as usize] = true;
                }
            }
        };
        for b in &self.buildings {
            mark(b.tx, b.ty, b.fw, b.fh);
        }
        for o in &self.city {
            mark(o.x, o.y, o.w, o.h);
        }
        crate::softground::compute(&mut self.draw_map, &|x, y| occ[(y * w + x) as usize])
    }

    /// B180 r3 debug: ground height in px of the *drawn* map.
    pub fn debug_ground_px(&self, fx: f32, fy: f32) -> i32 {
        self.draw_map.ground_px(fx, fy)
    }

    /// B180 r3 debug: the drawn tile's kind and its smooth-ground offsets and light.
    pub fn debug_soft(&self, x: i32, y: i32) -> (map::Kind, [i8; 4], [f32; 4], [u8; 4]) {
        let k = (y * self.draw_map.w + x) as usize;
        let t = self.draw_map.at(x, y);
        (t.kind, self.draw_map.soft.dz[k], self.draw_map.soft.lit[k], t.corner)
    }

    /// Which land this world is (D66).
    pub fn biome(&self) -> map::Biome {
        self.map.biome
    }

    /// The land's look tables (D66): ground, water, vegetation, horizon.
    pub fn ground(&self) -> &'static crate::biome::Ground {
        self.biome.host
    }

    /// The projection in use: a tool that has to crop around a *place* in the
    /// world (a lot, a shore, a landmark) needs the same camera the frame was
    /// drawn with.
    pub fn camera(&self) -> &crate::iso::Camera {
        &self.cam
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn width(&self) -> usize {
        self.static_layer.w
    }

    /// B61f: what this scene holds, biggest first, so a memory reading can name
    /// the buffers instead of guessing (`CITYLIVE_MEM=1` prints it; see
    /// `WallpaperState::print_mem_report`). Byte counts, not capacities of the
    /// nested index structs.
    pub fn mem_report(&self) -> Vec<(&'static str, usize)> {
        fn v<T>(x: &Vec<T>) -> usize {
            x.capacity() * std::mem::size_of::<T>()
        }
        let mut out: Vec<(&'static str, usize)> = vec![
            (
                "static layer (colour)",
                self.static_layer.colour_bytes(),
            ),
            ("static layer (depth)", self.static_layer.depth_bytes()),
            ("tinted static (copy)", self.tinted_static.bytes()),
            (
                "tinted static (off-screen re-tint)",
                self.tinted_next.as_ref().map_or(0, |f| f.bytes()),
            ),
            (
                "draw map (tiles)",
                self.draw_map.tiles.capacity() * std::mem::size_of::<map::Tile>(),
            ),
            ("window field (faces + panes)", self.windows.bytes()),
            ("sky band", self.sky.bytes()),
            ("cast-shadow plane", v(&self.shadow)),
            (
                "cast-shadow crossfade target",
                self.shadow_to.as_ref().map_or(0, |p| p.capacity()),
            ),
            ("cast-shadow mask", v(&self.shadow_mask)),
            (
                "height field",
                (self.field.ground.capacity()
                    + self.field.occl.capacity()
                    + self.field.lo.capacity()) * 2
                    + self.field.half.capacity(),
            ),
            ("city key (per tile)", v(&self.city_key)),
            ("item list + keys + bounds", v(&self.items) + v(&self.item_keys) + v(&self.item_bounds)),
            (
                "item band index",
                self.index.capacity() * std::mem::size_of::<Vec<Vec<u32>>>()
                    + self
                        .index
                        .iter()
                        .flat_map(|b| b.iter())
                        .map(|x| x.capacity() * 4)
                        .sum::<usize>(),
            ),
            ("tree sway sprites", self.trees.bytes()),
            (
                "nightlife",
                self.night.spot_count() * std::mem::size_of::<crate::nightlife::Spot>()
                    + self.night.beacons.len() * std::mem::size_of::<crate::nightlife::Beacon>()
                    + self.night.vents.len() * std::mem::size_of::<crate::nightlife::Vent>()
                    + self.night.spot_count()
                        * (std::mem::size_of::<(i32, i32)>() + std::mem::size_of::<Rect>()),
            ),
            (
                "kit sprites (pixels shared with the cache)",
                self.kit.capacity() * std::mem::size_of::<KitSprite>()
                    + self.kit.iter().map(|k| k.px.bytes()).sum::<usize>(),
            ),
            (
                "landform sprites",
                self.landforms
                    .iter()
                    .map(|l| l.bytes())
                    .sum::<usize>(),
            ),
            ("people sprites", self.people_sprites.bytes()),
            ("traffic sprites", self.traffic_sprites.bytes()),
            ("mover sprites", self.mover_sprites.bytes()),
            (
                "actor lists (people/traffic/movers)",
                v(&self.people)
                    + v(&self.people_buf)
                    + v(&self.people_px)
                    + v(&self.people_px_buf)
                    + v(&self.traffic)
                    + v(&self.parked)
                    + v(&self.movers)
                    + v(&self.traffic_px)
                    + v(&self.movers_px)
                    + v(&self.traffic_px_buf)
                    + v(&self.movers_px_buf)
                    + v(&self.parked_px),
            ),
            (
                "city objects",
                v(&self.city) + v(&self.city_diag) + self.city_diag.iter().map(|d| d.capacity() * std::mem::size_of::<CitySlice>()).sum::<usize>(),
            ),
            (
                "sorted lists + band index (people/traffic/movers/water/lamps)",
                v(&self.people_sorted)
                    + v(&self.water_px)
                    + v(&self.lamp_px)
                    + self.people_bands.bytes()
                    + self.traffic_bands.bytes()
                    + self.parked_bands.bytes()
                    + self.mover_bands.bytes()
                    + self.water_bands.bytes()
                    + self.lamp_bands.bytes(),
            ),
            (
                "street + tech keys",
                self.street.paint.len() * 12
                    + self.street.lamps.len() * 8
                    + self.street.signs.len() * 12
                    + self.street.lights.len() * 8
                    + self.tech.lamps.len() * 12
                    + self.tech.poles.len() * 8
                    + self.tech.buried.len() * 8,
            ),
            (
                "map + per-tile planes",
                self.map.tiles.capacity() * std::mem::size_of::<map::Tile>()
                    + v(&self.map.water_class)
                    + v(&self.map.wear)
                    + v(&self.visible),
            ),
            ("grow-only scratches", v(&self.pending) + v(&self.tree_pending) + v(&self.water_scratch)),
        ];
        if let Some(s) = &self.sky_clean {
            out.push(("sky (clean copy)", s.bytes()));
        }
        out.sort_by(|a, b| b.1.cmp(&a.1));
        out
    }

    pub fn height(&self) -> usize {
        self.static_layer.h
    }

    /// B84: the static layer's colour plane and its depth plane, with their
    /// sizes, so the memory report can say how much of each is resident.
    /// B240 probe (tools): which recorded panes own screen pixel `(x, y)`:
    /// (building key, kit?, pane index, lit, open state).
    pub fn panes_at(&self, x: i32, y: i32) -> Vec<(u32, bool, usize, bool, u32, u8, u8, u8, usize)> {
        let mut out = Vec::new();
        for o in &self.windows.objs {
            for (i, p) in o.kit.iter().enumerate() {
                if p.px.iter().any(|&(px, py)| p.ox as i32 + px as i32 == x && p.oy as i32 + py as i32 == y) {
                    out.push((o.key, true, i, p.lit, p.open, p.floor, p.floors, p.slot, p.px.len()));
                }
            }
            for (i, p) in o.panes.iter().enumerate() {
                let f = &o.faces[p.face as usize];
                let r = f.cell_rect(p.col as i32, p.row as i32);
                if x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1 {
                    out.push((o.key, false, i, p.lit, p.open as u32, 0, 1, p.slot, 0));
                }
            }
        }
        out
    }

    pub fn static_px(&self) -> &[crate::palette::Color] {
        self.static_layer.px()
    }

    pub fn static_depth(&self) -> &[u16] {
        self.static_layer.depth().unwrap_or(&[])
    }

    pub fn static_bytes_colour(&self) -> usize {
        self.static_layer.colour_bytes()
    }

    pub fn static_bytes_depth(&self) -> usize {
        self.static_layer.depth_bytes()
    }

    /// The tinted copy's plane (the composite's source) and its size.
    pub fn tinted_px(&self) -> &[crate::palette::Color] {
        self.tinted_static.px()
    }

    /// B175 #11: the crossfade source layer while `tint_fade < 1.0`.
    pub fn tinted_next_px(&self) -> Option<&[crate::palette::Color]> {
        self.tinted_next.as_ref().map(|fb| fb.px())
    }

    pub fn tint_fade(&self) -> f32 {
        self.tint_fade
    }

    /// B167/D157: is a light change still being baked into the off-screen
    /// layer? (The layer on screen is whole while this is true.)
    pub fn retint_pending(&self) -> bool {
        self.retint_job.is_some()
    }

    /// B167 r2: whether the whole frame has finished easing towards the light
    /// the re-tint published (true = it is there outright).
    pub fn tint_settled(&self) -> bool {
        self.tint_fade >= 1.0
    }

    pub fn tinted_bytes(&self) -> usize {
        self.tinted_static.colour_bytes()
    }

    /// B84: the first row of the frame the static layer can hold anything on —
    /// the top of `land_clip`. Everything above it is sky band: the layer, its
    /// tinted copy and its depth plane are never written there (every static
    /// pass is clipped to `land_clip`), so those pages are left untouched and
    /// the three planes cost a quarter less resident memory than their size.
    #[inline]
    pub fn static_row0(&self) -> usize {
        // B84: `CITYLIVE_BAND_SKIP=0` puts the old behaviour back (every row of
        // the layer written and read), for a byte-for-byte A/B on one build.
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *OFF.get_or_init(|| std::env::var("CITYLIVE_BAND_SKIP").map_or(false, |v| v == "0")) {
            return 0;
        }
        self.land_top() as usize
    }

    /// The first row the composite has to look at: everything above it is
    /// empty in the static layer (see `above_top`).
    #[inline]
    fn scan_top(&self) -> i32 {
        self.above_top.max(self.land_top())
    }

    /// The first frame row the world may paint on (see [`HORIZON_ROOM`]).
    #[inline]
    fn land_top(&self) -> i32 {
        (self.sky_h as i32 - HORIZON_ROOM).max(0)
    }

    /// Per tile: does it touch the framebuffer? Off-screen tiles exist because
    /// the world is the rectangle around the frame's diamond.
    #[inline]
    pub fn is_visible(&self, x: i32, y: i32) -> bool {
        if !self.map.in_bounds(x, y) {
            return false;
        }
        self.visible[(y * self.map.w + x) as usize]
    }

    pub fn visible_tiles(&self) -> usize {
        self.visible.iter().filter(|v| **v).count()
    }

    /// Replace the city objects (plots at their construction stage). The tiles
    /// of every object that changed are dirtied, so nothing else is redrawn.
    /// Replace the sky layer (the `sky` crate draws it; the renderer only
    /// stores it, so the two crates stay acyclic).
    /// The land area: everything below the sky band (D43). The static layer is
    /// clipped to it, so terrain never pokes into the sky.
    fn land_clip(&self) -> Rect {
        // B42: the world is painted a little way into the sky band and then
        // dissolved into it (see `composite_rect`), so a tree or a spire on the
        // back row is never cut off by the horizon line.
        let top = self.land_top();
        Rect::new(0, top, self.width() as i32, self.height() as i32)
    }

    /// The land line and below: where `seal_seams` may work (B65).
    ///
    /// The sealer copies the last opaque pixel of a row into a transparent
    /// gap, which is right for a one-pixel seam between two tile tops and
    /// wrong above the land line, where the gap *is* the sky: a back-row tree
    /// had its rows dragged sideways across the band as flat green wedges.
    /// Ground painted into the band is masked away in the composite anyway, so
    /// nothing is lost by sealing only below the line.
    fn seal_clip(&self) -> Rect {
        Rect::new(
            0,
            self.sky_h as i32,
            self.width() as i32,
            self.height() as i32,
        )
    }

    /// The painter key a figure standing on `(x, y)` may reach: the plot's
    /// ground key, 0 where no lot stands (B43/B65).
    pub fn city_key_at(&self, x: i32, y: i32) -> u16 {
        let i = (y * self.map.w + x).max(0) as usize;
        self.city_key.get(i).copied().unwrap_or(0)
    }

    /// Height of the sky band in pixels (D43).
    pub fn sky_height(&self) -> usize {
        self.sky_h
    }

    /// Hand the renderer a freshly drawn sky band.
    ///
    /// B167 r2/D157: the band and the ground carry the same instant of light,
    /// so a band that arrives while the ground is still being baked (or is
    /// still easing towards what it last published) is *held* and published in
    /// the same frame as the new ground layer. Publishing it on arrival is
    /// what made the sky go to night a whole bake (~2.7 s at 7040x1440) before
    /// the land under it, leaving a hard edge along the land line — the other
    /// half of the owner's "update line".
    pub fn set_sky(&mut self, sky: Framebuffer) {
        // B34: the sky is only as tall as the band — below it the static layer
        // is opaque (seal_seams fills every hole in the land clip).
        debug_assert_eq!((sky.w, sky.h), (self.width(), self.sky_h));
        self.regrade_held = false;
        // B183: the far plain takes the colour of the land drawn at the back of
        // the map, before anything samples the band's bottom row for the haze.
        let mut sky = sky;
        let raw_strip = SkyFarStrip::capture_from(
            &sky,
            (self.horizon == Horizon::Coast)
                .then(|| (sky.h as i32 - coast_sea_h(sky.h as i32)).max(0) as usize),
        );
        let t_rg = Instant::now();
        self.regrade_far_plain(&mut sky);
        self.far_tint = self.tint;
        self.far_grade = self.ground_night();
        if std::env::var("B183_TRACE").is_ok() {
            eprintln!("B183 far plain regrade: {:.2} ms", t_rg.elapsed().as_secs_f64() * 1000.0);
            if let Some(fw) = &self.far_water {
                let sp: Vec<String> = fw.spans.iter().map(|s| format!("{}..{} slope {:.2}", s.x0, s.x1, s.slope)).collect();
                eprintln!("B220 far water #{:06x}: {}", fw.colour & 0xFF_FFFF, sp.join(", "));
            }
        }
        if self.async_shadow && (self.retint_job.is_some() || self.tint_fade < 1.0 || self.sky_far_raw.is_some()) {
            // The haze the running (or next) job bakes the far ground with is
            // the held band's (read in `retint_soft`); `self.haze_row` stays
            // matched to `self.sky` on screen until `publish_held_sky` swaps
            // both together and calls `mark_full()`. Even when `retint_job`
            // was idle on arrival, hold until `retint_soft()` finishes baking
            // `tinted_static` so the far band and ground never disagree across
            // the horizon line.
            self.sky_hold = Some(sky);
            self.sky_hold_far_raw = raw_strip;
            self.retint_soft();
            // (B269 r7: a band waits for a paint-over's own publish, as it waits for a job.)
            if !self.retint_pending() && self.rebuild_job.is_none() {
                self.publish_held_sky(false);
            }
            return;
        }
        self.sky_far_raw = raw_strip;
        self.apply_sky_now(sky, false);
        // The haze row moved, so the static layer must take it (B42): in sync
        // mode this is a whole-layer pass, in async mode a band job.
        self.retint_soft();
    }

    /// Put a band on screen for real, optionally keeping the previous one to
    /// ease from (B167 r2: the band eases in step with the ground).
    fn apply_sky_now(&mut self, sky: Framebuffer, ease: bool) {
        if std::env::var("PP_DEBUG").is_ok() {
            eprintln!("set_sky: published (ease {ease})");
        }
        // A new sky (clouds drift every 30 s, the light re-bakes) is a
        // whole-frame change (B30). B67: in the wallpaper the haze it feeds is
        // re-tinted a band at a time (each band damages itself), so the sky's own
        // change is the band alone.
        if self.async_shadow && self.sky.w == sky.w && self.sky.h == sky.h && sky.h > 0 {
            self.mark_rect(Rect::new(0, 0, sky.w as i32, sky.h as i32));
        } else {
            self.mark_full();
        }
        if ease {
            self.sky_prev = Some(std::mem::replace(&mut self.sky, sky));
        } else {
            self.sky_prev = None;
            self.sky = sky;
        }
        // B50: a new clean sky: the ending's sky objects go on top again.
        self.sky_clean = None;
        if self.ending.is_some() {
            self.bake_ending_sky();
        }
        self.resample_haze();
    }

    /// B167 r2/D157: publish a held band with the ground layer it belongs to.
    /// `ease` says the ground is about to crossfade, so the band keeps the one
    /// it replaces for the same crossfade.
    fn publish_held_sky(&mut self, ease: bool) {
        match self.sky_hold.take() {
            Some(held) => {
                self.sky_far_raw = self.sky_hold_far_raw.take();
                self.apply_sky_now(held, ease);
                // `apply_sky_now` re-tints nothing: the layer the job just
                // published already carries this band's haze.
            }
            // Nothing moved: a stale ease source would blend the band towards
            // a sky the frame is not going back to.
            None => {
                self.sky_hold_far_raw = None;
                self.sky_prev = None;
            }
        }
    }

    /// B50: the ending's sky (the swollen sun, the falling moon, the comet, the
    /// washes) is painted into the sky band itself, so it costs nothing per
    /// frame and changes only when the ending's slow clock ticks.
    fn bake_ending_sky(&mut self) {
        if self.sky.h == 0 {
            return;
        }
        let base = match self.sky_clean.take() {
            Some(b) => b,
            None => self.sky.clone(),
        };
        let mut fb = base.clone();
        if self.ending.is_some() {
            if let Some(ctx) = self.ending_ctx() {
                crate::ending::draw_sky(&mut fb, &ctx);
            }
            self.sky_clean = Some(base);
        }
        self.sky = fb;
    }

    /// B167 r2/D157: the tint the per-frame layers (the tree canopies) must be
    /// drawn with — the light the ground on screen is at, eased at the same pace
    /// the ground itself is. `self.tint` is the light *now*, which during a bake
    /// is a step (or three) ahead of what the frame is showing.
    fn shade_tint(&self) -> [f32; 3] {
        if self.tint_fade < 1.0 {
            let k = self.tint_fade;
            // Quantised: the tree layer caches its tinted palettes per grade,
            // and a fresh grade every frame would re-tint every canopy 45 times
            // for one step. 1/32 steps are below the palettes' own resolution.
            let q = |a: f32, b: f32| ((a + (b - a) * k) * 32.0).round() / 32.0;
            [
                q(self.tint_from[0], self.tint_shown[0]),
                q(self.tint_from[1], self.tint_shown[1]),
                q(self.tint_from[2], self.tint_shown[2]),
            ]
        } else if self.retint_job.is_some() {
            self.tint_shown
        } else {
            self.tint
        }
    }

    /// B183: the colour of the land actually drawn at the back of the map, per
    /// column, in this light but with no distance haze (the haze fades *into*
    /// the far plain, so it must not feed it). Ground pixels only (the trees,
    /// walls and water are what stands on it): the season's grass, the snow,
    /// the sand, the night grade. Heavily smoothed across x, so it is the
    /// country's colour, not one field's. `None` when nothing was drawn there.
    pub fn back_land_colour(&self) -> Option<Vec<Color>> {
        let reach = ((self.haze_depth() * 0.45) as usize).clamp(24, 200);
        self.land_colour_rows(reach, 6, 2)
    }

    /// B183: [`Self::back_land_colour`] over the first `reach` rows below the
    /// land line, smoothed `passes` times over `±r` 32-px buckets.
    fn land_colour_rows(&self, reach: usize, r: isize, passes: usize) -> Option<Vec<Color>> {
        let (w, h) = (self.width(), self.height());
        let sky_h = self.sky_h;
        if w == 0 || sky_h == 0 || sky_h >= h {
            return None;
        }
        let src = self.static_layer.px();
        if src.len() != w * h {
            return None;
        }
        let depth = self.static_layer.depth();
        let (y0, y1) = (sky_h + 2, (sky_h + reach).min(h));
        const BUCKET: usize = 32;
        let nb = w.div_ceil(BUCKET);
        let mut acc = vec![[0.0f32; 4]; nb];
        let lut = crate::light::lut(self.tint);
        let bulbs = &self.holiday.garland[..self.holiday.bulbs.max(1)];
        let cold = self.ground_cold();
        let night_blue = palette::rgb(0x18, 0x22, 0x3e);
        let (gdim, ggrey) = self.ground_night();
        let wm = &self.water_mask;
        for y in (y0..y1).step_by(4) {
            // Rows nearer the line count more: they are what meets the plain.
            let wy = 1.0 + 2.0 * (1.0 - (y - y0) as f32 / (y1 - y0).max(1) as f32);
            for x in (0..w).step_by(4) {
                let i = y * w + x;
                let c = src[i];
                if palette::alpha(c) != 0xFF {
                    continue;
                }
                let water = wm.get(i / 64).is_some_and(|b| b >> (i % 64) & 1 == 1);
                if water && is_waterish(c) {
                    continue;
                }
                let t = retint_px(
                    c,
                    depth.and_then(|d| d.get(i).copied()),
                    &lut,
                    bulbs,
                    0.0,
                    None,
                    HazeAir::default(),
                    cold,
                    night_blue,
                    gdim,
                    ggrey,
                    water,
                    false,
                );
                let a = &mut acc[x / BUCKET];
                a[0] += palette::r(t) as f32 * wy;
                a[1] += palette::g(t) as f32 * wy;
                a[2] += palette::b(t) as f32 * wy;
                a[3] += wy;
            }
        }
        if acc.iter().all(|a| a[3] <= 0.0) {
            return None;
        }
        // Fill the empty buckets (the map's back corners, a lake) from the
        // nearest filled ones, then smooth over ~±400 px.
        let mut col: Vec<Option<[f32; 3]>> =
            acc.iter().map(|a| (a[3] > 0.0).then(|| [a[0] / a[3], a[1] / a[3], a[2] / a[3]])).collect();
        let mut last = None;
        for c in col.iter_mut() {
            match c {
                Some(v) => last = Some(*v),
                None => *c = last,
            }
        }
        last = None;
        for c in col.iter_mut().rev() {
            match c {
                Some(v) => last = Some(*v),
                None => *c = last,
            }
        }
        let mut v: Vec<[f32; 3]> = col.into_iter().map(|c| c.unwrap_or([0.0; 3])).collect();
        for _ in 0..passes {
            let prev = v.clone();
            for (i, out) in v.iter_mut().enumerate() {
                let mut s = [0.0f32; 3];
                let mut n = 0.0;
                for k in -r..=r {
                    let j = (i as isize + k).clamp(0, nb as isize - 1) as usize;
                    for ch in 0..3 {
                        s[ch] += prev[j][ch];
                    }
                    n += 1.0;
                }
                *out = [s[0] / n, s[1] / n, s[2] / n];
            }
        }
        // Per column: linear between bucket centres.
        let mut out = Vec::with_capacity(w);
        for x in 0..w {
            let f = (x as f32 - BUCKET as f32 / 2.0) / BUCKET as f32;
            let i0 = (f.floor().max(0.0) as usize).min(nb - 1);
            let i1 = (i0 + 1).min(nb - 1);
            let t = (f - i0 as f32).clamp(0.0, 1.0);
            let ch = |c: usize| (v[i0][c] + (v[i1][c] - v[i0][c]) * t).clamp(0.0, 255.0) as u8;
            out.push(palette::rgb(ch(0), ch(1), ch(2)));
        }
        Some(out)
    }

    /// B183: recolour the band's far plain (the strip of distant ground the
    /// backdrop paints between its treeline and the land line) so it is the
    /// same country as the back of the map: its hue and value come from
    /// [`Self::back_land_colour`], its texture (the mottle, the far fields,
    /// the treeline's darker crowns) stays the band's own, as relative light
    /// and dark. The strip goes fully to the land's colour at the land line and
    /// eases out above its top over a ragged, wandering edge, so neither the
    /// strip's top nor its bottom is a straight line of different hue (the owner,
    /// 2026-11-18: "I shouldn't be able to see a clear graphical divide").
    fn refresh_far_shadow_top(&mut self) {
        let (w, hy) = (self.width(), self.sky_h as i32);
        if !self.far_plain_regrade || w == 0 || hy < 8 {
            self.far_shadow_top.clear();
            return;
        }
        if self.horizon == Horizon::Coast {
            if self.sky_far_raw.is_none() {
                self.far_shadow_top.clear();
                return;
            }
            let base = hy as f32 * 0.58;
            let amp = hy as f32 * 0.06;
            self.far_shadow_top.resize(w, 0.0);
            for (x, top) in self.far_shadow_top.iter_mut().enumerate() {
                let wob = (smooth1(x as f32 / 90.0, 0xC0A5) - 0.5) * amp;
                *top = (base + wob).clamp(0.0, (hy - 1) as f32);
            }
            return;
        }
        if self.far_land.is_none() {
            self.far_shadow_top.clear();
            return;
        }
        let fg = crate::horizon::far_ground_h(hy).min(hy - 1).max(1);
        let y_top = hy - fg;
        let ext = (fg / 2).max(4);
        let y_from = (y_top - ext).max(0);
        self.far_shadow_top.resize(w, 0.0);
        for (x, top) in self.far_shadow_top.iter_mut().enumerate() {
            let wob = (smooth1(x as f32 / 70.0, 0xB183) - 0.5) * 0.9
                + (smooth1(x as f32 / 17.0, 0xB184) - 0.5) * 0.35;
            *top = ((y_from as f32) - (ext as f32) * wob).clamp(0.0, (hy - 1) as f32);
        }
    }

    fn regrade_far_plain(&mut self, sky: &mut Framebuffer) {
        if sky.h != self.sky_h || sky.w != self.width() || sky.h < 8 {
            self.far_water = None;
            self.refresh_far_shadow_top();
            return;
        }
        if !self.far_plain_regrade {
            self.far_water = None;
            self.refresh_far_shadow_top();
            return;
        }
        // B302: a coast's band *is* the sea, so the water that meets the line
        // carries on into it. The map's sea fades into the water's own colour
        // (`far_water`) and the band's lowest rows are painted with the same
        // colour, so the sea runs across the land line with no band and no step
        // at any light. At night the sky's sea was much darker than the map's,
        // and the sea under the horizon read as a flat band with a hard edge
        // (the islands and lagoon night sheets).
        if self.horizon == Horizon::Coast {
            if self.rebuild_job.is_none() {
                self.far_water = self
                    .find_far_water()
                    .map(|(lit, spans)| FarWater { colour: lit, lit, spans, cols: Vec::new() });
            }
            self.far_water = self.far_water.take().map(|mut fw| {
                let air = self.haze_air;
                let wx = &self.weather;
                let murk = (wx.fog.clamp(0.0, 1.0) + 0.6 * wx.rain.clamp(0.0, 1.0) + 0.5 * wx.dust.clamp(0.0, 1.0))
                    .clamp(0.0, 1.0);
                // The sea's own colour with a breath of the air, not a river
                // dissolving into a far plain: a coast's water is water all the
                // way to the line. At night the air is darker than the sea, so
                // it takes almost none of it — mixing it in darkened the water
                // into the very band this fixes.
                let luma = |c: Color| {
                    0.2 * palette::r(c) as f32 + 0.7 * palette::g(c) as f32 + 0.1 * palette::b(c) as f32
                };
                let k = if air == 0xFFFF_FFFF {
                    0.0
                } else if luma(air) >= luma(fw.lit) {
                    0.24 + 0.5 * murk
                } else {
                    0.06 + 0.5 * murk
                };
                fw.colour = palette::mix(fw.lit, air, k.clamp(0.0, 1.0));
                fw
            });
            if let Some(fw) = &self.far_water {
                paint_coast_sea(fw, sky);
            }
            self.refresh_far_shadow_top();
            return;
        }
        // A static layer part-way through a redraw (B76) holds half a map: keep
        // the colours of the last whole one until it is done.
        if self.rebuild_job.is_none() {
            if let Some(land) = self.back_land_colour() {
                // The land right at the line, more local: the strip's bottom
                // meets *this* (a snowy plateau at the back of the map, a field,
                // a wood's floor), while its top is the country's broader colour.
                let near = self.land_colour_rows(28, 3, 1).unwrap_or_else(|| land.clone());
                self.far_land = Some((land, near));
            }
            // B220: the rivers and lakes that cross the line, and their water.
            self.far_water = self
                .find_far_water()
                .map(|(lit, spans)| FarWater { colour: lit, lit, spans, cols: Vec::new() });
        }
        {
            // B220: the far water's colour in this band's air and weather (the
            // same murk the far plain takes below), so the map's water fades
            // into exactly what the band's bottom row is painted with.
            let air = self.haze_air;
            let wx = &self.weather;
            let murk = (wx.fog.clamp(0.0, 1.0) + 0.6 * wx.rain.clamp(0.0, 1.0) + 0.5 * wx.dust.clamp(0.0, 1.0))
                .clamp(0.0, 1.0);
            if let Some(fw) = self.far_water.as_mut() {
                fw.colour = far_water_colour(fw.lit, air, 0.60 * murk);
            }
        }
        let Some((land, near)) = self.far_land.as_ref() else { return };
        if land.len() != sky.w {
            return;
        }
        let (w, hy) = (sky.w, sky.h as i32);
        let fg = crate::horizon::far_ground_h(hy).min(hy - 1).max(1);
        let y_top = hy - fg;
        // The ragged edge above the strip: up to half a strip into the hills'
        // feet, wandering along x.
        let ext = (fg / 2).max(4);
        let y_from = (y_top - ext).max(0);
        let air = self.haze_air;
        // Fog, rain and dust hang in the distance: the same murk the land's own
        // haze thickens with (`haze_profile`) pulls the whole plain towards the
        // air, so the land fades into a misty plain on a foggy day, not into a
        // clear one.
        let wx = &self.weather;
        let murk = (wx.fog.clamp(0.0, 1.0) + 0.6 * wx.rain.clamp(0.0, 1.0) + 0.5 * wx.dust.clamp(0.0, 1.0))
            .clamp(0.0, 1.0);
        let mist = 0.60 * murk;
        let lum = |c: Color| 0.30 * palette::r(c) as f32 + 0.59 * palette::g(c) as f32 + 0.11 * palette::b(c) as f32;
        // B269: every row is its own (14 ms of them on three heads), so a few threads share them. This
        // runs when the sky or the light moves, not per frame.
        let regrade_row = |y: i32, px: &mut [Color]| {
            let row = 0usize;
            // The row's own mean light, so a pixel's texture is its light
            // relative to the row.
            let mut m = 0.0f32;
            for x in (0..w).step_by(4) {
                m += lum(px[row + x]);
            }
            let m = (m / w.div_ceil(4) as f32).max(1.0);
            let u = ((y - y_top) as f32 / fg as f32).clamp(-1.0, 1.0);
            // B268: reach 100% land regrade, `near`, and zero sky-air shift by
            // `u = 0.14` (after the 21+ px ragged hill-foot transition above),
            // and softly dissolve raw backdrop grain (`q`) to 1.0 over `u = 0.15..1.0`,
            // so the 40 rows above the land line match the hazed near ground.
            let u_hi = (u.max(0.0) / 0.14).min(1.0);
            let tex_fade = if u > 0.15 {
                let f = ((u - 0.15) / 0.85).clamp(0.0, 1.0);
                1.0 - f * f * (3.0 - 2.0 * f)
            } else {
                1.0
            };
            for x in 0..w {
                let wgt = if y >= y_top {
                    // In the strip: most of the way at its top, all of it well above the line.
                    let t = u_hi;
                    0.72 + 0.28 * t * t * (3.0 - 2.0 * t)
                } else {
                    // Above it: a soft, wandering edge into the hills' feet.
                    let wob = (smooth1(x as f32 / 70.0, 0xB183) - 0.5) * 0.9
                        + (smooth1(x as f32 / 17.0, 0xB184) - 0.5) * 0.35;
                    let t = (((y - y_from) as f32 / ext as f32) + wob).clamp(0.0, 1.0);
                    0.72 * t * t * (3.0 - 2.0 * t)
                };
                if wgt <= 0.004 {
                    continue;
                }
                let c = px[row + x];
                if c == TRANSPARENT {
                    continue;
                }
                let q_raw = (lum(c) / m).clamp(0.55, 1.35);
                let q = 1.0 + (q_raw - 1.0) * tex_fade;
                let b = (u_hi * u_hi).min(1.0);
                let l = palette::mix(land[x], near[x], b);
                let sc = |v: u8| (v as f32 * q).round().clamp(0.0, 255.0) as u8;
                let mut t = palette::rgb(sc(palette::r(l)), sc(palette::g(l)), sc(palette::b(l)));
                // Distance sky-air fades out right at the hills' feet so the
                // plain meets the near ground at the same temperature/value;
                // weather murk (`mist`) stays uniform down to the line.
                let far = ((0.14 - u.max(0.0)) / 0.14).clamp(0.0, 1.0) * 0.16;
                let k = far + mist * (1.0 - far);
                if air != 0xFFFF_FFFF && k > 0.0 {
                    t = palette::mix(t, air, k);
                }
                px[row + x] = (c & 0xFF00_0000) | (palette::mix(c, t, wgt) & 0x00FF_FFFF);
            }
        };
        let rows = &mut sky.px_mut()[y_from as usize * w..hy as usize * w];
        let n = crate::par::Pool::default_threads();
        let per = ((hy - y_from).max(1) as usize).div_ceil(n);
        std::thread::scope(|sc| {
            for (k, band) in rows.chunks_mut(per * w).enumerate() {
                let regrade_row = &regrade_row;
                let mut draw = move || {
                    for (y, px) in band.chunks_mut(w).enumerate() {
                        regrade_row(y_from + (k * per + y) as i32, px);
                    }
                };
                if (k + 1) * per >= (hy - y_from) as usize {
                    draw(); // the last band: here
                } else {
                    sc.spawn(draw);
                }
            }
        });
        // B220: the rivers run on across the far plain to the hills.
        if let Some(fw) = self.far_water.as_mut() {
            paint_far_water(fw, sky, air);
        }
        self.refresh_far_shadow_top();
    }

    /// B220: the band columns whose bottom row is the far river's water.
    fn far_water_cols(&self) -> &[bool] {
        self.far_water.as_ref().map_or(&[], |f| f.cols.as_slice())
    }

    /// B220: where open water crosses the land line (the first rows of the
    /// map under it), which way each river runs there, and the colour of that
    /// water in this light with no haze. `None` when no water reaches the line.
    fn find_far_water(&self) -> Option<(Color, Vec<FarSpan>)> {
        let (w, h) = (self.width(), self.height());
        let sky_h = self.sky_h;
        const TRACK: usize = 48;
        if w == 0 || sky_h == 0 || sky_h + TRACK + 4 >= h {
            return None;
        }
        let src = self.static_layer.px();
        if src.len() != w * h || self.water_mask.len() * 64 < w * h {
            return None;
        }
        let open = |i: usize| self.on_water(i) && palette::alpha(src[i]) == 0xFF && is_waterish(src[i]);
        // Runs of open water along one row; foam and glints of a few px do
        // not split a river.
        let runs = |y: usize| -> Vec<(i32, i32)> {
            let mut out: Vec<(i32, i32)> = Vec::new();
            let row = y * w;
            let mut x = 0;
            while x < w {
                if !open(row + x) {
                    x += 1;
                    continue;
                }
                let a = x;
                while x < w && open(row + x) {
                    x += 1;
                }
                match out.last_mut() {
                    Some(l) if a as i32 - l.1 <= 6 => l.1 = x as i32,
                    _ => out.push((a as i32, x as i32)),
                }
            }
            out.retain(|r| r.1 - r.0 >= 6);
            out
        };
        let y0 = sky_h + 2;
        // One river split at the line by a bridge, a jetty or a sandbar is
        // still one river: join runs whose gap is small next to them.
        let mut line: Vec<(i32, i32)> = Vec::new();
        for r in runs(y0) {
            match line.last_mut() {
                Some(l) if r.0 - l.1 <= 48.max((l.1 - l.0).max(r.1 - r.0) / 2) => l.1 = r.1,
                _ => line.push(r),
            }
        }
        let mut spans = Vec::new();
        for (a, b) in line {
            let c0 = (a + b) as f32 / 2.0;
            let wd = (b - a) as f32;
            let (mut c, mut got) = (c0, 0usize);
            for k in [12usize, 24, 36, TRACK] {
                let near = runs(y0 + k).into_iter().map(|r| (r.0 + r.1) as f32 / 2.0).min_by(|p, q| {
                    (p - c).abs().partial_cmp(&(q - c).abs()).unwrap_or(std::cmp::Ordering::Equal)
                });
                match near {
                    Some(c2) if (c2 - c).abs() < wd.max(12.0) => {
                        c = c2;
                        got = k;
                    }
                    _ => break,
                }
            }
            let slope = if got > 0 { ((c - c0) / got as f32).clamp(-3.0, 3.0) } else { 0.0 };
            spans.push(FarSpan { x0: a, x1: b, slope });
        }
        if spans.is_empty() {
            return None;
        }
        // The water itself, lit as the layer is (no haze).
        let lut = crate::light::lut(self.tint);
        let bulbs = &self.holiday.garland[..self.holiday.bulbs.max(1)];
        let cold = self.ground_cold();
        let night_blue = palette::rgb(0x18, 0x22, 0x3e);
        let (gdim, ggrey) = self.ground_night();
        let depth = self.static_layer.depth();
        let mut acc = [0.0f64; 4];
        for sp in &spans {
            for y in (y0..y0 + 24).step_by(2) {
                for x in (sp.x0.max(0) as usize..(sp.x1 as usize).min(w)).step_by(2) {
                    let i = y * w + x;
                    if !open(i) {
                        continue;
                    }
                    let t = retint_px(
                        src[i],
                        depth.and_then(|d| d.get(i).copied()),
                        &lut,
                        bulbs,
                        0.0,
                        None,
                        HazeAir::default(),
                        cold,
                        night_blue,
                        gdim,
                        ggrey,
                        true,
                        false,
                    );
                    acc[0] += palette::r(t) as f64;
                    acc[1] += palette::g(t) as f64;
                    acc[2] += palette::b(t) as f64;
                    acc[3] += 1.0;
                }
            }
        }
        if acc[3] <= 0.0 {
            return None;
        }
        let ch = |k: usize| (acc[k] / acc[3]).round().clamp(0.0, 255.0) as u8;
        Some((palette::rgb(ch(0), ch(1), ch(2)), spans))
    }

    /// Re-derive the per-column fade colour from the sky's bottom row.
    ///
    /// The target is that pixel *exactly* (B42b): the backdrop already paints a
    /// distant meadow/forest floor at the bottom of the band, so the ground that
    /// fades into it lands on a colour the world is really made of. Pulling it
    /// half-way to the raw air colour is what turned the far map orange at dusk.
    fn resample_haze(&mut self) {
        self.haze_row.clear();
        if self.sky_h == 0 || self.sky.h == 0 {
            return;
        }
        self.haze_row = haze_row_skip(&self.sky, self.far_water_cols());
    }

    /// B167 r2/D157: the same haze row, sampled from a band that is not on
    /// screen yet. A band that arrives while the ground is still baking is held
    /// off screen, but the job that bakes that ground must fade its far rows
    /// into the *new* sky, or the horizon keeps the previous light's colour and
    /// the land line shows anyway. So the haze follows the held band now; the
    /// pixels it feeds are the same ones the band will replace at the publish.
    fn resample_haze_of(&mut self, sky: &Framebuffer) {
        if self.sky_h == 0 || sky.h != self.sky_h {
            return;
        }
        self.haze_row = haze_row_skip(sky, self.far_water_cols());
    }

    /// Which horizon treatment this world got (D64).
    pub fn horizon(&self) -> Horizon {
        self.horizon
    }

    /// The air colour beyond the horizon (B42). The sky is the authority: the
    /// caller hands over the same colour the backdrop hazes its hills towards,
    /// so the far ground dissolves into them exactly.
    pub fn set_horizon_air(&mut self, air: Color) {
        if air != self.haze_air {
            self.haze_air = air;
            self.regrade_current_sky();
            self.retint_soft();
        }
    }

    /// B269: a new band is coming (`set_sky`) in a frame or two: until then nothing re-grades the
    /// one it replaces. Only where the passes are sliced: there a re-graded band waits for the
    /// ground's re-tint anyway, which the new band restarts.
    pub fn hold_regrade(&mut self) {
        self.regrade_held = true;
    }

    /// Are the heavy passes sliced over frames (the wallpaper's way)?
    pub fn async_shadow(&self) -> bool {
        self.async_shadow
    }

    /// B255: re-grade the current sky band's far plain (from its saved raw
    /// strip) and resample `haze_row` whenever light, air, weather or static
    /// ground changed after `set_sky` ran.
    fn regrade_current_sky(&mut self) {
        if self.regrade_held && self.async_shadow {
            return;
        }
        if self.sky_h == 0 || self.sky.h != self.sky_h || self.sky.w != self.width() || self.sky.h < 8 {
            return;
        }
        if self.sky_far_raw.is_none() && self.sky_hold_far_raw.is_none() {
            return;
        }
        self.far_tint = self.tint;
        self.far_grade = self.ground_night();
        if self.async_shadow {
            if let Some(mut held) = self.sky_hold.take() {
                if let Some(raw) = &self.sky_hold_far_raw {
                    raw.restore(&mut held);
                }
                self.regrade_far_plain(&mut held);
                self.sky_hold = Some(held);
                return;
            }
            let mut held = self.sky_clean.clone().unwrap_or_else(|| self.sky.clone());
            if let Some(raw) = &self.sky_far_raw {
                raw.restore(&mut held);
            }
            self.regrade_far_plain(&mut held);
            self.sky_hold_far_raw = self.sky_far_raw.clone();
            self.sky_hold = Some(held);
            return;
        }
        if self.ending.is_some() {
            if let Some(mut clean) = self.sky_clean.take() {
                if let Some(raw) = &self.sky_far_raw {
                    raw.restore(&mut clean);
                }
                self.regrade_far_plain(&mut clean);
                self.sky = clean;
                self.bake_ending_sky();
                self.resample_haze();
                self.mark_full();
                return;
            }
        }
        let mut sky = std::mem::replace(&mut self.sky, Framebuffer::new(0, 0));
        if let Some(raw) = &self.sky_far_raw {
            raw.restore(&mut sky);
        }
        self.regrade_far_plain(&mut sky);
        self.sky = sky;
        self.resample_haze();
        self.mark_full();
    }

    /// B183: whether a new band's far plain is recoloured from the land at the
    /// back of the map (default on). Tests that read the haze, or the band's
    /// ease, through one flat band colour turn it off.
    pub fn set_far_plain_regrade(&mut self, on: bool) {
        if self.far_plain_regrade != on {
            self.far_plain_regrade = on;
            self.regrade_current_sky();
            self.retint_soft();
        }
    }

    /// B183: the colour a wall, roof or prop in the distance haze fades to: the
    /// sky's air light (`set_horizon_air`), not the far plain's ground colour.
    /// B220: and open water fades to the far water's colour (the river's own
    /// water in the distance), not to the far plain's sand or grass, so a
    /// river leaving the map runs on into the band instead of vanishing.
    fn solid_air(&self) -> HazeAir {
        HazeAir {
            solid: (self.haze_air != 0xFFFF_FFFF).then_some(self.haze_air),
            water: self.far_water.as_ref().map(|f| f.colour),
        }
    }

    /// B183 probe: the per-column colour the far ground fades into.
    pub fn haze_row(&self) -> &[Color] {
        &self.haze_row
    }

    /// The air colour behind this world's horizon.
    pub fn horizon_air(&self) -> Color {
        self.haze_air
    }

    /// B109c: the distance haze the static layer is baked with, per pixel
    /// (0 = clear, 1 = fully the air colour). A tool's proof that a hill is no
    /// longer hazed by the far rows it reaches into.
    /// B162 probe: at the frame's centre column, what the top of the drawn
    /// world looks like — sky pixel vs static-layer pixel (alpha and colour)
    /// and the haze amount, row by row, so the frame's seam can be named.
    /// B162 probe: a kit sprite's (w, h, ox, oy, foot).
    pub fn kit_sprite_dbg(&self, i: usize) -> Option<(usize, usize, i32, i32, [f32; 4])> {
        self.kit.get(i).map(|k| (k.w, k.h, k.ox, k.oy, k.foot))
    }

    /// B243 round 5 probe: one column of the static layer, rows `y0..y1`:
    /// sky, static colour and tag, the haze amount there, and the tinted
    /// layer's colour (what the frame shows before the movers).
    pub fn column_probe(&self, x: i32, y0: i32, y1: i32) -> String {
        let mut out = String::new();
        let w = self.width();
        let prof = self.haze_profile();
        for y in y0.max(0)..y1.min(self.height() as i32) {
            let i = y as usize * w + x as usize;
            let c = self.static_layer.px().get(i).copied().unwrap_or(0);
            let t = self.tinted_static.px().get(i).copied().unwrap_or(0);
            let sk = self.sky.px().get(i).copied().unwrap_or(0);
            let hz = self.haze_elev.amount(&self.haze_prof, x as usize, y as usize);
            out.push_str(&format!(
                "  row {y}: sky#{:06x} static#{:06x}(a{:02x}) tinted#{:06x}(a{:02x}) row-haze{:.2} px-haze{hz:.2}\n",
                sk & 0xFF_FFFF,
                c & 0xFF_FFFF,
                palette::alpha(c),
                t & 0xFF_FFFF,
                palette::alpha(t),
                prof.get(y as usize).copied().unwrap_or(0.0)
            ));
        }
        out
    }

    pub fn horizon_probe(&self, x: i32) -> String {
        let mut out = String::new();
        let w = self.width();
        let sky = self.sky.px();
        let st = self.static_layer.px();
        let prof = self.haze_profile();
        for y in [180, 220, 240, 248, 250, 251, 252, 254, 260, 280, 320, 400, 430, 434, 450, 520] {
            if y >= self.height() {
                continue;
            }
            let i = y as usize * w + x as usize;
            let s = sky.get(i).copied().unwrap_or(0);
            let c = st.get(i).copied().unwrap_or(0);
            let alpha = palette::alpha(c);
            out.push_str(&format!(
                "  row {y}: sky#{:06x} static#{:06x}(a{alpha}) haze{:.2}\n",
                s,
                c & 0x00FF_FFFF,
                prof.get(y).copied().unwrap_or(0.0)
            ));
        }
        out
    }

    pub fn haze_amounts(&self) -> Vec<f32> {
        let (w, h) = (self.width(), self.height());
        let profile = self.haze_profile();
        let mut out = vec![0.0f32; w * h];
        for y in 0..h {
            if profile.get(y).copied().unwrap_or(0.0) <= 0.0 {
                continue;
            }
            for x in 0..w {
                out[y * w + x] = self.haze_elev.amount(&profile, x, y);
            }
        }
        out
    }

    /// B109c: the elevation the haze reads at each pixel, in px above the plain.
    pub fn haze_elevation(&self) -> Vec<f32> {
        let (w, h) = (self.width(), self.height());
        let mut out = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                out[y * w + x] = self.haze_elev.at(x, y);
            }
        }
        out
    }

    /// Store the light without rebuilding anything (B34: at startup the first
    /// `set_light` used to re-rasterise the whole layer just to change the
    /// window glow, and then the city arrived and did it again).
    pub fn set_light_state_quiet(&mut self, ls: LightState) {
        let ls = self.graded(ls);
        self.light = ls;
        self.sync_water_glint();
        self.tint = ls.ambient;
        self.glow = ls.glow.clamp(0.0, 1.0);
    }

    pub fn set_light_quiet(&mut self, tint: [f32; 3], glow: f32) {
        self.raw_ambient = tint;
        let tint = match &self.theme_live {
            Some(l) => crate::theme::grade(l.look.theme, tint, glow),
            None => tint,
        };
        self.tint = tint;
        self.light.ambient = tint;
        self.glow = glow.clamp(0.0, 1.0);
        self.light.glow = self.glow;
        self.people_sprites.retint(tint);
    }

    /// Store the static fixtures without rebuilding (the next
    /// `set_city_with_sprites` rebuild paints them).
    pub fn set_fixtures_quiet(&mut self, f: crate::rail::Fixtures) {
        self.fixtures = f;
        self.rebuild_planting();
    }

    /// Ambient tint and window glow: everything except the direction of the
    /// light. Kept for the tools and the tests that only care about the hour's
    /// colour; [`Self::set_light_state`] is the full model.
    pub fn set_light(&mut self, tint: [f32; 3], glow: f32) {
        let ls = LightState {
            ambient: tint,
            glow,
            ..self.light
        };
        self.set_light_state(ls);
    }

    /// The whole light model (D74): sun and moon positions, sky ambient, window
    /// glow and cloud cover, in one call. Cheap when nothing moved — the tinted
    /// layer, the window glow and the cast shadows each have their own gate.
    pub fn set_light_state(&mut self, ls: LightState) {
        let ls = self.graded(ls);
        let tint_changed = (0..3).any(|i| (ls.ambient[i] - self.tint[i]).abs() > 0.004);
        let glow_changed = (ls.glow - self.glow).abs() > 0.04;
        // B58b item 7: the windows follow the clock, so a new half hour at night
        // is a new lit pattern (the re-bake is a rare, ~20 ms event).
        let hour_changed = ls.glow > 0.12
            && self.glow > 0.12
            && (ls.hour - self.light.hour).abs() > 0.5;
        let was = caster_key(&self.light);
        let now = caster_key(&ls);
        let caster_changed = was.is_none() != now.is_none()
            || was
                .zip(now)
                .map(|(a, b)| {
                    // ~6° of azimuth, or a degree of altitude: below that the
                    // shadows move by a pixel or two and the bake is wasted.
                    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
                    dx * dx + dy * dy > 0.01 || (a.2 - b.2).abs() > 1.0
                })
                .unwrap_or(false);
        // B136: the moon rising or a cloud deck closing re-grades the night ground.
        let (g0, g1) = (self.ground_night(), ground_night_of(&ls.ambient, &ls));
        let grade_changed = (g0.0 - g1.0).abs() > 0.012 || (g0.1 - g1.1).abs() > 0.012;
        let stale = self.field_dirty || self.haze_gen != self.shadow_gen;
        let landforms_moved = caster_changed && !self.landforms.is_empty();
        self.light = ls;
        self.tint = ls.ambient;
        self.glow = ls.glow.clamp(0.0, 1.0);
        self.light.glow = self.glow;
        let fg = self.ground_night();
        // B207 r3: or the far plain's light moved a long way since it was graded
        // (the night grade alone can, with the tint standing still).
        let far_moved = (0..3).any(|i| (self.far_tint[i] - self.tint[i]).abs() > 0.03)
            || (fg.0 - self.far_grade.0).abs() > 0.03
            || (fg.1 - self.far_grade.1).abs() > 0.03;
        // B57: the cloud shadows are the same multiply as the cast ones, so all
        // they need is the relative strength; a deck (or no caster) turns them
        // off entirely.
        let lit = ls.caster().map(|c| c.strength).unwrap_or(0.0);
        let cloud_lit = ls.cloud_caster().map(|c| c.strength).unwrap_or(0.0);
        // A cloud's shadow blocks the *whole* direct beam, but `caster().strength`
        // has already been faded by the average cover (that is what makes a grey
        // day's building shadows soft). Compensate, so standing under a cumulus
        // reads as shade on a sunny day rather than as a slightly duller sunny
        // day: the ratio is the cover's own attenuation, inverted.
        let attenuation = (1.0 - 0.72 * ls.cloud.clamp(0.0, 1.0)).max(0.15);
        self.cloud_k = if self.cloud_shadows && self.clouds.cast && lit > 0.02 && cloud_lit > 0.02 {
            (0.95 * cloud_lit / lit / attenuation).clamp(0.0, 2.6)
        } else {
            0.0
        };
        // One multiply table for the weather, at the strength a cloud's own
        // shadow needs (see the note above).
        self.cloud_lut = if self.cloud_k > 0.002 {
            // The *absolute* strength is the occasional shadow's: 0.9 of a clear
            // noon. What `cloud_k` compensates for never enters the table.
            ShadowLut::new(ls.shadow_mult(), (lit * self.cloud_k).clamp(0.0, 1.0))
        } else {
            ShadowLut::none()
        };
        if landforms_moved {
            self.rebake_landforms();
        }
        if caster_changed || stale || self.shadow_lut_stale(&ls) {
            if self.async_shadow {
                self.request_shadow_bake();
            } else {
                self.rebake_shadow();
            }
        }
        // The shadows are drawn per frame from the light, so a moving sun needs
        // nothing re-baked — only a frame, since the shadows have moved on it.
        if !self.clouds.is_empty() {
            let off = crate::clouds::Clouds::shift(&ls, CLOUD_OFFSET_PROBE);
            if off != self.cloud_off {
                self.cloud_off = off;
                self.mark_full();
            }
        }
        let tint_changed = tint_changed || grade_changed;
        if !tint_changed && !glow_changed && !hour_changed {
            return;
        }
        // B99: the fog stands in the same light as the city (dark at night).
        if self.ambient.set_air(self.sky_h, self.tint) {
            let h = self.ambient.rows_height();
            if h > 0 {
                self.ambient.rebuild_rows(h);
            }
        }
        if std::env::var("PP_DEBUG").is_ok() {
            eprintln!("mark_full: set_light");
        }
        if !self.async_shadow {
            self.mark_full();
        }
        // B72 (D78): a window is no longer part of the static layer's build. A
        // change in the hour or in the sky's darkness switches the panes that
        // cross their own threshold, a few dozen pixels each — never the whole
        // facade, and never a re-rasterisation of the city.
        if glow_changed || hour_changed {
            self.refresh_windows(None);
        }
        if glow_changed && !hour_changed {
            self.mark_full();
        }
        // B67: a tint step alone is a re-tint a band at a time.
        if tint_changed || far_moved {
            self.regrade_current_sky();
        }
        self.retint_soft();
        self.life.retint(self.tint);
        self.people_sprites.retint(self.tint);
        self.refresh_people_lamps();
    }

    /// B46d: re-bake the landform sprites for the caster in force and dirty
    /// their rectangles. The facets are lit by the same caster the cast shadows
    /// use (D74), so a sun that has moved a few degrees turns the lit and shade
    /// faces; below the caster's own change threshold nothing is redone.
    pub fn rebake_landforms(&mut self) {
        let t0 = Instant::now();
        let sun = crate::landform::Sun::from_caster(self.light.caster());
        let bounds = self.static_layer.bounds();
        for lf in self.landforms.iter_mut() {
            let old = lf.bounds(&self.cam);
            lf.relight(&sun);
            let r = old.union(&lf.bounds(&self.cam)).intersect(&bounds);
            if !r.is_empty() {
                self.dirty.push(r);
            }
        }
        self.landform_ms = t0.elapsed().as_secs_f64() * 1000.0;
    }

    /// Cost of the last landform re-bake, in ms.
    pub fn landform_ms(&self) -> f64 {
        self.landform_ms
    }

    /// The light model in force.
    pub fn light_state(&self) -> LightState {
        // B243: the caller's own ambient, not the theme's grade of it.
        if self.theme_live.is_some() {
            return LightState { ambient: self.raw_ambient, ..self.light };
        }
        self.light
    }

    /// B167: CPU the last sliced re-tint took in total, in ms.
    pub fn retint_ms(&self) -> f64 {
        self.retint_ms
    }

    /// Cost of the last shadow bake, in ms.
    pub fn shadow_ms(&self) -> f64 {
        self.shadow_ms
    }

    /// Does the stored shadow multiply no longer match the light's strength?
    fn shadow_lut_stale(&self, ls: &LightState) -> bool {
        let want = ls.caster().map(|c| c.strength).unwrap_or(0.0);
        (want - self.shadow_strength).abs() > 0.02
    }

    /// B68: poles and signs are thinner than a field sample, so their shadows are
    /// lines laid straight onto the plane.
    fn stamp_street_posts(&self, plane: &mut Vec<u8>) {
        if let Some(c) = self.light.caster() {
            let mut posts = Vec::new();
            for &(x, y) in &self.street.lamps {
                let (f, h) = crate::street::pole_foot(&self.cam, &self.map, 0, x, y);
                posts.push((f.0, f.1, h));
            }
            for (&(x, y), _) in &self.street.signs {
                let (f, h) = crate::street::pole_foot(&self.cam, &self.map, 1, x, y);
                posts.push((f.0, f.1, h));
            }
            for &(x, y) in &self.street.lights {
                let (f, h) = crate::street::pole_foot(&self.cam, &self.map, 2, x, y);
                posts.push((f.0, f.1, h));
            }
            crate::shadow::stamp_posts(plane, &self.static_layer, &c, &posts);
            // B136: hedges, rail fences and dry-stone walls round the fields.
            let mut edges = Vec::new();
            crate::terrain::field_edge_posts(&self.map, &self.cam, &mut edges);
            // B136b: a lot's own fence, wall or hedge is in the height field
            // (`HeightField::rebuild`), so the bake casts it like any other
            // standing thing.
            crate::shadow::stamp_posts_w(plane, &self.static_layer, &c, &edges);
        }
    }

    /// Rebuild the height field if the city moved, then re-march the shadows and
    /// start a crossfade to them (B60: the light moves continuously, so a bake
    /// every minute must not step).
    pub fn rebake_shadow(&mut self) {
        // A rebuild of the field cut short leaves it half made.
        self.field_dirty |= self.shadow_job.take().is_some_and(|j| j.prep.is_some());
        self.shadow_again = false;
        let t0 = Instant::now();
        if self.field_dirty {
            self.field
                .rebuild(&self.draw_map, &self.buildings, &self.city, &self.kit);
            stamp_landforms(&mut self.field, &self.landforms);
            self.field_dirty = false;
        }
        let t_field = t0.elapsed().as_secs_f64() * 1000.0;
        let strength = self.light.caster().map(|c| c.strength).unwrap_or(0.0);
        let mut mask = std::mem::take(&mut self.shadow_mask);
        // A caster too weak to read (a thin moon under cloud) costs nothing: the
        // frame goes back to full ambient rather than paying for a march — under
        // 10 % strength the darkening would be under 4 %, i.e. invisible.
        let (mut t_mask, mut t_screen) = (0.0, 0.0);
        let mut plane = self.spare_plane();
        if strength > 0.10 {
            let tm = Instant::now();
            let caster = crate::shadow::bake_mask(&self.field, &self.light, &mut mask).expect("strength > 0");
            let ceil = crate::shadow::bake_ceil(&self.field, &caster);
            t_mask = tm.elapsed().as_secs_f64() * 1000.0;
            let ts = Instant::now();
            crate::shadow::bake_screen(
                &self.static_layer,
                &self.cam,
                &self.field,
                &mask,
                &caster,
                &ceil,
                &mut plane,
                self.static_row0().min(self.static_layer.h),
            );
            t_screen = ts.elapsed().as_secs_f64() * 1000.0;
        } else {
            plane.fill(0);
        }
        self.stamp_street_posts(&mut plane);
        self.haze_fade_shadows(&mut plane);
        self.shadow_mask = mask;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if std::env::var("CITYLIVE_MOTION_TRACE").is_ok() {
            eprintln!(
                "BAKE field {t_field:.1} mask {t_mask:.1} screen {t_screen:.1} total {ms:.1} ms"
            );
        }
        self.adopt_shadow(plane, self.light.shadow_mult(), strength, ms);
    }

    /// B109c item 3: take the distance haze out of the cast shadows. A row of the
    /// map that has dissolved into the air still carried its shadow, and that
    /// dark band against the far ground is what made the world's back edge a
    /// hard horizontal line. Applied to the plane when it is baked, so the frame
    /// pays nothing.
    fn haze_fade_shadows(&self, plane: &mut [u8]) {
        let (w, h) = (self.width(), self.height());
        if plane.len() != w * h || self.haze_prof.is_empty() {
            return;
        }
        for y in self.static_row0()..h {
            let row = y * w;
            if plane[row..row + w].iter().all(|&v| v == 0) {
                continue;
            }
            for x in 0..w {
                let v = plane[row + x];
                if v == 0 {
                    continue;
                }
                let mut a = self.haze_elev.amount(&self.haze_prof, x, y);
                // B109d: a mountain at the back has its summit in the sky, but
                // its shadow still lands on the ground below the line: a dark
                // plate with nothing casting it. The shadows of the first stretch
                // below the line fade out with it.
                let near_line = 1.0 - ((y as f32 - self.sky_h as f32) / 140.0).clamp(0.0, 1.0);
                a = a.max(near_line.powf(0.6));
                if a > 0.0 {
                    plane[row + x] = (v as f32 * (1.0 - a)).round() as u8;
                }
            }
        }
    }

    /// A zeroed plane of the frame's size: the crossfade target's buffer if it
    /// is still around, otherwise a fresh one (B61f).
    fn spare_plane(&mut self) -> Vec<u8> {
        let n = self.width() * self.height();
        match self.shadow_to.take() {
            Some(mut p) if p.len() == n => {
                p.fill(0);
                p
            }
            _ => vec![0; n],
        }
    }

    /// Take a finished bake (B61f). A bake whose picture has not visibly moved
    /// is swapped in without a repaint at all: a crossfade of three whole-frame
    /// composites (63 ms each at 7040x1440, so ~2 frames dropped a time) is a
    /// high price for hiding a change nobody can see. The drift is summed so a
    /// run of invisible bakes cannot creep the plane away from the picture; past
    /// `SNAP_DRIFT` the next one crossfades as it always did.
    ///
    /// Threshold in levels of the shadow plane (255 = full shadow). One level is
    /// 0.4 % of the darkening, and the plane only covers the shadowed ground, so
    /// a mean of `SNAP_MEAN` over the whole frame is well under a JND.
    fn adopt_shadow(&mut self, plane: Vec<u8>, mult: [f32; 3], strength: f32, ms: f64) {
        // The plane was baked with the haze of this generation in it.
        self.shadow_gen = self.haze_gen;
        self.shadow_lut = ShadowLut::new(mult, strength);
        self.shadow_strength = strength;
        self.shadow_ms = ms;
        if plane.len() != self.shadow.len() {
            self.shadow = plane;
            self.shadow_to = None;
            self.shadow_fade = 1.0;
            self.shadow_drift = 0.0;
            self.mark_full();
            return;
        }
        // Every fourth byte is plenty to tell a moved shadow from a still one,
        // and it keeps this scan to a few milliseconds.
        let mut sum = 0u64;
        let mut worst = 0u8;
        let mut n = 0u64;
        for i in (0..plane.len()).step_by(4) {
            let d = self.shadow[i].abs_diff(plane[i]);
            sum += d as u64;
            worst = worst.max(d);
            n += 1;
        }
        let mean = sum as f32 / n.max(1) as f32;
        let trace = std::env::var("CITYLIVE_MOTION_TRACE").is_ok();
        if mean <= SNAP_MEAN && self.shadow_drift + mean <= SNAP_DRIFT {
            self.shadow = plane;
            self.shadow_to = None;
            self.shadow_fade = 1.0;
            self.shadow_drift += mean;
            if trace {
                eprintln!(
                    "SHADOW snap mean {mean:.3} worst {worst} drift {:.2} (no repaint)",
                    self.shadow_drift
                );
            }
            return;
        }
        if trace {
            eprintln!("SHADOW fade mean {mean:.3} worst {worst}");
        }
        self.shadow_drift = 0.0;
        self.shadow_to = Some(plane);
        self.shadow_fade = 0.0;
        self.mark_full();
    }

    /// B67: bake the shadows a slice at a time. Call [`Self::set_async_shadow`]
    /// first; [`Self::shadow_tick`] then does a few milliseconds of the job each
    /// frame and the crossfade starts when it is done.
    pub fn set_async_shadow(&mut self, on: bool) {
        self.async_shadow = on;
    }

    /// Ask for a bake from the current light: starts one, or notes that another
    /// is wanted when the running one finishes (the running one is for a light a
    /// minute old at worst).
    fn request_shadow_bake(&mut self) {
        if self.shadow_job.is_some() {
            self.shadow_again = true;
            return;
        }
        self.begin_shadow_job();
    }

    fn begin_shadow_job(&mut self) {
        let strength = self.light.caster().map(|c| c.strength).unwrap_or(0.0);
        let caster = self.light.caster().filter(|_| strength > 0.10);
        // B269: a stale height field (45 ms to rebuild) is rebuilt by the job, a slice at a time.
        let prep = self.field_dirty.then(crate::shadow::FieldBuild::default);
        self.field_dirty = false;
        let mut job = ShadowJob {
            caster,
            prep,
            mask: Vec::new(),
            ceil: None,
            facet: 0,
            plane: Vec::new(),
            j: 0,
            y: 0,
            strength,
            mult: self.light.shadow_mult(),
            spent_ms: 0.0,
            slices: 0,
            worst_ms: 0.0,
        };
        if job.prep.is_none() && !self.start_shadow_march(&mut job) {
            self.finish_weak_shadow(job);
            return;
        }
        self.shadow_job = Some(job);
    }

    /// The field is whole: set the march up. False when the caster is too weak to read.
    fn start_shadow_march(&self, job: &mut ShadowJob) -> bool {
        if job.caster.is_none() {
            return false;
        }
        job.mask = vec![0; self.field.w * self.field.h];
        job.ceil = Some(crate::shadow::Ceil::new(&self.field));
        job.plane = vec![0; self.static_layer.w * self.static_layer.h];
        // B84: the rows above the land line have no receiver (the
        // static layer is transparent there), so the projection
        // starts at the land line and leaves those plane rows 0 —
        // and the layer's own top rows unread.
        job.y = self.static_row0().min(self.static_layer.h);
        true
    }

    /// Too weak to read: nothing to march, finish at once.
    fn finish_weak_shadow(&mut self, job: ShadowJob) {
        let mut plane = self.spare_plane();
        plane.fill(0);
        self.adopt_shadow(plane, job.mult, job.strength, job.spent_ms);
    }

    /// Spend up to `budget_ms` on the running bake. Returns true when it
    /// finished (the crossfade has begun).
    fn shadow_work(&mut self, budget_ms: f64) -> bool {
        let Some(mut job) = self.shadow_job.take() else {
            return false;
        };
        if let Some(mut at) = job.prep.take() {
            let t0 = Instant::now();
            // Something the field is built from changed meanwhile: from the start.
            if std::mem::take(&mut self.field_dirty) {
                at = crate::shadow::FieldBuild::default();
            }
            let mut whole = false;
            while !whole && t0.elapsed().as_secs_f64() * 1000.0 < budget_ms {
                whole = self.field.rebuild_step(&mut at, &self.draw_map, &self.buildings, &self.city, &self.kit);
            }
            job.spent_ms += t0.elapsed().as_secs_f64() * 1000.0;
            if !whole {
                job.prep = Some(at);
                self.shadow_job = Some(job);
                return false;
            }
            stamp_landforms(&mut self.field, &self.landforms);
            if self.start_shadow_march(&mut job) {
                self.shadow_job = Some(job);
                return false;
            }
            self.finish_weak_shadow(job);
            if std::mem::take(&mut self.shadow_again) {
                self.begin_shadow_job();
            }
            return true;
        }
        let (Some(caster), Some(mut ceil)) = (job.caster, job.ceil.take()) else {
            return false;
        };
        // The layer changed size under us: start over.
        if job.plane.len() != self.static_layer.w * self.static_layer.h
            || job.mask.len() != self.field.w * self.field.h
        {
            self.begin_shadow_job();
            return false;
        }
        let t0 = Instant::now();
        let left = |t: &Instant| t.elapsed().as_secs_f64() * 1000.0 < budget_ms;
        const ROWS_MASK: usize = 4;
        const ROWS_SCREEN: usize = 8;
        while job.j < self.field.h && left(&t0) {
            let ts = Instant::now();
            let j1 = (job.j + ROWS_MASK).min(self.field.h);
            crate::shadow::bake_mask_rows(&self.field, &caster, &mut job.mask, job.j, j1);
            crate::shadow::bake_ceil_rows(&self.field, &caster, &mut ceil, job.j, j1);
            job.j = j1;
            job.slices += 1;
            job.worst_ms = job.worst_ms.max(ts.elapsed().as_secs_f64() * 1000.0);
        }
        while job.j >= self.field.h && job.facet < self.field.roofs.len() && left(&t0) {
            let r1 = (job.facet + 64).min(self.field.roofs.len());
            crate::shadow::bake_facets(&self.field, &caster, &mut ceil, job.facet, r1);
            job.facet = r1;
        }
        while job.j >= self.field.h && job.facet >= self.field.roofs.len() && job.y < self.static_layer.h && left(&t0) {
            let ts = Instant::now();
            let y1 = (job.y + ROWS_SCREEN).min(self.static_layer.h);
            crate::shadow::bake_screen_rows(
                &self.static_layer,
                &self.cam,
                &self.field,
                &job.mask,
                &caster,
                &ceil,
                &mut job.plane,
                job.y,
                y1,
            );
            job.y = y1;
            job.slices += 1;
            job.worst_ms = job.worst_ms.max(ts.elapsed().as_secs_f64() * 1000.0);
        }
        job.spent_ms += t0.elapsed().as_secs_f64() * 1000.0;
        if job.j >= self.field.h && job.y >= self.static_layer.h {
            if std::env::var("CITYLIVE_MOTION_TRACE").is_ok() {
                eprintln!("BAKE-SLICED slices {} worst slice {:.2} ms total {:.1} ms (field {}x{}, ceil {} KB, kit {} with roof {} field roofs {})", job.slices, job.worst_ms, job.spent_ms, self.field.w, self.field.h, (ceil.full.len() + ceil.none.len() + ceil.bmax.len()) * 2 / 1024, self.kit.len(), self.kit.iter().filter(|k| k.roof.is_some()).count(), self.field.roofs.len());
            }
            self.shadow_mask = job.mask;
            let mut plane = job.plane;
            self.stamp_street_posts(&mut plane);
            self.haze_fade_shadows(&mut plane);
            self.adopt_shadow(plane, job.mult, job.strength, job.spent_ms);
            if std::mem::take(&mut self.shadow_again) {
                self.begin_shadow_job();
            }
            true
        } else {
            job.ceil = Some(ceil);
            self.shadow_job = Some(job);
            false
        }
    }


    /// Advance the shadow crossfade. Returns true while it still needs frames
    /// (the caller then has to keep compositing).
    pub fn shadow_tick(&mut self, dt: f32) -> bool {
        let flash_pending = self.flash_mask_tick();
        self.shadow_tick_inner(dt) || flash_pending
    }

    fn shadow_tick_inner(&mut self, dt: f32) -> bool {
        // B67: a few milliseconds of the running bake, every frame — but not
        // while a static pass is running: both are full-frame jobs, and the
        // shadow can wait the few seconds the pass takes (B76 r2).
        if self.shadow_job.is_some() && self.rebuild_job.is_none() {
            self.shadow_work(3.0);
        }
        // B76 r2: a few milliseconds of the running static rebuild, and only
        // then its re-tint (the rebuild publishes by starting it).
        let rebuilding = self.rebuild_job.is_some() && self.rebuild_work(3.0);
        let retinting = self.retint_job.is_some() && self.retint_work(1.2);
        // B167: a band held for a bake that never runs (a static rebuild was in
        // flight when the light moved) goes on as soon as the ground is free,
        // at the light that is on screen. The band can never wait forever.
        if self.sky_hold.is_some()
            && self.retint_job.is_none()
            && self.rebuild_job.is_none()
            && self.tint_fade >= 1.0
        {
            self.publish_held_sky(false);
            self.mark_full();
        }
        // B167/D157: ease the whole frame — band and ground together — from the
        // light it had to the one the job just published: one step for every
        // pixel over 1.5 s, so a dusk step reads as dusk falling rather than as
        // a switch, and no line or band can show.
        if self.tint_fade < 1.0 {
            let k = (dt / TINT_FADE_S).clamp(0.0, 1.0);
            self.tint_fade = (self.tint_fade + k).min(1.0);
            self.moving_changed = true;
            self.mark_full();
            if self.tint_fade >= 1.0 {
                // Settled: the frame is the published light outright, and the
                // band and the tint it eased from are no longer needed.
                self.sky_prev = None;
                self.tint_from = self.tint_shown;
                if std::mem::take(&mut self.tint_again) {
                    self.retint_soft();
                }
            }
        }
        let fading = self.tint_fade < 1.0;
        if self.shadow_fade >= 1.0 {
            return self.shadow_job.is_some() || retinting || rebuilding || fading;
        }
        // ~0.25 s at any frame rate: fast enough to be invisible, slow enough
        // that no frame can jump.
        let k = (dt / 0.08).clamp(0.0, 1.0);
        let Some(to) = self.shadow_to.take() else {
            // Nothing to fade to (a bake was adopted without one).
            self.shadow_fade = 1.0;
            return self.shadow_job.is_some() || retinting || fading;
        };
        let mut to = to;
        for (a, b) in self.shadow.iter_mut().zip(to.iter()) {
            let d = *b as f32 - *a as f32;
            *a = (*a as f32 + d * k).clamp(0.0, 255.0) as u8;
        }
        self.shadow_fade = (self.shadow_fade + k).min(1.0);
        if self.shadow_fade >= 1.0 {
            // The fade has landed: the target *is* the plane now (B61f: moved,
            // not copied — the old buffer would only be freed a frame later).
            to.copy_from_slice(&self.shadow);
            self.shadow = to;
        } else {
            self.shadow_to = Some(to);
        }
        // Every shadowed pixel moved, so the frame did too: the presenter can
        // skip its pixel hash (B61f).
        self.moving_changed = true;
        self.mark_full();
        true
    }

    /// B61e: did a moving layer change this frame? Cleared by the presenter once
    /// it has used the answer.
    /// B104g: the **union** of the raw pending boxes, in pixels — how much of
    /// the frame actually changed, before the coalescing grid rounds it up.
    /// A bench instrument (10 MB of scratch, so it is only built on request).
    pub fn pending_union_area(&self) -> i64 {
        let w = self.width();
        let h = self.height();
        let mut bits = vec![0u64; (w * h + 63) / 64];
        let mut n = 0i64;
        for r in self.pending.iter().chain(self.tree_pending.iter()).chain(self.water_pending.iter()) {
            let (x0, y0) = (r.x0.max(0), r.y0.max(0));
            let (x1, y1) = (r.x1.min(w as i32), r.y1.min(h as i32));
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y as usize * w + x as usize;
                    let (wi, bi) = (i / 64, i % 64);
                    if bits[wi] & (1 << bi) == 0 {
                        bits[wi] |= 1 << bi;
                        n += 1;
                    }
                }
            }
        }
        n
    }

    /// B104g: the raw pending boxes before the grid coalesces them — `(count,
    /// largest area, total area)`. A bench instrument: it says whether a frame
    /// asked for one huge box or a thousand small ones.
    pub fn pending_stats(&self) -> (usize, i64, i64) {
        let mut max = 0i64;
        let mut sum = 0i64;
        for r in self.pending.iter().chain(self.tree_pending.iter()).chain(self.water_pending.iter()) {
            let a = ((r.x1 - r.x0).max(0) as i64) * ((r.y1 - r.y0).max(0) as i64);
            max = max.max(a);
            sum += a;
        }
        (self.pending.len() + self.tree_pending.len() + self.water_pending.len(), max, sum)
    }

    /// B104g: figures that moved on the last `set_people` (bench instrumentation).
    pub fn people_moved(&self) -> usize {
        self.people_moved
    }

    pub fn moving_changed(&self) -> bool {
        self.moving_changed
    }

    /// B61e: forget the "a moving layer changed" hint (the presenter calls this
    /// after it has presented the frame).
    pub fn clear_moving_changed(&mut self) -> bool {
        let was = self.moving_changed;
        self.moving_changed = false;
        was
    }

    /// The frame's shadow coverage plane (0 = full sun, 255 = full shadow).
    pub fn shadow_plane(&self) -> &[u8] {
        &self.shadow
    }

    // -----------------------------------------------------------------------
    // B57: clouds
    // -----------------------------------------------------------------------

    /// Replace the cloud field's cover and storm state (D72). Cheap and
    /// idempotent: the field only re-populates when the weather moves into a new
    /// band. Returns true when it did (the caller then wants a full frame).
    pub fn set_clouds(&mut self, cover: f32, storm: f32) -> bool {
        let biome = self.biome();
        let rebuilt = self.clouds.set(cover, storm, biome, &self.cam, &self.map);
        if rebuilt {
            self.cloud_off = crate::clouds::Clouds::shift(&self.light, CLOUD_OFFSET_PROBE);
            self.mark_full();
        }
        rebuilt
    }

    /// The wind the clouds drift with (from the weather: direction it blows
    /// *from*, and its speed).
    pub fn set_cloud_wind(&mut self, dir_deg: f32, kmh: f32) {
        self.clouds.set_wind(dir_deg, kmh);
        // B69: the trees lean into the same wind.
        self.trees.set_wind(dir_deg, kmh);
    }

    /// B69/D71: advance the trees' sway by `dt` seconds. Each tree whose
    /// picture changed damages its own small box; in calm air nothing is
    /// computed and nothing is damaged.
    pub fn tree_tick(&mut self, dt: f32) {
        let mut out = std::mem::take(&mut self.tree_pending);
        let frame = Rect::from_size(self.width(), self.height());
        let land = self.land_clip();
        let before = out.len();
        self.trees.tick(dt, &mut out);
        let mut i = before;
        while i < out.len() {
            let r = out[i].intersect(&frame).intersect(&land);
            if r.is_empty() {
                out.swap_remove(i);
            } else {
                out[i] = r;
                i += 1;
            }
        }
        self.tree_pending = out;
    }

    /// B69: turn tree sway off (trees are painted into the static layer, as
    /// before B69) or on. For A/B comparisons and tests; the wallpaper never
    /// turns it off (D71).
    pub fn set_tree_sway(&mut self, on: bool) {
        if on != self.sway_on {
            self.sway_on = on;
            self.rebuild_static();
            self.retint_static();
            // The cast-shadow plane reads the static layer's tags (a canopy is
            // not a receiver), so it follows.
            self.rebake_shadow();
            while self.shadow_tick(1.0) {}
            self.mark_full();
        }
    }

    /// Set tree sway before the first build (no rebuild). The wallpaper keeps
    /// sway off until it fits the budget at the real 7040x1440 (B69b).
    pub fn set_tree_sway_before_build(&mut self, on: bool) {
        self.sway_on = on;
    }

    /// B69, for tools and sheets: hold every tree at one lean (half pixels at
    /// the tip) until `None`.
    pub fn force_tree_lean(&mut self, q: Option<i16>) {
        self.trees.force_lean(q);
        self.tree_tick(0.0);
    }

    /// B69: what the sway layer is doing (trees held, moving, repainted).
    pub fn tree_stats(&self) -> crate::sway::SwayStats {
        self.trees.stats()
    }

    /// B69: how many trees something other than a tree can stand in front of.
    pub fn tree_occluded_count(&self) -> usize {
        self.trees.occluded_count()
    }

    /// B69: the lean (half pixels at the tip) of the tree on a tile.
    pub fn tree_lean(&self, x: i32, y: i32) -> Option<i16> {
        self.trees.lean_q((x, y))
    }

    /// B69: the screen box of the tree on a tile, at rest.
    pub fn tree_rect(&self, x: i32, y: i32) -> Option<Rect> {
        self.trees.rest_rect((x, y))
    }

    /// B69: the top-most screen row a swaying tree reaches (the treeline).
    pub fn tree_top_row(&self) -> Option<i32> {
        self.trees.top_row()
    }

    /// The hour's cloud colour (B57): built by the caller from the sky palette
    /// and the light, because `render` does not know the sky.
    pub fn set_cloud_ink(&mut self, ink: crate::clouds::Ink) -> bool {
        // B84 r3: a change nobody can see must not repaint the sky. In rain the
        // ink moves a level or two a second, and repainting the whole band for
        // it cost 21 ms a frame (the deck is drawn over 3.4 Mpx). Colours are
        // compared in 8/255 steps, opacity in 1/32.
        fn near(a: crate::palette::Color, b: crate::palette::Color) -> bool {
            let ch = |sh: u32| ((a >> sh) & 0xFF).abs_diff((b >> sh) & 0xFF) <= 8;
            ch(16) && ch(8) && ch(0) && (a >> 24) == (b >> 24)
        }
        let same = near(ink.body, self.cloud_ink.body)
            && near(ink.top, self.cloud_ink.top)
            && near(ink.base, self.cloud_ink.base)
            && near(ink.rim, self.cloud_ink.rim)
            && near(ink.rain, self.cloud_ink.rain)
            && near(ink.deck, self.cloud_ink.deck)
            && near(ink.deck_base, self.cloud_ink.deck_base)
            && (ink.alpha - self.cloud_ink.alpha).abs() < 0.03
            && (ink.lit - self.cloud_ink.lit).abs() < 0.03
            && (ink.city.k - self.cloud_ink.city.k).abs() < 0.02
            && ink.city.colour == self.cloud_ink.city.colour
            && (ink.city.centre - self.cloud_ink.city.centre).abs() < 0.01;
        if same {
            return false;
        }
        self.cloud_ink = ink;
        // Only the clouds' own pixels and their shadows change: damage them, not
        // the whole frame.
        for i in 0..self.clouds.lows.len() {
            let c = self.clouds.lows[i];
            let rects = self.clouds.rects_of(&c, &self.cam, &self.map, &self.light);
            for r in rects {
                self.mark_rect(r);
            }
        }
        for i in 0..self.clouds.band.len() {
            let c = self.clouds.band[i];
            for r in self.clouds.band_rects_of(&c) {
                self.mark_rect(r);
            }
        }
        // The deck spans the frame, so a colour change repaints the band.
        if self.clouds.deck > 0.02 {
            self.mark_rect(Rect::new(
                0,
                0,
                self.width() as i32,
                self.sky_height() as i32,
            ));
        }
        true
    }

    /// Do the clouds have anything to draw?
    pub fn clouds_live(&self) -> bool {
        !self.clouds.is_empty()
    }

    /// One line per cloud, for the tools (kind, sprite box, screen position).
    pub fn clouds_debug(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in self.clouds.lows.iter().filter(|c| c.life > 0.02) {
            let r = self.clouds.rects_of(c, &self.cam, &self.map, &self.light);
            out.push(format!(
                "shadow {:?} lift {:.0} rect {:?} / {:?}",
                c.kind, c.lift, r[0], r[1]
            ));
        }
        for c in self.clouds.band.iter().filter(|c| c.life > 0.02) {
            let r = self.clouds.band_rects_of(c);
            out.push(format!(
                "band {:?} life {:.2} base_y {:.0} shaft {:.0} rect {:?}",
                c.kind, c.life, c.cy, c.shaft, r[0]
            ));
        }
        out.push(format!(
            "deck {:.2} cover {:.2} storm {:.2} cast {} band_h {:.0}",
            self.clouds.deck, self.clouds.cover, self.clouds.storm, self.clouds.cast,
            self.clouds.band_h
        ));
        out
    }

    /// How many clouds are over the land / in the band (tools, handbacks).
    pub fn cloud_count(&self) -> (usize, usize) {
        // The clouds that are out (a roster member that is not out is not a cloud).
        self.clouds.visible()
    }

    /// The highest point any band cloud's sprite reaches (tests: no cloud may be
    /// cut by the top of the frame).
    pub fn band_cloud_top(&self) -> i32 {
        self.clouds
            .band
            .iter()
            .map(|c| self.clouds.band_tl_pub(c).1)
            .min()
            .unwrap_or(i32::MAX)
    }

    /// Turn the clouds' shadows on or off (B57's before/after renders). The
    /// field, its drift and the cloud sprites are untouched.
    /// Tools: swap the strength the cloud shadows are drawn with (0: not drawn), nothing else.
    pub fn swap_cloud_k(&mut self, k: f32) -> f32 {
        std::mem::replace(&mut self.cloud_k, k)
    }

    /// Tools: the sky band on screen (the newest one).
    pub fn sky_band(&self) -> &Framebuffer {
        &self.sky
    }

    /// Tools (B269): of two frames with and without the cloud shadows, how many pixels of the open sky
    /// (the band as it is on screen, above the far ground) the shadows touch, and the deepest change.
    pub fn open_sky_shaded(&self, with: &Framebuffer, without: &Framebuffer) -> (usize, u32, usize) {
        let w = self.width();
        let (mut n, mut deep, mut open) = (0, 0, 0);
        for i in 0..self.sky.px().len() {
            let top = self.far_shadow_top.get(i % w).copied().unwrap_or(f32::MAX);
            let (a, b) = (with.px()[i], without.px()[i]);
            if (i / w) as f32 > top || (b ^ self.sky_px(i)) & 0x00FF_FFFF != 0 {
                continue;
            }
            open += 1;
            if a != b {
                n += 1;
                deep = deep.max((0..3).map(|k| ((a >> (8 * k)) & 255).abs_diff((b >> (8 * k)) & 255)).max().unwrap_or(0));
            }
        }
        (n, deep, open)
    }

    pub fn set_cloud_shadows(&mut self, on: bool) {
        if on == self.cloud_shadows {
            return;
        }
        self.cloud_shadows = on;
        let ls = self.light;
        self.set_light_state(ls);
        self.mark_full();
    }

    /// Advance the weather by `dt`: every cloud drifts with the wind, and only
    /// the strips it swept are re-composited (D71: smooth, never a full frame
    /// for a cloud).
    pub fn cloud_tick(&mut self, dt: f32) -> bool {
        if self.clouds.is_empty() {
            return false;
        }
        let mut rects = std::mem::take(&mut self.cloud_damage);
        rects.clear();
        let moved = self.clouds.tick(dt, &self.cam, &self.map, &self.light, &mut rects);
        if moved {
            for r in &rects {
                self.mark_rect(*r);
            }
        }
        self.cloud_damage = rects;
        moved
    }

    /// The clouds' shadows cover this fraction of the frame (tools, handbacks).
    pub fn cloud_shadow_area(&self) -> f64 {
        self.clouds.shadow_area(self.width(), self.height())
    }

    /// B104e: how far the *land* is into its evening, 0..=1.
    ///
    /// A building sprite is cooled toward `night_blue` at bake time
    /// (`buildkit::color::surf`, `0.36 * light.night`). Terrain, lanes, trees
    /// and fields were only multiplied by the ambient, so at dusk the grass kept
    /// its noon green under a cold sky while every wall went blue — the land did
    /// not sit in the same evening. This is the same 0.36, ramped off the tint's
    /// own luminance so the two curves agree: 0 at noon, ~0.11 at golden hour,
    /// 0.36 from the last of the sun through the night.
    #[inline]
    fn ground_cold(&self) -> f32 {
        let lum = 0.2126 * self.tint[0] + 0.7152 * self.tint[1] + 0.0722 * self.tint[2];
        // Rises through the golden hour into the sunset, then falls away again
        // as the night proper arrives: full night is *not* cooled a second time
        // (a building sprite already carries the night's own blue).
        let up = ((0.95 - lum) / 0.40).clamp(0.0, 1.0);
        let down = ((lum - 0.30) / 0.25).clamp(0.0, 1.0);
        0.36 * up * down
    }

    /// B136: how dark and how grey unlit ground is at night, `(dim, grey)`, both
    /// 0..=1 (0 = day). Grass under a clear full moon keeps a dim green; a new
    /// moon or an overcast sky leaves almost black, desaturated earth. Lamp
    /// pools, windows and the city glow are painted over the ground later, so
    /// what they light still lifts out of this.
    pub fn ground_night(&self) -> (f32, f32) {
        ground_night_of(&self.tint, &self.light)
    }

    /// Replace the city objects and repaint only the tiles that changed. This is
    /// the incremental path the sim uses every few seconds.
    /// Bake the ambient tint into a copy of the static layer (one pass over the
    /// frame, only when the light changes).
    ///
    /// B42: the same pass applies atmospheric perspective — the rows nearest the
    /// horizon are mixed towards the sky colour that sits directly above them,
    /// per column, so the far ground dissolves into whatever is beyond it
    /// (hills, farmland or sea) at any hour. Doing it here costs nothing per
    /// frame; doing it in the composite would tax every damage rect.
    fn retint_static(&mut self) {
        // B76 r2: never publish a layer that is still being drawn.
        if self.rebuild_job.is_some() {
            return;
        }
        // B109c: the elevation map follows the drawing map, not the light.
        self.ensure_haze();
        self.retint_job = None;
        self.tint_again = false;
        // B167 r2: a band held for a job that this pass replaces goes on with
        // it — and the pass bakes the far ground into the held band's haze, so
        // the horizon and the land under it are the same instant.
        let held = self.sky_hold.take();
        let held_raw = self.sky_hold_far_raw.take();
        if let Some(h) = &held {
            self.resample_haze_of(h);
        }
        let lut = crate::light::lut(self.tint);
        let bulbs = &self.holiday.garland[..self.holiday.bulbs.max(1)];
        let w = self.width();
        let h = self.height();
        let haze = self.haze_profile();
        let elev = std::mem::take(&mut self.haze_elev);
        let air = std::mem::take(&mut self.haze_row);
        let solid_air = self.solid_air();
        // B104e: the land takes the buildings' cool cast (see `ground_cold`).
        let cold = self.ground_cold();
        let night_blue = palette::rgb(0x18, 0x22, 0x3e);
        let (gdim, ggrey) = self.ground_night();
        let wm = &self.water_mask;
        // B84: the rows above the land line hold nothing (every static pass is
        // clipped to `land_clip`) and are never read (the composite copies the
        // sky there). Skipping them keeps those pages untouched, so the two
        // full-frame planes cost a quarter less than their size.
        let row0 = self.static_row0();
        // B167 r2/D157: this pass can be as big a step as the band job's — it is
        // what a water-look switch (set_water_tint at sunset) triggers — and a
        // whole frame that jumps 215 levels is a switch, not a dusk. So while
        // the wallpaper is in charge (async) the new layer is built off screen
        // like the job's, and the frame eases to it when the step is big.
        let off = self.async_shadow;
        if off && self.tinted_next.as_ref().map(|f| (f.w, f.h)) != Some((w, h)) {
            self.tinted_next = Some(Framebuffer::new(w, h));
        }
        let max_delta = {
            let depth = self.static_layer.depth().unwrap_or(&[]);
            let src = self.static_layer.px();
            if off {
                let old = self.tinted_static.px();
                let dst = self.tinted_next.as_mut().expect("allocated above").px_mut();
                retint_layer(
                    src, dst, Some(old), depth, w, h, row0, &haze, &elev, &air, solid_air, &lut, bulbs,
                    cold, night_blue, gdim, ggrey, wm, self.sky_h, self.cam.oy,
                )
            } else {
                let dst = self.tinted_static.px_mut();
                retint_layer(
                    src, dst, None, depth, w, h, row0, &haze, &elev, &air, solid_air, &lut, bulbs,
                    cold, night_blue, gdim, ggrey, wm, self.sky_h, self.cam.oy,
                )
            }
        };
        self.haze_row = air;
        self.haze_elev = elev;
        // Only a *light* step eases: a pass that merely follows a rebuild
        // (wet roads, snow, a new sprite) changes pixels for its own reasons,
        // and a crossfade of two different pictures would be a blur.
        let light_moved = (0..3).any(|i| (self.tint[i] - self.tint_shown[i]).abs() > 0.004);
        let ease = off && light_moved && max_delta > FADE_LEVELS;
        if off {
            // Publish by swap: the layer that was on screen becomes the one the
            // ease starts from, and stays the scratch for the next job.
            let mut next = self.tinted_next.take().expect("built above");
            std::mem::swap(&mut self.tinted_static, &mut next);
            self.tinted_next = Some(next);
            self.tint_fade = if ease { 0.0 } else { 1.0 };
        } else {
            self.tint_fade = 1.0;
        }
        self.tint_from = self.tint_shown;
        self.tint_shown = self.tint;
        self.refresh_opaque_rows();
        // The band, in the same frame as the layer (and easing with it).
        self.sky_hold = held;
        self.sky_hold_far_raw = held_raw;
        if self.sky_hold.is_some() {
            self.publish_held_sky(ease);
        } else {
            self.sky_prev = None;
        }
    }

    /// B109c: rebuild the haze elevation map if the drawing map changed (one
    /// pass over the map and the landform bodies; not a per-frame cost).
    fn ensure_haze(&mut self) {
        if !self.haze_dirty {
            return;
        }
        self.haze_dirty = false;
        self.haze_gen += 1;
        self.haze_elev = HazeElev::build(
            &self.cam,
            &self.draw_map,
            &self.landforms,
            self.width(),
            self.height(),
        );
    }

    /// B67: the same re-tint, a band of rows at a time, into a layer that is
    /// not on screen yet. The job takes the light, the air and the haze as they
    /// are *now* and works through the layer from the top, a few milliseconds a
    /// frame; when it reaches the bottom the two layers are swapped in one
    /// frame, so the picture changes light once, together (B167/D157). Nothing
    /// is damaged while the job runs: the layer on screen keeps its own light
    /// until the new one is complete, so no band edge, written rectangle or
    /// moving seam can land on a frame. (A static rebuild still calls
    /// [`Self::retint_static`], which does it all at once and cancels the job.)
    fn retint_soft(&mut self) {
        if !self.async_shadow {
            self.retint_static();
            return;
        }
        // A fade holds the layer it is fading from; a job would overwrite it.
        if self.tint_fade < 1.0 {
            self.tint_again = true;
            return;
        }
        // B269 r7: never publish a layer that is still being drawn (as `retint_static`). A paint-over
        // pass (B76) has drawn the back diagonals, the far plain among them, over towers whose own
        // diagonals have not come round: a re-tint now put tower tops in the sky over the plain. The
        // pass ends with this call, at the light and air on hand then.
        if self.rebuild_job.is_some() {
            return;
        }
        self.ensure_haze();
        let bulbs = self.holiday.garland[..self.holiday.bulbs.max(1)].to_vec();
        let (w, h) = (self.width(), self.height());
        if self.tinted_next.as_ref().map(|f| (f.w, f.h)) != Some((w, h)) {
            self.tinted_next = Some(Framebuffer::new(w, h));
        }
        // B84: start at the land line, like `retint_static` (the rows above it
        // are sky and must stay untouched).
        let row0 = self.static_row0().min(h);
        if std::env::var("CITYLIVE_TRACE_RETINT").is_ok() {
            eprintln!("retint: start at row {row0} of {h} (tint {:?})", self.tint);
        }
        let air = if let Some(held) = &self.sky_hold {
            haze_row_skip(held, self.far_water_cols())
        } else {
            self.haze_row.clone()
        };
        self.retint_job = Some(RetintJob {
            tint: self.tint,
            lut: crate::light::lut(self.tint),
            bulbs,
            haze: self.haze_profile(),
            elev: self.haze_elev.clone(),
            air,
            solid_air: self.solid_air(),
            y: row0,
            opaque: vec![false; h],
            ms: 0.0,
            max_delta: 0,
        });
    }

    /// Spend up to `budget_ms` on the running re-tint. True while it has more.
    fn retint_work(&mut self, budget_ms: f64) -> bool {
        let Some(mut job) = self.retint_job.take() else {
            return false;
        };
        let t0 = Instant::now();
        let (w, h) = (self.width(), self.height());
        let next_ok = self.tinted_next.as_ref().map(|f| (f.w, f.h)) == Some((w, h));
        if !next_ok || self.static_layer.w != w {
            // The layer changed shape under the job: do it the plain way.
            self.retint_static();
            return false;
        }
        // B104e: the land's cool cast, the same curve `retint_static` uses.
        let cold = self.ground_cold();
        let night_blue = palette::rgb(0x18, 0x22, 0x3e);
        let (gdim, ggrey) = self.ground_night();
        let sky_h = self.sky_h;
        let oy = self.cam.oy;
        while job.y < h && t0.elapsed().as_secs_f64() * 1000.0 < budget_ms {
            let y1 = (job.y + 16).min(h);
            let depth = self.static_layer.depth().unwrap_or(&[]);
            let water = &self.water_mask;
            let src = self.static_layer.px();
            let was = self.tinted_static.px();
            let dst = self
                .tinted_next
                .as_mut()
                .expect("retint_next checked above")
                .px_mut();
            let air_full = job.air.len() == w;
            for y in job.y..y1 {
                let row_amount = job.haze.get(y).copied().unwrap_or(0.0);
                let row = y * w;
                let mut opaque = true;
                for x in 0..w {
                    let amount = if row_amount > 0.0 { job.elev.amount(&job.haze, x, y) } else { 0.0 };
                    let i = row + x;
                    let amount = foot_amount(amount, src[i], depth.get(i).copied(), &job.haze, oy);
                    let c = retint_px(
                        src[i],
                        depth.get(i).copied(),
                        &job.lut,
                        &job.bulbs,
                        amount,
                        air_full.then(|| job.air[x]),
                        job.solid_air,
                        cold,
                        night_blue,
                        gdim,
                        ggrey,
                        water.get(i / 64).is_some_and(|b| b >> (i % 64) & 1 == 1),
                        y < sky_h,
                    );
                    opaque &= c != TRANSPARENT;
                    dst[i] = c;
                    // B167: how far this step moves the picture, on a sample.
                    if x % 16 == 0 {
                        let o = was[i];
                        let d = (palette::r(c) as i32 - palette::r(o) as i32)
                            .abs()
                            .max((palette::g(c) as i32 - palette::g(o) as i32).abs())
                            .max((palette::b(c) as i32 - palette::b(o) as i32).abs());
                        if d as u8 > job.max_delta {
                            job.max_delta = d.min(255) as u8;
                        }
                    }
                }
                job.opaque[y] = opaque;
            }
            job.y = y1;
        }
        job.ms += t0.elapsed().as_secs_f64() * 1000.0;
        if job.y >= h {
            if std::env::var("CITYLIVE_TRACE_RETINT").is_ok() {
                eprintln!("retint: published {h} rows, {:.1} ms of CPU", job.ms);
            }
            self.retint_ms = job.ms;
            // B167 r2: the layer on screen is now this light; the canopies (and
            // anything else the composite tints per frame) follow it, easing
            // from the light they were showing.
            self.tint_from = self.tint_shown;
            self.tint_shown = job.tint;
            // Publish: every row of the new layer is at the same light, and the
            // frame eases from the old layer to it over the next few frames, all
            // at once. Nothing is ever drawn half at one light and half at
            // another, so the picture changes colour together instead of band by
            // band (D157).
            // A step of a level or two is not a jump: publish it outright (that
            // is what a slow pace does, so it costs nothing). Only a step big
            // enough to read as a flash is eased in over the next few frames.
            let ease = job.max_delta > FADE_LEVELS;
            // `next_ok` above guarantees the layer exists and has this shape.
            if let Some(mut old) = self.tinted_next.take() {
                std::mem::swap(&mut self.tinted_static, &mut old);
                // `tinted_next` keeps the old layer while the fade runs, and is
                // the scratch for the next job once it settles: 40 MB, allocated
                // once.
                self.tinted_next = Some(old);
                if ease {
                    self.tint_fade = 0.0;
                }
            }
            // B167 r2/D157: the band and the ground are the same instant — the
            // held band goes on in this same frame, and eases with the ground
            // when the step is big enough to read as a switch.
            self.publish_held_sky(ease);
            self.static_opaque = job.opaque;
            self.mark_full();
            false
        } else {
            self.retint_job = Some(job);
            true
        }
    }

    // --- B72: the windows follow the people inside (D78) -------------------

    /// B72: the sim's lights plan — per lot anchor, the 64 window slots lit
    /// right now. Only the buildings whose lights actually changed are
    /// repainted, a pane at a time.
    pub fn set_window_plan(&mut self, plan: &[(i32, i32, u64)]) {
        let mut changed: Vec<u32> = Vec::new();
        for &(x, y, lights) in plan {
            let key = crate::windows::obj_key(x, y);
            if self.windows.set_lights(key, lights) {
                changed.push(key);
            }
        }
        self.window_plan.clear();
        self.window_plan.extend_from_slice(plan);
        if !changed.is_empty() {
            self.refresh_windows(Some(&changed));
        }
    }

    /// B72: re-apply the stored plan (after the city was rebuilt).
    fn apply_window_plan(&mut self) {
        for i in 0..self.window_plan.len() {
            let (x, y, lights) = self.window_plan[i];
            let key = crate::windows::obj_key(x, y);
            self.windows.set_lights(key, lights);
        }
        for i in 0..self.window_open.len() {
            let (x, y, open) = self.window_open[i];
            let key = crate::windows::obj_key(x, y);
            self.windows.set_open(key, open);
        }
        // The panes were redrawn from scratch: no sash is mid-swing any more.
        self.win_swing.clear();
        self.win_anim = false;
    }

    /// B170: the sim's open-window plan: per lot anchor, the slots whose window
    /// stands open. Only the buildings whose mask changed are repainted, and a
    /// sash that opens or shuts swings through a half-open frame on the way.
    pub fn set_window_open(&mut self, plan: &[(i32, i32, u64)]) {
        let mut changed: Vec<u32> = Vec::new();
        for &(x, y, open) in plan {
            let key = crate::windows::obj_key(x, y);
            if self.windows.set_open(key, open) {
                changed.push(key);
            }
        }
        self.window_open.clear();
        self.window_open.extend_from_slice(plan);
        // The wind rising or dropping past the curtains' threshold redraws the open ones.
        let billow = self.win_billow();
        if billow != self.win_billow_on {
            self.win_billow_on = billow;
            for o in &self.windows.objs {
                if o.open_mask != 0 && !changed.contains(&o.key) {
                    changed.push(o.key);
                }
            }
        }
        if !changed.is_empty() {
            self.refresh_windows(Some(&changed));
        }
        self.win_anim = true;
    }

    /// B252 stage C (D209): the sim's company plan: per lot anchor, how many
    /// customers are inside (a shop, cafe or hall) and how many guests (a
    /// home). The lit windows of the buildings whose company changed are
    /// repainted: customers at the counter, company at the table.
    pub fn set_window_company(&mut self, plan: &[(i32, i32, u8, u8)]) {
        let mut changed: Vec<u32> = Vec::new();
        let mut next: std::collections::HashMap<u32, (u8, u8)> = std::collections::HashMap::new();
        for &(x, y, c, g) in plan {
            if c > 0 || g > 0 {
                next.insert(crate::windows::obj_key(x, y), (c, g));
            }
        }
        for (k, v) in next.iter() {
            if self.win_company.get(k) != Some(v) {
                changed.push(*k);
            }
        }
        for k in self.win_company.keys() {
            if !next.contains_key(k) {
                changed.push(*k);
            }
        }
        self.win_company = next;
        if !changed.is_empty() {
            self.refresh_windows(Some(&changed));
        }
    }

    /// B170: the weather's wind lifts the curtains from this speed.
    fn win_billow(&self) -> bool {
        self.weather.wind_kmh >= 14.0
    }

    // --- B249: life behind the windows (D206) -------------------------------

    /// B249: look up what each newly recorded building is used for, so its
    /// rooms are a home's, an office's, a shop's or a restaurant's.
    fn tag_window_uses(&mut self) {
        if self.windows.objs.iter().all(|o| o.use_known) {
            return;
        }
        let mut kinds: std::collections::HashMap<u32, (ObjKind, u32)> = std::collections::HashMap::new();
        for o in self.city.iter() {
            kinds.insert(crate::windows::obj_key(o.x, o.y), (o.kind, o.seed));
        }
        for o in self.windows.objs.iter_mut().filter(|o| !o.use_known) {
            o.use_ = window_use(kinds.get(&o.key).copied(), o.key);
            o.use_known = true;
        }
    }

    /// B249: the room behind one engine pane right now (0 while dark).
    fn engine_look(&self, use_: crate::interiors::Use, key: u32, face: &crate::windows::Face, pane: &crate::windows::Pane) -> u16 {
        let (col, row) = (pane.col as i32, pane.row as i32);
        let (sx, w, h) = face.glass_size(col, row);
        let ph = crate::windows::pane_hash(face, col, row);
        let flat = crate::interiors::mix32(face.seed ^ (face.side as u32) << 29 ^ (row as u32).wrapping_mul(0x9E37_79B9));
        // A curtain-wall tower is offices below and flats above, floor by floor.
        let use_ = mixed_use(use_, flat);
        let (c, g) = self.win_company.get(&key).copied().unwrap_or((0, 0));
        crate::interiors::look_with(ph, use_, self.light.hour, self.interior_t, flat, sx, w, h, c, g)
    }

    /// B249: the rooms behind a kit pane's windows right now.
    fn kit_looks(&self, use_: crate::interiors::Use, key: u32, p: &crate::windows::KitPane) -> [u16; 8] {
        let mut out = [0u16; 8];
        let (c, g) = self.win_company.get(&key).copied().unwrap_or((0, 0));
        // B252 stage D: the counter is on the ground floor. Customers show
        // only in a room whose glass ends within a storey of the building's
        // foot in the room's own column of the sprite (the lowest drawn pixel
        // there: a long face slopes on screen, so one line for the whole
        // building would not do). The flats over a shop keep their own rooms;
        // a shopfront's glass is baked, not a pane, so a shop drawn with one
        // shows its customers nowhere (see H252).
        let spr = if c > 0 { self.kit.get(p.spr as usize) } else { None };
        let foot = |col: i32| -> i32 {
            let Some(k) = spr else { return i32::MIN };
            if col < 0 || col as usize >= k.w {
                return i32::MIN;
            }
            (0..k.h as i32).rev().find(|&y| k.px[y as usize * k.w + col as usize] != crate::palette::transparent()).unwrap_or(i32::MIN)
        };
        let storey = crate::worldscale::vy(12);
        for (k, sg) in p.rooms.iter().enumerate().take(8) {
            let sx = p.ox as i32 + sg.x0 as i32;
            let sy = p.oy as i32 + sg.top.first().copied().unwrap_or(0) as i32;
            let w = (sg.x1 - sg.x0 + 1) as i32;
            let h = sg.top.iter().zip(&sg.bot).map(|(t, b)| (b - t + 1) as i32).max().unwrap_or(0);
            let flat = crate::interiors::mix32(key ^ (sy.div_euclid(14) as u32).wrapping_mul(0x85EB_CA6B));
            let use_ = mixed_use(use_, flat);
            let c = if c > 0 {
                let bot = sg.bot.iter().copied().max().unwrap_or(0) as i32;
                let f = foot((sg.x0 as i32 + sg.x1 as i32) / 2);
                if f != i32::MIN && f - bot <= storey { c } else { 0 }
            } else {
                0
            };
            out[k] = crate::interiors::look_with(kit_window_hash(p, k), use_, self.light.hour, self.interior_t, flat, sx, w, h, c, g);
        }
        out
    }

    /// B249: advance the rooms' clock and repaint the windows whose room moved
    /// on. Costs a sum and a compare until a step is due (every
    /// [`crate::interiors::STEP_SECS`]); then a hash per lit window and a repaint
    /// of the few whose look changed.
    pub fn tick_interiors(&mut self, dt: f32) {
        self.interior_t += dt as f64;
        self.interior_acc += dt;
        if self.interior_acc < crate::interiors::STEP_SECS {
            return;
        }
        self.interior_acc = 0.0;
        self.step_interiors();
    }

    /// B249: move the rooms' clock to `t` seconds and repaint now (tools: a
    /// strip of frames a second apart).
    pub fn set_interior_clock(&mut self, t: f64) {
        self.interior_t = t;
        self.interior_acc = 0.0;
        self.step_interiors();
    }

    /// B249: the rooms' clock (tools).
    pub fn interior_clock(&self) -> f64 {
        self.interior_t
    }

    fn step_interiors(&mut self) {
        if self.windows.is_empty() || crate::windows::night_of(self.glow) <= 0.0 {
            return;
        }
        self.tag_window_uses();
        let night = crate::windows::night_of(self.glow);
        let lut = crate::light::lut(self.tint);
        let bulbs: Vec<Color> = self.holiday.garland[..self.holiday.bulbs.max(1)].to_vec();
        let mut rects: Vec<Rect> = Vec::new();
        let mut n = 0usize;
        for oi in 0..self.windows.objs.len() {
            let use_ = self.windows.objs[oi].use_;
            let key = self.windows.objs[oi].key;
            for pi in 0..self.windows.objs[oi].panes.len() {
                let p = &self.windows.objs[oi].panes[pi];
                if !p.lit {
                    continue;
                }
                let face = self.windows.objs[oi].faces[p.face as usize];
                let look = self.engine_look(use_, key, &face, p);
                if look == p.look {
                    continue;
                }
                let mut pane = p.clone();
                let mut spill = std::mem::take(&mut pane.spill);
                let open = pane.open;
                if let Some(r) = self.paint_engine_pane(&face, &pane, true, open, look, &lut, &bulbs, &mut spill) {
                    rects.push(r);
                }
                let p = &mut self.windows.objs[oi].panes[pi];
                p.spill = spill;
                p.look = look;
                n += 1;
            }
            for ki in 0..self.windows.objs[oi].kit.len() {
                let p = &self.windows.objs[oi].kit[ki];
                if !p.lit || p.rooms.is_empty() {
                    continue;
                }
                let looks = self.kit_looks(use_, key, p);
                if looks == p.looks {
                    continue;
                }
                // (taken out and put back, not cloned: a kit pane holds its glass)
                let mut pane = std::mem::take(&mut self.windows.objs[oi].kit[ki]);
                let mut spill = std::mem::take(&mut pane.spill);
                let open = pane.open;
                if let Some(r) = self.paint_kit_pane(&pane, true, open, looks, true, night, &lut, &bulbs, &mut spill) {
                    rects.push(r);
                }
                pane.spill = spill;
                pane.looks = looks;
                self.windows.objs[oi].kit[ki] = pane;
                n += 1;
            }
        }
        self.stats.interior_repaints = n;
        for r in rects {
            self.mark_rect(r);
        }
    }

    /// B170: advance the sashes that are swinging. Costs one comparison when
    /// nothing is.
    pub fn tick_windows(&mut self, dt: f32) {
        if self.win_swing.is_empty() {
            return;
        }
        let mut due: Vec<(u32, u32, bool)> = Vec::new();
        self.win_swing.retain_mut(|e| {
            e.3 -= dt;
            if e.3 <= 0.0 {
                due.push((e.0, e.1, e.2));
                false
            } else {
                true
            }
        });
        self.land_swing(&due);
    }

    /// B170: finish every swing now (still frames and tools).
    pub fn settle_windows(&mut self) {
        let due: Vec<(u32, u32, bool)> = self.win_swing.drain(..).map(|e| (e.0, e.1, e.2)).collect();
        self.land_swing(&due);
    }

    /// B170: how many sashes are swinging (tests, tools).
    pub fn windows_swinging(&self) -> usize {
        self.win_swing.len()
    }

    /// B170: how many panes stand open right now (tests, tools).
    pub fn windows_open_count(&self) -> usize {
        self.windows
            .objs
            .iter()
            .map(|o| o.panes.iter().filter(|p| p.open >= 2).count()
                    + o.kit.iter().map(|p| (0..8).filter(|k| (p.open >> (4 * k)) & 15 >= 2).count()).sum::<usize>())
            .sum()
    }

    fn land_swing(&mut self, due: &[(u32, u32, bool)]) {
        if due.is_empty() {
            return;
        }
        let night = crate::windows::night_of(self.glow);
        let lut = crate::light::lut(self.tint);
        let bulbs: Vec<Color> = self.holiday.garland[..self.holiday.bulbs.max(1)].to_vec();
        let mut rects: Vec<Rect> = Vec::new();
        for &(oi, pi, kit) in due {
            let (oi, pi) = (oi as usize, pi as usize);
            if oi >= self.windows.objs.len() {
                continue;
            }
            if kit {
                let Some(mut pane) = self.windows.objs[oi].kit.get(pi).cloned() else { continue };
                if pane.open == pane.open_to {
                    continue;
                }
                let mut spill = std::mem::take(&mut pane.spill);
                let (lit, to) = (pane.lit, pane.open_to);
                let looks = pane.looks;
                if let Some(r) = self.paint_kit_pane(&pane, lit, to, looks, false, night, &lut, &bulbs, &mut spill) {
                    rects.push(r);
                }
                pane.spill = spill;
                pane.open = to;
                self.windows.objs[oi].kit[pi] = pane;
            } else {
                let Some(mut pane) = self.windows.objs[oi].panes.get(pi).cloned() else { continue };
                if pane.open == pane.open_to {
                    continue;
                }
                let face = self.windows.objs[oi].faces[pane.face as usize];
                let mut spill = std::mem::take(&mut pane.spill);
                let (lit, to) = (pane.lit, pane.open_to);
                let look = pane.look;
                if let Some(r) = self.paint_engine_pane(&face, &pane, lit, to, look, &lut, &bulbs, &mut spill) {
                    rects.push(r);
                }
                pane.spill = spill;
                pane.open = to;
                self.windows.objs[oi].panes[pi] = pane;
            }
        }
        for r in rects {
            self.mark_rect(r);
        }
    }

    /// B72: hand a kit pane to its building's record.
    fn windows_kit_add(&mut self, key: u32, p: crate::windows::KitPane) {
        self.windows.add_kit(key, p);
    }

    /// B72: how many switchable window panes the city has, and how many are lit
    /// (tools and handbacks).
    pub fn window_counts(&self) -> (usize, usize) {
        (self.windows.pane_count(), self.windows.lit_count())
    }

    /// B72: (anchor x, y, panes, lit panes) per building with windows (tools).
    pub fn window_objs(&self) -> Vec<((i32, i32), usize, usize)> {
        self.windows
            .objs
            .iter()
            .filter(|o| !o.panes.is_empty() || !o.kit.is_empty())
            .map(|o| {
                let lit = o.panes.iter().filter(|p| p.lit).count() + o.kit.iter().filter(|p| p.lit).count();
                (
                    ((o.key >> 16) as i32, (o.key & 0xFFFF) as i32),
                    o.panes.len() + o.kit.len(),
                    lit,
                )
            })
            .collect()
    }

    /// B72: where a lot's foot sits on screen (tools).
    pub fn lot_screen(&self, x: i32, y: i32, level: u8) -> (f32, f32) {
        self.cam
            .project(x as f32, y as f32, level as i32 * crate::iso::height_unit())
    }

    /// B72: how many lit panes carry a spill, and how many spill pixels.
    pub fn spill_stats(&self) -> (usize, usize) {
        let mut panes = 0;
        let mut px = 0;
        for o in &self.windows.objs {
            for p in &o.panes {
                if !p.spill.is_empty() {
                    panes += 1;
                    px += p.spill.len();
                }
            }
            for p in &o.kit {
                if !p.spill.is_empty() {
                    panes += 1;
                    px += p.spill.len();
                }
            }
        }
        (panes, px)
    }

    /// B72: (unplanned objects with panes, their panes) — the horizon belt.
    pub fn window_unplanned(&self) -> (usize, usize) {
        self.windows
            .objs
            .iter()
            .filter(|o| !o.planned)
            .fold((0, 0), |(n, p), o| (n + 1, p + o.panes.len() + o.kit.len()))
    }

    /// B72: panes switched (a light on or off) since the scene was built.
    pub fn window_switches(&self) -> u64 {
        self.windows.switches
    }

    /// B72: bring every pane (or the ones listed) to the light its building's
    /// lights and the sky's darkness ask for. A pane that does not change costs
    /// a hash and a compare — nothing is repainted, nothing is damaged.
    ///
    /// The whole field in one call is the full pass's way, and a tool's. The
    /// wallpaper's end-of-pass repaint is sliced instead (B303): see
    /// [`Self::refresh_windows_slice`].
    fn refresh_windows(&mut self, only: Option<&[u32]>) {
        let mut cur = WinSlice::default();
        // (The slice's pane cap is there for the wallpaper's frames; a full pass drains it here.)
        while !self.refresh_windows_slice(&mut cur, only, f64::INFINITY) {}
    }

    /// B303: the walk above, from a cursor, stopping after `budget_ms`; answers
    /// whether every object is done.
    ///
    /// At the end of a weather pass every wall has been drawn over its panes, so
    /// the whole field has to be painted again — 38-47 ms in one frame at
    /// 7040x1440 (H269 r7, the `rb.windows` step). The wallpaper calls this a
    /// few milliseconds a frame with the publish held (`rebuild_work`); a full
    /// pass or a tool calls [`Self::refresh_windows`], which is one call.
    fn refresh_windows_slice(&mut self, cur: &mut WinSlice, only: Option<&[u32]>, budget_ms: f64) -> bool {
        let t0 = Instant::now();
        let mut panes = 0usize;
        if self.windows.is_empty() {
            *cur = WinSlice::default();
            self.win_slice_panes = 0;
            return true;
        }
        let night = crate::windows::night_of(self.glow);
        let lut = crate::light::lut(self.tint);
        let bulbs: Vec<Color> = self.holiday.garland[..self.holiday.bulbs.max(1)].to_vec();
        let open_state = if self.win_billow() { 3u8 } else { 2u8 };
        let anim_on = self.win_anim;
        let mut rects: Vec<Rect> = Vec::new();
        self.tag_window_uses();
        while cur.obj < self.windows.objs.len() {
            let oi = cur.obj;
            let key = self.windows.objs[oi].key;
            if let Some(only) = only {
                if !only.contains(&key) {
                    cur.obj += 1;
                    cur.pane = 0;
                    cur.kit = 0;
                    continue;
                }
            }
            let use_ = self.windows.objs[oi].use_;
            let lights = if self.windows.objs[oi].planned {
                self.windows.objs[oi].lights
            } else {
                // The horizon belt: no lots, no residents — its own plan.
                crate::windows::belt_lights(key, self.light.hour)
            };
            let force = self.windows.objs[oi].force;
            let open_mask = self.windows.objs[oi].open_mask;
            let anim = anim_on && !force;
            let n = self.windows.objs[oi].panes.len();
            while cur.pane < n {
                let pi = cur.pane;
                let (face, mut pane) = {
                    let p = &self.windows.objs[oi].panes[pi];
                    (self.windows.objs[oi].faces[p.face as usize], p.clone())
                };
                let want = face.pane_lit(lights, night, pane.col as i32, pane.row as i32);
                // B170: does this window stand open? Only a punched window opens.
                let slot = crate::windows::slot_of(&face, pane.col as i32, pane.row as i32);
                let want_open = if (open_mask >> slot) & 1 == 1 && matches!(face.grid, crate::windows::Grid::Punched { .. }) {
                    open_state
                } else {
                    0
                };
                let (new_open, timer) = crate::windows::step_open(pane.open, &mut pane.open_to, want_open, anim);
                let new_look = if want { self.engine_look(use_, key, &face, &pane) } else { 0 };
                if want == pane.lit && new_open == pane.open && new_look == pane.look && (!force || pane.kept) {
                    self.windows.objs[oi].panes[pi].open_to = pane.open_to;
                    self.windows.objs[oi].panes[pi].kept = false;
                } else {
                    let mut spill = std::mem::take(&mut pane.spill);
                    let painted = self.paint_engine_pane(&face, &pane, want, new_open, new_look, &lut, &bulbs, &mut spill);
                    pane.spill = spill;
                    if let Some(r) = painted {
                        rects.push(r);
                        self.windows.count_switch();
                    }
                    pane.lit = want;
                    pane.open = new_open;
                    pane.look = new_look;
                    pane.kept = false;
                    self.windows.objs[oi].panes[pi] = pane;
                    if timer {
                        self.win_swing.push((oi as u32, pi as u32, false, crate::windows::swing_secs(&face, pi as u32)));
                    }
                }
                cur.pane += 1;
                panes += 1;
                if panes >= WIN_SLICE_PANES || t0.elapsed().as_secs_f64() * 1000.0 >= budget_ms {
                    break;
                }
            }
            if cur.pane < n {
                break;
            }
            let nk = self.windows.objs[oi].kit.len();
            while cur.kit < nk {
                let ki = cur.kit;
                let (want, want_open) = {
                    let p = &self.windows.objs[oi].kit[ki];
                    let mut wo = 0u32;
                    for k in 0..p.segs.len() {
                        if (open_mask >> p.open_slot(k)) & 1 == 1 {
                            wo |= (open_state as u32) << (4 * k);
                        }
                    }
                    (p.want(lights, night), wo)
                };
                let new_looks = if want { self.kit_looks(use_, key, &self.windows.objs[oi].kit[ki]) } else { [0; 8] };
                let mut pane = self.windows.objs[oi].kit[ki].clone();
                let (new_open, timer) = crate::windows::step_open_kit(pane.open, &mut pane.open_to, want_open, anim);
                if want == pane.lit && new_open == pane.open && new_looks == pane.looks && (!force || pane.kept) {
                    self.windows.objs[oi].kit[ki].open_to = pane.open_to;
                    self.windows.objs[oi].kit[ki].kept = false;
                } else {
                    let mut spill = std::mem::take(&mut pane.spill);
                    let painted = self.paint_kit_pane(&pane, want, new_open, new_looks, false, night, &lut, &bulbs, &mut spill);
                    pane.spill = spill;
                    if let Some(r) = painted {
                        rects.push(r);
                        self.windows.count_switch();
                    }
                    pane.lit = want;
                    pane.open = new_open;
                    pane.looks = new_looks;
                    pane.kept = false;
                    self.windows.objs[oi].kit[ki] = pane;
                    if timer {
                        self.win_swing.push((oi as u32, ki as u32, true, crate::windows::swing_secs_kit(ki as u32)));
                    }
                }
                cur.kit += 1;
                panes += 1;
                if panes >= WIN_SLICE_PANES || t0.elapsed().as_secs_f64() * 1000.0 >= budget_ms {
                    break;
                }
            }
            if cur.kit < nk {
                break;
            }
            if force {
                self.windows.objs[oi].force = false;
                self.windows.objs[oi].painted = true;
            }
            cur.obj += 1;
            cur.pane = 0;
            cur.kit = 0;
            if t0.elapsed().as_secs_f64() * 1000.0 >= budget_ms {
                break;
            }
        }
        // B104g: this used to answer "more than 400 panes switched" with a
        // **full frame** — 10.1 Mpx of composite for what are, at most, a few
        // thousand 10x8-pixel panes. When the clock moves ten minutes at once
        // (a bench step, a resume from sleep, a world loaded at a new hour) that
        // was a full frame every time. The panes go in as panes: `take_pending`
        // decides between the cell grid and exact boxes and prices the result.
        for r in rects {
            self.mark_rect(r);
        }
        self.win_slice_panes = panes;
        cur.obj >= self.windows.objs.len()
    }

    /// B303: panes the last end-of-pass window slice walked, and how many slices
    /// that pass has taken (`(panes, slices)`). A tool and a test measure the
    /// spread with these; the wallpaper itself does not read them.
    pub fn window_slice_stats(&self) -> (usize, u32) {
        (self.win_slice_panes, self.win_slice_count)
    }

    /// B72: switch one engine-drawn pane. Every pixel is written only when the
    /// layer still holds this pane's own colour there (lit or dark), so a
    /// building drawn in front of it is never clobbered.
    fn paint_engine_pane(
        &mut self,
        face: &crate::windows::Face,
        pane: &crate::windows::Pane,
        want: bool,
        want_open: u8,
        want_look: u16,
        lut: &crate::light::Lut,
        bulbs: &[Color],
        spill: &mut Vec<(u32, Color)>,
    ) -> Option<Rect> {
        use crate::windows::Hit;
        let (col, row) = (pane.col as i32, pane.row as i32);
        let r = face
            .cell_rect(col, row)
            .intersect(&self.land_clip());
        if r.is_empty() {
            return None;
        }
        let w = self.width();
        let mut any = false;
        let mut done = Rect::new(r.x0, r.y0, r.x0, r.y0);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let Some((up, vp)) = face.map.at(x, y) else {
                    continue;
                };
                if face.cell_of(up, vp) != (col, row) {
                    continue;
                }
                let (Hit::Ink(old), Hit::Ink(new)) =
                    (
                    face.pane_px_state(up, vp, pane.lit, pane.open, pane.look, col, row),
                    face.pane_px_state(up, vp, want, want_open, want_look, col, row),
                )
                else {
                    continue;
                };
                if old == new {
                    continue;
                }
                let i = y as usize * w + x as usize;
                let cur = self.static_layer.px()[i] & 0x00FF_FFFF;
                // Only this pane's own pixels: dark or lit, nothing else.
                if cur != (old & 0x00FF_FFFF) && cur != (new & 0x00FF_FFFF) {
                    continue;
                }
                // B165: a lit pane is a light of its own tone: emissive, so the
                // night's ambient multiply does not eat it. B174: emissive in the
                // static layer too (as the lit spill below is): every re-tint and
                // every dirty-rect flush re-derives the pane from that layer, and a
                // `TAG_BUILT` pane in one of the B165 tones was dimmed to near dark
                // by the first light step after it came on.
                let tagged = palette::with_alpha(new, if want { 0xFE } else { crate::framebuffer::TAG_BUILT });
                self.static_layer.px_mut()[i] = tagged;
                self.tinted_static.px_mut()[i] = night_pixel(tagged, lut, bulbs);
                if !any {
                    done = Rect::new(x, y, x + 1, y + 1);
                    any = true;
                } else {
                    done = done.union(&Rect::new(x, y, x + 1, y + 1));
                }
            }
        }
        // B72 round 2: the light on the wall/ground under a lit window. Cheap,
        // and it is what makes a house read as glowing at 1x rather than as a
        // bright rectangle stuck on a dark wall.
        // Below the window's own box, never on it: three rows of wall, sill or
        // pavement in front of it.
        let spill_rect = Rect::new(r.x0, r.y1 + 1, r.x1, r.y1 + 4);
        let spill = if want && WINDOW_SPILL {
            self.spill_on(&spill_rect, spill, &lut, &bulbs)
        } else if !spill.is_empty() {
            self.spill_off(spill, &lut, &bulbs)
        } else {
            None
        };
        if let Some(sr) = spill {
            if !any {
                done = sr;
                any = true;
            } else {
                done = done.union(&sr);
            }
        }
        if any {
            Some(done)
        } else {
            None
        }
    }

    /// B72 round 2: light a window's spill — a soft warm wash on the wall or
    /// ground under it, three rows deep and two pixels wider than the pane. The
    /// pixels it covers are remembered, so switching the light off restores them
    /// exactly (and a nearer building's pixels are never touched: a pixel that
    /// is not "empty ground" is left alone).
    fn spill_on(
        &mut self,
        r: &Rect,
        store: &mut Vec<(u32, Color)>,
        lut: &crate::light::Lut,
        bulbs: &[Color],
    ) -> Option<Rect> {
        let r = r.intersect(&self.land_clip());
        if r.is_empty() {
            return None;
        }
        let w = self.width();
        let mut any = false;
        let mut done = Rect::new(r.x0, r.y0, r.x0, r.y0);
        let mid = (r.x0 + r.x1) as f32 * 0.5;
        let half = ((r.x1 - r.x0) as f32 * 0.5).max(1.0);
        for y in r.y0..r.y1 {
            // Dimmer with every row away from the window, and towards its sides,
            // so it reads as a wash of light rather than a stamped rectangle.
            let row = 1.0 - 0.30 * (y - r.y0) as f32 / (r.y1 - r.y0).max(1) as f32;
            for x in r.x0..r.x1 {
                let side = 1.0 - 0.55 * ((x as f32 + 0.5 - mid).abs() / half).clamp(0.0, 1.0);
                let fall = row * side;
                let i = y as usize * w + x as usize;
                let cur = self.static_layer.px()[i];
                let rgb = cur & 0x00FF_FFFF;
                let dark = (rgb >> 16) + (rgb >> 8 & 0xFF) + (rgb & 0xFF) < 300;
                // Only a dark surface takes the spill — never a roof, a tree, a
                // bright wall, or something drawn over the window.
                if !dark || fall < 0.25 {
                    continue;
                }
                let warm = crate::palette::mix(rgb | 0xFF00_0000, pal::WINDOW_LIT, 0.42 * fall);
                if store.len() < 96 {
                    store.push((i as u32, cur));
                }
                // Emissive (0xFE): the night's ambient multiply must not eat the
                // very light it is the shadow of. The spill is light, not paint.
                let tagged = crate::palette::with_alpha(warm, 0xFE);
                self.static_layer.px_mut()[i] = tagged;
                self.tinted_static.px_mut()[i] = night_pixel(tagged, lut, bulbs);
                if !any {
                    done = Rect::new(x, y, x + 1, y + 1);
                    any = true;
                } else {
                    done = done.union(&Rect::new(x, y, x + 1, y + 1));
                }
            }
        }
        if any {
            Some(done)
        } else {
            None
        }
    }

    /// B72 round 2: put a window's spill back exactly as it was.
    fn spill_off(
        &mut self,
        store: &mut Vec<(u32, Color)>,
        lut: &crate::light::Lut,
        bulbs: &[Color],
    ) -> Option<Rect> {
        if store.is_empty() {
            return None;
        }
        let mut any = false;
        let mut done = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &(i, c) in store.iter() {
            let (x, y) = ((i as usize % self.width()) as i32, (i as usize / self.width()) as i32);
            self.static_layer.px_mut()[i as usize] = c;
            self.tinted_static.px_mut()[i as usize] = night_pixel(c, lut, bulbs);
            if !any {
                done = Rect::new(x, y, x + 1, y + 1);
                any = true;
            } else {
                done = done.union(&Rect::new(x, y, x + 1, y + 1));
            }
        }
        store.clear();
        if any {
            Some(done)
        } else {
            None
        }
    }

    /// B72: switch one kit-sprite pane. Its dark pixels come from the sprite
    /// itself, so a window that goes out is exactly the art it was baked as.
    fn paint_kit_pane(
        &mut self,
        p: &crate::windows::KitPane,
        want: bool,
        new_open: u32,
        new_looks: [u16; 8],
        rooms_only: bool,
        night: f32,
        lut: &crate::light::Lut,
        bulbs: &[Color],
        spill: &mut Vec<(u32, Color)>,
    ) -> Option<Rect> {
        let r = p.rect().intersect(&self.land_clip());
        if r.is_empty() {
            return None;
        }
        let w = self.width();
        let mut any = false;
        let mut done = Rect::new(r.x0, r.y0, r.x0, r.y0);
        // B81: someone at the window? Bounds of the glass, once. B165: the same
        // bounds give each pixel its place down the pane for the blind and the
        // fall of light, and the pane's own hash its tone.
        let (mut gx0, mut gy0, mut gx1, mut gy1) = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
        for &(px, py) in &p.px {
            gx0 = gx0.min(px);
            gy0 = gy0.min(py);
            gx1 = gx1.max(px);
            gy1 = gy1.max(py);
        }
        let h = crate::windows::kit_at(p.spr, p.ox as i32, p.oy as i32) as u32
            | (crate::windows::kit_at(p.spr ^ 0x51, p.oy as i32, p.ox as i32) as u32) << 8
            | (crate::windows::kit_at(p.spr ^ 0xA7, p.ox as i32 ^ 5, p.oy as i32) as u32) << 16;
        // Per pane, not per sprite (a building's panes share its origin), and a big
        // merged pane never takes the cool TV tone: a facade-sized blue slab is wrong.
        let mut tone_h = (h ^ (gx0 as u32).wrapping_mul(0x85EB_CA6B) ^ (gy0 as u32).wrapping_mul(0xC2B2_AE35))
            .wrapping_mul(0x9E37_79B1);
        tone_h ^= tone_h >> 13;
        if p.px.len() > 40 && crate::windows::lit_tone(tone_h).0 == crate::palette::rgb(0x86, 0xAE, 0xDA) {
            tone_h = (tone_h & !0xFF0) | (0x60 << 4);
        }
        let gh_f = (gy1 - gy0 + 1).max(1) as f32;
        // B165 r2: a sliver (a pane clipped by the wall's edge) is never a lit
        // window; it stays the dark glass it was baked as.
        let eligible = (gx1 - gx0 + 1) >= 2 && (gy1 - gy0 + 1) >= 3 && p.px.len() >= 6;
        let want = want && eligible;
        // B170: only a pane big enough to hold a sash opens.
        let (old_lit, old_open) = (p.lit && eligible, p.open);
        // B249: the room behind each window run (B81's per-building silhouette,
        // which put the same person in every lit window of a tower, is gone).
        let old_looks = p.looks;
        let gw_i = (gx1 - gx0 + 1) as i32;
        let open_hash = tone_h.wrapping_mul(0x85EB_CA6B) ^ (tone_h >> 11);
        // B249: when only rooms moved on (the light and the sashes as they were),
        // only those rooms' pixels can change.
        let rooms_only = rooms_only && want == old_lit && new_open == old_open;
        for (pidx, &(px, py)) in p.px.iter().enumerate() {
            if rooms_only {
                match p.room_of.get(pidx) {
                    Some(&k) if k != 255 && old_looks[k as usize] != new_looks[k as usize] => {}
                    _ => continue,
                }
            }
            let x = p.ox as i32 + px as i32;
            let y = p.oy as i32 + py as i32;
            if x < r.x0 || x >= r.x1 || y < r.y0 || y >= r.y1 {
                continue;
            }
            let sx = px as usize;
            let sy = py as usize;
            let dark = self
                .kit
                .get(p.spr as usize)
                .filter(|k| sx < k.w && sy < k.h)
                .map(|k| k.px[sy * k.w + sx]);
            let Some(dark) = dark else { continue };
            if dark == crate::palette::transparent() {
                continue;
            }
            // A pane's own pixels in any of its states: dark glass, light, the
            // person standing in the light, or (B170) the window standing open.
            let lit_c = crate::palette::with_alpha(
                crate::windows::lit_px(tone_h, (py - gy0) as f32 / gh_f),
                0xFE,
            );
            // B165: a wide curtain-wall cell is two lights with a mullion between
            // them, and the sill row is in shadow, so a pane reads as a window
            // and not as a block.
            let mullion = gw_i >= 9 && (px - gx0) as i32 == gw_i / 2;
            let lit_c = if mullion {
                crate::palette::with_alpha(crate::palette::shade(lit_c, 0.35), 0xFE)
            } else {
                lit_c
            };
            // B170: which window of the column is this pixel in?
            let seg = p.seg_of.get(pidx).copied().filter(|&k| k != 255).map(|k| k as usize);
            // B249: which room of the pane is this pixel in?
            let room = p.room_of.get(pidx).copied().filter(|&k| k != 255).map(|k| k as usize);
            let col_of = |lit_f: bool, open_all: u32, looks: &[u16; 8]| -> Color {
                let open_s = seg.map(|k| ((open_all >> (4 * k)) & 15) as u8).unwrap_or(0);
                if let (true, Some(k)) = (open_s > 0, seg) {
                    let sg = &p.segs[k];
                    let c = (px - sg.x0) as usize;
                    let base = if lit_f { lit_c } else { dark };
                    return crate::palette::with_alpha(
                        crate::windows::open_glass_px(
                            c as f32,
                            (py - sg.top[c]) as f32,
                            (sg.x1 - sg.x0 + 1) as f32,
                            (sg.bot[c] - sg.top[c] + 1) as f32,
                            open_hash ^ (k as u32).wrapping_mul(0x9E37_79B1),
                            open_s,
                            lit_f,
                            base,
                        ),
                        // A lit room is a light of its own; an open window into a dark
                        // room is just dark glass that the night tints like the wall.
                        if lit_f { 0xFE } else { (dark >> 24) as u8 },
                    );
                }
                if lit_f {
                    match room {
                        Some(k) if looks[k] != 0 && !mullion => {
                            let sg = &p.rooms[k];
                            let c = (px - sg.x0) as usize;
                            crate::palette::with_alpha(
                                crate::interiors::px(
                                    looks[k],
                                    c as i32,
                                    (py - sg.top[c]) as i32,
                                    (sg.x1 - sg.x0 + 1) as i32,
                                    (sg.bot[c] - sg.top[c] + 1) as i32,
                                    lit_c,
                                    kit_window_hash(p, k),
                                ),
                                0xFE,
                            )
                        }
                        _ => lit_c,
                    }
                } else {
                    dark
                }
            };
            let col = col_of(want, new_open, &new_looks);
            let old_c = col_of(old_lit, old_open, &old_looks);
            let i = y as usize * w + x as usize;
            // B240 r2: a nearer building drawn over this pixel owns it now,
            // whatever its colour (see `KitPane::zkey`).
            if !p.owns(self.static_layer.depth(), w, x, y) {
                continue;
            }
            let cur = self.static_layer.px()[i] & 0x00FF_FFFF;
            // Only this pane's own pixels: its dark glass or its light.
            let ink = crate::palette::with_alpha(col, 0xFF);
            // (the lit colour and the old room's: a pane being switched off may
            // hold either, and the dusk may have changed `night` since)
            if cur != (dark & 0x00FF_FFFF)
                && cur != (ink & 0x00FF_FFFF)
                && cur != (lit_c & 0x00FF_FFFF)
                && cur != (old_c & 0x00FF_FFFF)
            {
                continue;
            }
            // B174: a lit pane stays emissive in the static layer (see the
            // engine pane above): a re-tint must not dim it.
            let tagged = crate::palette::with_alpha(col, if want { 0xFE } else { crate::framebuffer::TAG_BUILT });
            self.static_layer.px_mut()[i] = tagged;
            self.tinted_static.px_mut()[i] = night_pixel(tagged, lut, bulbs);
            if !any {
                done = Rect::new(x, y, x + 1, y + 1);
                any = true;
            } else {
                done = done.union(&Rect::new(x, y, x + 1, y + 1));
            }
        }
        // B72 round 2: the same warm wash under a kit window.
        let sr = Rect::new(r.x0, r.y1 + 1, r.x1, r.y1 + 4);
        let oily = if want && WINDOW_SPILL {
            self.spill_on(&sr, spill, lut, bulbs)
        } else if !spill.is_empty() {
            self.spill_off(spill, lut, bulbs)
        } else {
            None
        };
        if let Some(sr) = oily {
            if !any {
                done = sr;
                any = true;
            } else {
                done = done.union(&sr);
            }
        }
        if any {
            Some(done)
        } else {
            None
        }
    }

    /// Recompute the per-row opacity of the tinted static layer (D71).
    fn refresh_opaque_rows(&mut self) {
        let w = self.width();
        let rows = self.height();
        // B84: rows above the land line are sky, not layer: false, and not read
        // (the composite never copies the static layer there).
        let row0 = self.static_row0().min(rows);
        self.static_opaque.clear();
        self.static_opaque.reserve(rows);
        self.static_opaque.resize(row0, false);
        let px = self.tinted_static.px();
        for y in row0..rows {
            let row = &px[y * w..(y + 1) * w];
            self.static_opaque.push(row.iter().all(|&p| p != TRANSPARENT));
        }
    }

    /// B42f/B42g: the warm pools the installed street lights throw on the road
    /// and pavement, brighter where several lamps stand close together.
    ///
    /// Painted into the **static** layer (where the ground/prop/building tags
    /// still exist, so a pool cannot light a roof or a tree crown — that is what
    /// went wrong in B42f), and each pool pixel is tagged emissive (`0xFE`) so
    /// the night tint keeps it bright without the pools stacking on every
    /// re-tint.
    /// B269: what the lamps' pools depend on, apart from the ground under them: while it stands, every
    /// pool outside a repaint is drawn already.
    fn lamp_sig(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.glow.to_bits().hash(&mut h);
        self.tech.lamp_base.hash(&mut h);
        for &(x, y) in self.street.lamps.iter() {
            (x, y, self.civic.stat.is_dark(x, y), self.tech.lamps.get(&(x, y))).hash(&mut h);
        }
        h.finish()
    }

    fn draw_lamp_pools(&mut self, rect: Rect) {
        if self.glow <= 0.35 || self.street.lamps.is_empty() {
            return;
        }
        let rect = rect.intersect(&self.land_clip());
        if rect.is_empty() {
            return;
        }
        let layer = Rect::from_size(self.width(), self.height()).intersect(&self.land_clip());
        let glow = self.glow;
        let mut pools: Vec<(i32, i32, u8)> = Vec::new();
        let set: std::collections::HashSet<(i32, i32)> = self.street.lamps.iter().copied().collect();
        for &(x, y) in self.street.lamps.iter() {
            // B52: a blackout's lamps throw no light.
            if self.civic.stat.is_dark(x, y) {
                continue;
            }
            let (sx, sy) = self.cam.project(x as f32 + 0.5, y as f32 + 0.5, 0);
            // The lamps the layer has, and of those the ones a repaint can meet (wide: a pool's light reaches
            // past its lamp, and a small repaint must find every one).
            let b = Rect::new(sx as i32 - 34, sy as i32 - 34, sx as i32 + 34, sy as i32 + 24);
            let wide = Rect::new(sx as i32 - 64, sy as i32 - 110, sx as i32 + 64, sy as i32 + 64);
            if !b.intersects(&layer) || !wide.intersects(&rect) {
                continue;
            }
            let mut near = 0u8;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    if (dx != 0 || dy != 0) && set.contains(&(x + dx, y + dy)) {
                        near = near.saturating_add(1);
                    }
                }
            }
            pools.push((x, y, near));
        }
        if pools.is_empty() {
            return;
        }
        let cam = self.cam;
        let map = &self.map;
        let fb = &mut self.static_layer;
        fb.set_clip(rect);
        let levels = self.tech.lamps.clone();
        let base = self.tech.lamp_base;
        for (x, y, near) in pools {
            let level = levels.get(&(x, y)).copied().unwrap_or(base);
            crate::street::draw_lamp_pool(fb, &cam, map, x, y, glow, near, level);
        }
        fb.reset_clip();
    }

    /// Per-row haze amount, 0 far down the map and **1.0 only at the very back
    /// row** (B42b). Because it reaches 1.0 exactly where the map meets the sky
    /// band, the last row of ground *is* the colour painted behind it and there
    /// is no seam to see — the old model started at full strength, which read as
    /// a flat slab with a hard top edge.
    /// The ground's own haze, and past it the far water still greys and
    /// flattens towards the horizon: a boat there is a distant boat (B91).
    fn boat_haze_rows(&self) -> Vec<f32> {
        let mut rows = self.haze_profile();
        let reach = ((self.height() - self.sky_h) as f32 * 0.22).clamp(60.0, 220.0);
        for (y, slot) in rows.iter_mut().enumerate() {
            // Rows above the sky line (the belt's far water) are the furthest of all.
            let d = (y as f32 - self.sky_h as f32).max(0.0);
            let far = (1.0 - d / reach).max(0.0);
            let top = if y < self.sky_h { 0.95 } else { 0.85 };
            *slot = slot.max(far.powf(1.3) * top);
        }
        rows
    }

    fn haze_profile(&self) -> Vec<f32> {
        let h = self.height();
        let mut out = vec![0.0f32; h];
        if self.sky_h == 0 || h <= self.sky_h {
            return out;
        }
        let flat = haze_flat() as f32;
        let fade = (self.haze_depth() - flat).max(1.0);
        // B109d: aerial perspective follows the weather. A clear day carries a
        // light veil that grows with distance (a little paler and bluer, as in
        // the reference images); fog and rain thicken it and widen the strip
        // that dissolves at the very back.
        let wx = &self.weather;
        let murk = (wx.fog.clamp(0.0, 1.0) + 0.6 * wx.rain.clamp(0.0, 1.0)
            + 0.5 * wx.dust.clamp(0.0, 1.0))
        .clamp(0.0, 1.0);
        // B298: a look scales the clear day's aerial veil (not the weather's
        // murk, which must still read, nor the far strip that hides the map's edge).
        let veil = (0.14 * crate::look::params().haze + 0.55 * murk).min(0.95);
        let strip = 0.24 + 0.36 * murk;
        for (k, slot) in out.iter_mut().enumerate() {
            let d = k as f32 - self.sky_h as f32;
            if d < flat {
                // The rows above the land line, and the first few px below it, are air.
                *slot = 1.0;
                continue;
            }
            let depth = d - flat;
            if depth >= fade {
                break;
            }
            let v = 1.0 - depth / fade; // 1 at the back, 0 at the front
            let aerial = veil * v;
            let t = ((v - (1.0 - strip)) / strip).clamp(0.0, 1.0);
            let dis = t * t * (3.0 - 2.0 * t);
            *slot = aerial + (1.0 - aerial) * dis;
        }
        out
    }

    /// How deep the haze band runs, in rows below the horizon. Deep enough to
    /// read as distance rather than a band; a third of the land is plenty.
    fn haze_depth(&self) -> f32 {
        let land = (self.height() - self.sky_h) as f32;
        // B109c: the haze reads each pixel's depth row (`HazeElev`), so a tall
        // hill is not hazed by its height and the band keeps its full depth.
        // The plateau at its top (`haze_flat`) is part of it.
        // B192: the same share of the land as on the product view (320 px of
        // 1008), so a small screen's map is not mostly haze: the back rows'
        // ground, trees and props would dissolve into the air while standing
        // up in it (floating). The cap keeps the 7040x1440 view exactly as it was.
        haze_flat() as f32 + (land * 0.55).clamp(70.0, 320.0).min((land * 0.3175).max(70.0))
    }

    pub fn set_city(&mut self, objects: Vec<CityObj>) {
        // B61d: the wallpaper hands the city over on every frame while anything
        // is being built (a site's crews move on sim time), and this used to
        // dirty and re-rasterise the whole footprint of every lot each time —
        // 1385 lots at day 25, ~5 ms a frame of terrain and buildings repainted
        // for a city that had not changed. The object's `t` is the only field
        // that moves per frame and it does not reach the picture (`life()`, the
        // one reader, is not drawn), so an otherwise identical list is a no-op.
        if self.city.len() == objects.len()
            && self
                .city
                .iter()
                .zip(objects.iter())
                .all(|(a, b)| a.same_lot(b))
        {
            return;
        }
        // Dirty the tiles of both the old and the new set — but only the lots
        // that actually changed (B78: an ageing district changes a handful of
        // buildings an hour, and dirtying all 1 200 lots for that would repaint
        // the whole static layer).
        let mut dirty: Vec<(i32, i32)> = Vec::new();
        let mut sprite_dirty: Vec<Rect> = Vec::new();
        let n = self.city.len().max(objects.len());
        for i in 0..n {
            let (a, b) = (self.city.get(i), objects.get(i));
            if let (Some(a), Some(b)) = (a, b) {
                if a.same_lot(b) {
                    continue;
                }
            }
            for o in a.into_iter().chain(b.into_iter()) {
                for ty in o.y - 1..o.y + o.h + 1 {
                    for tx in o.x - 1..o.x + o.w + 1 {
                        dirty.push((tx, ty));
                    }
                }
                // B184: a tower reaches far above its lot's tiles: its whole
                // sprite is repainted, or a new tower shows only up to the lot's
                // tile rects and an old one leaves its top behind.
                if let Some(r) = kit_rect(&self.cam, o, &self.kit).filter(|_| !b184_off()) {
                    sprite_dirty.push(r.expanded(4));
                }
            }
        }
        let soft = crate::steps::timed("sc.install", || self.install_city(objects));
        for (x, y) in dirty.into_iter().chain(soft) {
            self.dirty_tile(x, y);
        }
        let layer = self.static_layer.bounds();
        for r in sprite_dirty {
            let r = r.intersect(&layer);
            if !r.is_empty() {
                self.dirty.push(r);
            }
        }
        // Objects live in the static layer, so the repaint has to happen here:
        // forgetting this is what made H6 render roads with no buildings.
        crate::steps::timed("sc.flush", || self.flush_soon());
    }

    /// The kit sprites the scene is drawing (B76 r3: a debug/report hook).
    pub fn kit_sprites(&self) -> &[KitSprite] {
        &self.kit
    }

    /// Hand the scene pre-rendered building sprites (B33). Call before
    /// `set_city`: the objects index into this list.
    pub fn set_kit_sprites(&mut self, kit: Vec<KitSprite>) {
        self.kit = kit;
        self.field_dirty = true;
        self.rebuild_static();
        self.retint_static();
        self.mark_full();
    }

    /// Append sprites built since the last call (B34). Indices already handed to
    /// objects stay valid, and nothing is redrawn until the caller's `set_city`
    /// repaints the tiles that use them.
    pub fn push_kit_sprites(&mut self, extra: Vec<KitSprite>) {
        self.kit.extend(extra);
        self.field_dirty = true;
    }

    /// B269: sprites put in their slots (a slot past the end is new). No lot wears them yet.
    pub fn put_kit(&mut self, sprites: Vec<(usize, KitSprite)>) {
        for (i, k) in sprites {
            match self.kit.get_mut(i) {
                Some(slot) => *slot = k,
                None => {
                    debug_assert_eq!(i, self.kit.len());
                    self.kit.push(k);
                }
            }
        }
    }

    /// The lots' sprites are others now: the shadow field reads them.
    pub fn kit_changed(&mut self) {
        self.field_dirty = true;
    }

    /// B269: of these slots, those no lot wears and no recorded window is of; their sprites are let go.
    pub fn drop_kit(&mut self, slots: &[u16]) -> Vec<u16> {
        let mut used: std::collections::HashSet<u32> = self.city.iter().filter(|o| o.kit > 0).map(|o| o.kit as u32 - 1).collect();
        used.extend(self.windows.objs.iter().flat_map(|o| o.kit.iter().map(|p| p.spr)));
        let out: Vec<u16> = slots.iter().copied().filter(|&i| !used.contains(&(i as u32))).collect();
        for &i in &out {
            if let Some(k) = self.kit.get_mut(i as usize) {
                (k.w, k.h, k.px) = (1, 1, std::sync::Arc::new(KitPixels::from_colors(&[0])));
                (k.lights, k.panes, k.surf, k.fences) = Default::default();
            }
        }
        out
    }

    /// B269: the lots as they stand wear other sprites (`objects` is the same city, only `kit` may differ).
    /// False, and nothing is done, if the city is another by now. The repaint is spread as for any change.
    pub fn swap_kit(&mut self, objects: &[CityObj]) -> bool {
        let same = self.city.len() == objects.len()
            && self.city.iter().zip(objects).all(|(a, b)| a.same_lot(&CityObj { kit: a.kit, ..b.clone() }));
        if !same {
            return false;
        }
        let layer = self.static_layer.bounds();
        for (i, b) in objects.iter().enumerate() {
            let was = self.city[i].kit;
            if was == b.kit {
                continue;
            }
            for ty in b.y - 1..b.y + b.h + 1 {
                for tx in b.x - 1..b.x + b.w + 1 {
                    self.dirty_tile(tx, ty);
                }
            }
            for kit in [was, b.kit] {
                self.city[i].kit = kit;
                if let Some(r) = kit_rect(&self.cam, &self.city[i], &self.kit).filter(|_| !b184_off()) {
                    let r = r.expanded(4).intersect(&layer);
                    if !r.is_empty() {
                        self.dirty.push(r);
                    }
                }
            }
            // What `install_city` derives from the sprites: how far drawing reaches (it may only grow
            // here) and, below, the signs. Nothing else of it reads `kit`.
            let o = &self.city[i];
            let ob = obj_draw_bounds(&self.cam, o, &self.kit);
            self.above_top = self.above_top.min(ob.y0).max(self.land_top());
            let o = &self.city[i];
            for sl in city_slices(&self.cam, o, i as u32) {
                if sl.d.max(0) < self.city_diag.len() as i32 {
                    let base_y = self.cam.oy + sl.d.max(0) * half_h();
                    self.reach_down_px = self.reach_down_px.max(ob.y1 - base_y - half_h());
                    self.reach_up_city_px = self.reach_up_city_px.max(base_y - ob.y0 + half_h());
                }
            }
        }
        crate::steps::timed("ic.night", || self.plan_nightlife());
        self.sign_slot = -1;
        self.spec_invalidate();
        self.field_dirty = true;
        self.flush_soon();
        true
    }

    /// How many sprites the scene holds (B34: the caller keeps its own cache in
    /// step with this).
    pub fn kit_sprite_count(&self) -> usize {
        self.kit.len()
    }

    /// Set the pre-rendered building sprites and the city objects together and
    /// rebuild the static layer **once** (B34: startup used to rebuild it three
    /// times — once for the terrain, once when the sprites arrived and once for
    /// the city, which is most of the startup CPU burst).
    pub fn set_city_with_sprites(&mut self, kit: Vec<KitSprite>, objects: Vec<CityObj>) {
        self.kit = kit;
        let _ = self.install_city(objects);
        self.rebuild_static();
        self.retint_static();
        self.mark_full();
    }

    /// Install the objects and their painter-diagonal index (no drawing).
    fn install_city(&mut self, objects: Vec<CityObj>) -> Vec<(i32, i32)> {
        // B90: how high the tallest building reaches (rows above stay unscanned).
        let base_top = (self.sky_h as i32 - horizon_fade() - 160 * map::iso_consts::tile_k()).max(0);
        let mut top = base_top;
        for o in objects.iter() {
            top = top.min(obj_draw_bounds(&self.cam, o, &self.kit).y0);
        }
        self.above_top = top.max(self.land_top());
        let diags = self.city_diag.len();
        self.city_diag = vec![Vec::new(); diags];
        self.reach_down_px = self.reach_down_px.max(0);
        self.reach_up_city_px = 0;
        for (i, o) in objects.iter().enumerate() {
            // Sprites of the kit are painted in column slices (B100); engine
            // art keeps its one diagonal (it stamps its own depth keys).
            for sl in city_slices(&self.cam, o, i as u32) {
                let d = sl.d.max(0) as usize;
                if d < diags {
                    self.city_diag[d].push(sl);
                    // B169: how far this piece reaches past its base line.
                    let ob = obj_draw_bounds(&self.cam, o, &self.kit);
                    let base_y = self.cam.oy + d as i32 * half_h();
                    self.reach_down_px = self.reach_down_px.max(ob.y1 - base_y - half_h());
                    self.reach_up_city_px = self.reach_up_city_px.max(base_y - ob.y0 + half_h());
                }
            }
        }
        // Overhang pieces first (stable): see `CitySlice::ext`.
        for list in self.city_diag.iter_mut() {
            list.sort_by_key(|s| !s.ext);
        }
        // B43: the key each plot paints itself with, per tile, so a figure
        // standing on it can be drawn over the plot (a park has no walls).
        let (w, h) = (self.map.w, self.map.h);
        if self.city_key.len() != (w * h) as usize {
            self.city_key = vec![0; (w * h) as usize];
        }
        self.city_key.iter_mut().for_each(|k| *k = 0);
        for o in objects.iter() {
            // B65: what a figure standing on this plot is lifted to.
            //
            // A finished building's plot is lifted only to its *ground* key: the
            // figure may paint over the yard or the lawn, but the walls are a
            // solid a step above it, so a walker on the square under the clock
            // tower stays behind the shaft. Everything else — parks, plazas,
            // and every site under construction, which is open framework rather
            // than a wall — is lifted to the plot's building key, because there
            // the plot *is* the thing the figure has to stand in front of.
            // A car place's ground paints with a key under its first tile, so
            // the cars standing on it are drawn over the asphalt but behind the
            // canopy or the kiosk (those stamp their own keys, B59b).
            let solid = o.stage == Stage::Finished && !open_ground(o.kind) && !o.kind.is_car_place();
            // B100: a solid building's walls are painted in column slices, so a
            // figure on its plot is lifted to the ground key of the slice over
            // its own tile (for a square lot that is the far corner's, as
            // before; for a long lot it is the diagonal of the nearest ground
            // in that column).
            let slices = if solid { city_slices(&self.cam, o, 0) } else { Vec::new() };
            let d_at = |px: i32| slices.iter().find(|s| px >= s.x0 && px < s.x1).map(|s| s.d);
            let flat_key = if o.kind.is_car_place() {
                static_key(o.x + o.y - 1, true)
            } else {
                static_key(o.diagonal(), true)
            };
            let x0 = o.x.max(0);
            let y0 = o.y.max(0);
            let x1 = (o.x + o.w).min(w);
            let y1 = (o.y + o.h).min(h);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) as usize;
                    let key = if solid {
                        let hw = map::iso_consts::half_w();
                        let cx = self.cam.ox + (x - y) * hw;
                        let d = d_at(cx - hw / 2).max(d_at(cx + hw / 2)).unwrap_or(o.diagonal());
                        static_key(d, false)
                    } else {
                        flat_key
                    };
                    if key > self.city_key[i] {
                        self.city_key[i] = key;
                    }
                }
            }
        }
        // B195: the lots whose roof carries a venue, by tile (and no roof
        // lit until the sim says so again: the indices are the old city's).
        self.roof_lots.clear();
        self.roof_lit.clear();
        // B250 r2: only the roofs the static pass draws: a venue on a lot
        // behind the horizon has no building under it, so its people and its
        // lights must not be drawn either.
        let (land_y, frame_h) = (self.sky_h as i32, self.height());
        for (i, o) in objects.iter().enumerate() {
            if o.roof_venue().is_some() && !behind_horizon(&self.cam, o, land_y, frame_h) {
                for y in o.y..o.y + o.h {
                    for x in o.x..o.x + o.w {
                        self.roof_lots.insert((x, y), i as u32);
                    }
                }
            }
        }
        self.city = objects;
        self.driveways = crate::steps::timed("ic.driveways", || terrain::DrivewayLayer::build(&self.map, &self.city));
        // B154: a plot stands at its lot's level: things on it follow.
        self.actor_map = self.draw_map.clone();
        for o in self.city.iter() {
            for y in o.y.max(0)..(o.y + o.h).min(h) {
                for x in o.x.max(0)..(o.x + o.w).min(w) {
                    let i = (y * w + x) as usize;
                    self.actor_map.tiles[i].corner = self.map.tiles[i].corner;
                }
            }
        }
        crate::steps::timed("ic.night", || self.plan_nightlife());
        self.sign_slot = -1;
        self.spec_invalidate();
        // B43c: the plant for every site, and the old plant's pixels dirty.
        let old: Vec<Rect> = self.rigs.iter().map(|r| r.bounds).collect();
        for r in old {
            self.mark_rect(r);
        }
        self.rigs = crate::steps::timed("ic.rigs", || crate::rigs::rigs_for(&self.city, &self.cam, &self.map));
        let new: Vec<Rect> = self.rigs.iter().map(|r| r.bounds).collect();
        for r in new {
            self.mark_rect(r);
        }
        // B60: buildings are casters, so the height field is stale now.
        self.field_dirty = true;
        // B70: lots pin the ground under them.
        let soft = crate::steps::timed("ic.soft", || self.refresh_soft());
        // B74: the derived trees and the cleaning claims follow the lots.
        crate::steps::timed("ic.planting", || self.rebuild_planting());
        soft
    }

    fn plan_nightlife(&mut self) {
        // B73/D80: the nightlife plan, from the district ids the sim already put
        // on the lots. It is a city-change cost, never a per-frame one.
        let land = crate::nightlife::Land::of(self.map.biome);
        // A/B switch for the handback's before/after numbers: with no plan the
        // per-frame cost is the one B99d measured.
        let build_t = std::time::Instant::now();
        self.night = if std::env::var("CITYLIVE_NO_SIGNS").is_ok() {
            crate::nightlife::Plan::default()
        } else {
            crate::nightlife::build_in(
                &self.drawn_city(),
                &self.kit,
                &self.cam,
                land,
                self.width() as i32,
                self.height() as i32,
                self.town_stats,
                Some(&self.map),
            )
        };
        if std::env::var("CITYLIVE_SIGN_DEBUG").is_ok() {
            eprintln!(
                "nightlife: plan built in {:.2} ms for {} lots",
                build_t.elapsed().as_secs_f64() * 1000.0,
                self.city.len()
            );
        }
    }

    /// B74: rebuild the draw-time claims bitmap and the derived garden/street
    /// trees from the current map, city and fixtures. Cheap (a few scans), and
    /// idempotent, so it runs whenever the city or the fixtures change.
    fn rebuild_planting(&mut self) {
        // B74 A/B: `CITYLIVE_NO_DRAWN_TREES` renders the frame as if the
        // draw-time cleaning and the derived trees were absent (the "before" of
        // a before/after crop).
        if std::env::var("CITYLIVE_NO_DRAWN_TREES").is_ok() {
            self.claims.clear();
            self.derived.clear();
            return;
        }
        self.planting_stale = false;
        self.claims = crate::planting::build_claims(&self.map, &self.city, &self.fixtures);
        self.derived = crate::planting::derive_trees(&self.map, &self.city, &self.claims);
    }

    /// B74: how many derived trees the frame is drawing, and how many *stored*
    /// terrain props draw-time cleaning skipped — the numbers behind the "trees
    /// back, nothing on the roads/rails/walls" claim.
    pub fn planting_stats(&self) -> (usize, usize) {
        let derived = self.derived.iter().filter(|p| p.is_some()).count();
        let mut skipped = 0usize;
        for y in 0..self.map.h {
            for x in 0..self.map.w {
                let prop = self.map.at(x, y).prop;
                if prop != map::Prop::None && crate::planting::skip_prop(&self.map, &self.claims, x, y, prop)
                {
                    skipped += 1;
                }
            }
        }
        (derived, skipped)
    }

    /// Build a scene on top of an existing map (the sim owns its terrain).
    pub fn from_map(map: TileMap, cfg: SceneConfig) -> Self {
        Self::from_map_with_sky(map, cfg, 0.0)
    }

    /// The sim's map, with a sky band at the top (D43).
    pub fn from_map_with_sky(map: TileMap, cfg: SceneConfig, sky_frac: f32) -> Self {
        let mut scene = Scene::new_with_map(cfg, Some(map), sky_frac);
        scene.city.clear();
        scene
    }

    /// As [`Self::from_map_with_sky`] but with **no** static rebuild: the caller
    /// sets the light, the fixtures and the city, then calls
    /// [`Self::set_city_with_sprites`] for one rebuild instead of four (B34
    /// startup burst).
    pub fn from_map_deferred(map: TileMap, cfg: SceneConfig, sky_frac: f32) -> Self {
        let mut scene = Scene::new_with_map_deferred(cfg, Some(map), sky_frac, (0, 0));
        scene.city.clear();
        scene
    }

    /// A scene whose camera is moved by `shift` pixels before the first bake
    /// (B59b: a tool that stills a place outside the wallpaper's strip; the old
    /// `set_camera` re-bake left stale bands). The sim's map is unchanged.
    pub fn from_map_shifted(
        map: TileMap,
        cfg: SceneConfig,
        sky_frac: f32,
        shift: (i32, i32),
    ) -> Self {
        let mut scene = Scene::new_with_map_deferred(cfg, Some(map), sky_frac, shift);
        scene.rebuild_static();
        scene.retint_static();
        scene.city.clear();
        scene
    }

    /// A checksum of the shadow height field. It is geometry only, so it must
    /// never change when just the light does (B60/D71).
    pub fn terrain_field_checksum(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for v in self.field.ground.iter().chain(self.field.occl.iter()) {
            h ^= (*v as i32) as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        h
    }

    /// Height in pixels of the kit sprite a city object draws, if it has one
    /// (tools and tests; the shadow field's caster height).
    pub fn kit_height(&self, o: &CityObj) -> Option<f32> {
        if o.kit == 0 {
            return None;
        }
        self.kit.get(o.kit as usize - 1).map(|k| k.oy as f32)
    }

    /// The kit sprite a city object draws (tools and tests).
    pub fn kit_sprite(&self, o: &CityObj) -> Option<&KitSprite> {
        if o.kit == 0 {
            return None;
        }
        self.kit.get(o.kit as usize - 1)
    }

    /// The shadow height field (tools and tests).
    pub fn height_field(&self) -> &HeightField {
        &self.field
    }

    /// The city objects the scene is drawing (tools and tests).
    pub fn city_objects(&self) -> &[CityObj] {
        &self.city
    }

    /// B100: when the piece of object `i` that paints screen column `x` is
    /// painted, as a number that grows with paint order (tools and tests; the
    /// order audit compares two of them).
    pub fn paint_rank(&self, i: usize, x: i32) -> u64 {
        let o = &self.city[i];
        let sl = city_slices(&self.cam, o, i as u32);
        let s = sl.iter().find(|s| x >= s.x0 && x < s.x1).unwrap_or(&sl[0]);
        ((s.d.max(0) as u64) << 32) | ((!s.ext) as u64) << 31 | i as u64
    }

    pub fn static_layer(&self) -> &Framebuffer {
        &self.static_layer
    }

    /// The static layer with the ambient light and the distance haze baked in.
    pub fn tinted_layer(&self) -> &Framebuffer {
        &self.tinted_static
    }

    /// B167 tool accessor: the water mask (B136) as bytes, one per frame pixel.
    pub fn water_mask_bytes(&self) -> Vec<u8> {
        let n = self.width() * self.height();
        let mut out = vec![0u8; n];
        for (i, b) in out.iter_mut().enumerate() {
            if self.on_water(i) {
                *b = 255;
            }
        }
        out
    }

    pub fn sky(&self) -> &Framebuffer {
        &self.sky
    }

    /// B136: mark the pixels under every water tile (convex-quad scanline fill).
    fn rebuild_water_mask(&mut self) {
        let (w, h) = (self.width() as i32, self.height() as i32);
        let words = ((w * h) as usize).div_ceil(64);
        self.water_mask.clear();
        self.water_mask.resize(words, 0);
        for &(x, y) in &self.water_tiles {
            let t = self.map.at(x, y);
            let p = self.cam.corners(x, y, t.corner.map(|c| c as f32));
            let (y0, y1) = p.iter().fold((f32::MAX, f32::MIN), |a, q| (a.0.min(q.1), a.1.max(q.1)));
            for row in (y0.floor() as i32).max(0)..=(y1.ceil() as i32).min(h - 1) {
                let fy = row as f32 + 0.5;
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                for k in 0..4 {
                    let (a, b) = (p[k], p[(k + 1) % 4]);
                    if (a.1 <= fy && fy <= b.1) || (b.1 <= fy && fy <= a.1) {
                        let t = if (b.1 - a.1).abs() < 1e-4 { 0.0 } else { (fy - a.1) / (b.1 - a.1) };
                        let xx = a.0 + (b.0 - a.0) * t;
                        lo = lo.min(xx);
                        hi = hi.max(xx);
                    }
                }
                if lo > hi {
                    continue;
                }
                for col in (lo.floor() as i32).max(0)..=(hi.ceil() as i32).min(w - 1) {
                    let i = (row * w + col) as usize;
                    self.water_mask[i / 64] |= 1 << (i % 64);
                }
            }
        }
    }

    #[inline]
    fn on_water(&self, i: usize) -> bool {
        self.water_mask.get(i / 64).is_some_and(|b| b >> (i % 64) & 1 == 1)
    }

    /// How far above the zero level the water of a tile stands, in pixels.
    fn water_z(&self, x: i32, y: i32) -> i32 {
        self.map.at(x, y).corner[0] as i32 * crate::iso::height_unit()
    }

    /// B61e: the positions of everything that never moves (the animated water,
    /// the street lamps), and its row index. These are screen positions, so they
    /// are built with the static layer and never per frame.
    fn rebuild_place_index(&mut self) {
        self.layer_gen = self.layer_gen.wrapping_add(1);
        let h = self.height() as i32;
        self.water_px.clear();
        self.water_prims.clear();
        self.water_px.reserve(self.water_tiles.len());
        for &(x, y) in &self.water_tiles {
            let (sx, sy) = self.cam.project(x as f32, y as f32, 0);
            self.water_px.push((x, y, sx as i32, sy as i32));
        }
        self.water_row.clear();
        for &(x, y) in &self.water_tiles {
            let z = self.water_z(x, y);
            self.water_row.push(self.cam.project(x as f32, y as f32, z).1 as i32);
        }
        self.rebuild_water_mask();
        self.water_ground.clear();
        {
            let pair = crate::biome::Pair::of(&self.map);
            self.water_ground
                .extend(self.water_tiles.iter().map(|&(x, y)| pair.at(&self.map, x, y)));
        }
        self.water_coast.clear();
        self.water_coast
            .extend(self.water_tiles.iter().map(|&(x, y)| terrain::coast_for(&self.map, x, y)));
        {
            let cols = self.width() / 64 + 2;
            self.sea_cols.clear();
            self.sea_cols.resize(cols, 0);
            for &(x, y, sx, _) in &self.water_px {
                if matches!(self.map.water_kind(x, y), map::WaterKind::Sea | map::WaterKind::Lagoon) {
                    let b = (sx.max(0) / 64) as usize;
                    if b < cols {
                        self.sea_cols[b] = self.sea_cols[b].saturating_add(1);
                    }
                }
            }
            self.sync_water_glint();
        }
        let px = std::mem::take(&mut self.water_px);
        // B87: in ascending screen x inside a band, so a damaged box finds
        // its few tiles by bisection (`Bands::for_each_x`).
        let mut order: Vec<(i32, i32, u32)> = px
            .iter()
            .enumerate()
            .map(|(i, p)| ((self.water_row[i].max(0) / crate::bands::BAND_H).min((h.max(1) - 1) / crate::bands::BAND_H), p.2, i as u32))
            .collect();
        order.sort_unstable();
        self.water_bands
            .rebuild(h, order.iter().map(|&(b, _, i)| (b * crate::bands::BAND_H, i)));
        self.water_px = px;

        self.lamp_px.clear();
        self.lamp_px.reserve(self.street.lamps.len());
        for &(x, y) in self.street.lamps.iter() {
            let (sx, sy) = self.cam.project(x as f32 + 0.5, y as f32 + 0.5, 0);
            self.lamp_px.push((x, y, sx as i32, sy as i32));
        }
        let px = std::mem::take(&mut self.lamp_px);
        self.lamp_bands
            .rebuild(h, px.iter().enumerate().map(|(i, p)| (p.3, i as u32)));
        self.lamp_px = px;
    }

    /// The per-pixel painter keys of the static layer.
    pub fn depth(&self) -> &[u16] {
        self.static_layer.depth().unwrap_or(&[])
    }

    /// B85 r2: the water tiles' screen positions `(tile x, tile y, screen x,
    /// screen y)` for the rain's ring ripples (a drop landing on water makes a
    /// ripple, not a ground splash). Built with the static layer.
    pub fn water_px(&self) -> &[(i32, i32, i32, i32)] {
        &self.water_px
    }

    /// Screen positions `(head_x, head_y)` of streetlamp heads for night rain.
    /// Moves on whenever the static layer (or the water and lamp index built with it) is painted.
    pub fn layer_gen(&self) -> u32 {
        self.layer_gen
    }

    pub fn lamp_heads(&self) -> Vec<(i32, i32)> {
        self.street
            .lamps
            .iter()
            .map(|&(x, y)| {
                let (hx, hy) = crate::street::lamp_head(&self.cam, &self.map, x, y);
                (hx.round() as i32, hy.round() as i32)
            })
            .collect()
    }

    /// B189: 4x4-pixel surface classification for rain landings:
    /// 0 = sky, 1 = water, 2 = lane/pavement, 3 = ground, 4 = roof, 5 = vertical wall/prop.
    pub fn rain_surfaces(&self) -> (Vec<u8>, usize, usize) {
        let (w, h) = (self.width(), self.height());
        let px = self.static_layer.px();
        let depth = self.static_layer.depth().unwrap_or(&[]);
        if w == 0 || h == 0 || px.len() != w * h || depth.len() != w * h {
            return (Vec::new(), 0, 0);
        }
        let cw = w.div_ceil(4);
        let ch = h.div_ceil(4);
        let mut out = vec![0u8; cw * ch];
        for cy in 0..ch {
            let y = (cy * 4 + 2).min(h - 1);
            let row = y * w;
            let ry = y.saturating_sub(20);
            let r_row = ry * w;
            for cx in 0..cw {
                let x = (cx * 4 + 2).min(w - 1);
                let i = row + x;
                let src = px[i];
                if src == TRANSPARENT {
                    continue;
                }
                let a = palette::alpha(src);
                let k = depth[i];
                let kind = if self.on_water(i) && a == 0xFF && (k & 1 == 1) {
                    1
                } else if a == TAG_BUILT && (k & 1 == 1) {
                    2
                } else if a == 0xFF {
                    3
                } else {
                    let ri = r_row + x;
                    if y < 20 || px[ri] == TRANSPARENT || depth[ri] != k {
                        4
                    } else {
                        5
                    }
                };
                out[cy * cw + cx] = kind;
            }
        }
        (out, cw, ch)
    }

    /// Full re-rasterisation of terrain + buildings (static layer and depth).
    pub fn rebuild_static(&mut self) {
        // B76 r2: a sliced pass in flight is cancelled — this one draws the
        // whole layer and will publish it itself.
        if self.rebuild_job.take().is_some() && self.sway_on {
            let _ = crate::sway::uninstall();
        }
        let mut t_dbg = Instant::now();
        if std::env::var("SNOW_TRACE").is_ok() {
            eprintln!(
                "rebuild_static: snow {:.2} city {} items {}",
                self.weather.roof_cover(),
                self.city.len(),
                self.items.len()
            );
        }
        let mut mark = |what: &str, last: &mut Instant| {
            if std::env::var("B76_PHASE").is_ok() {
                eprintln!("rebuild {what}: {:.1} ms", last.elapsed().as_secs_f64() * 1000.0);
                *last = Instant::now();
            }
        };
        self.water_tiles.clear();
        for it in &self.items {
            if let Item::Tile(x, y) = *it {
                if self.map.at(x, y).is_water() {
                    self.water_tiles.push((x, y));
                }
            }
        }
        self.water_count = self.water_tiles.len();
        self.rebuild_place_index();
        let t0 = Instant::now();
        let last = self.viewport.w + self.viewport.h;
        let band_max = (cfg_bands(self.width()) - 1) as i32;
        let self_glow = self.glow;
        let self_water = self.water;
        let self_weather = self.weather;
        let self_season = self.season;
        let self_cleared = self.cleared.clone();
        let self_biome = self.biome;
        let self_fixtures = self.fixtures.clone();
        let self_street = self.street.clone();
        let self_tech = self.tech.clone();
        // B53: the gameday host (stadium, else the biggest park), by index.
        let host = gameday_host(&self.city);
        let self_dress = self.spec_dress();
        let self_fest_host = festival_host(&self.city);
        let self_civic = self.civic.stat;
        let mut kit_draws = 0usize;
        let mut engine_draws = 0usize;
        let land_clip = self.land_clip();
        let seal_clip = self.seal_clip();
        let Scene {
            map,
            draw_map,
            landforms,
            buildings,
            cam,
            items,
            item_keys,
            item_bounds,
            index,
            city,
            city_diag,
            kit,
            holiday,
            market,
            static_layer,
            trees,
            city_key: self_city_key,
            claims: self_claims,
            derived: self_derived,
            driveways: self_driveways,
            ..
        } = self;
        static_layer.reset_clip();
        static_layer.set_clip(land_clip);
        static_layer.clear(TRANSPARENT);
        // B69: the swaying trees are captured, not painted.
        trees.reset(static_layer.w, static_layer.h, tree_floor(self.sky_h, static_layer.h));
        if self.sway_on {
            crate::sway::install(std::mem::take(trees));
        }
        let (drawn, visited) = draw_items(
            draw_map,
            landforms,
            buildings,
            cam,
            items,
            item_keys,
            item_bounds,
            index,
            city,
            city_diag,
            kit,
            &*holiday,
            *market,
            self_dress,
            self_fest_host,
            &mut kit_draws,
            &mut engine_draws,
            self_glow,
            self.light.hour,
            &self_water,
            &self_weather,
            &self_season,
            &self_cleared,
            &self_biome,
            &self_city_key,
            &self_claims,
            &self_derived,
            &self_driveways,
            &self_fixtures,
            &self_street,
            &self_tech,
            &self_civic,
            static_layer,
            0,
            last,
            0,
            band_max,
            self.sky_h as i32,
        );
        if self.sway_on {
            self.trees = crate::sway::uninstall();
        }
        mark("draw items", &mut t_dbg);
        self.trees.release_scratch();
        self.trees.reindex();
        self.trees.take_damage(&mut Vec::new());
        // B58c: the airfield and the harbour quay are drawn as whole surfaces
        // after every tile. Per-tile drawing left a seam of grass between each
        // pair of asphalt tiles and between the quay's stones.
        self.fixture_paint = (static_layer.depth_key(), static_layer.solid);
        draw_whole_fixtures(static_layer, cam, map, &self.fixtures, self_glow, self.sky_h as i32);
        // B192: the marina pontoon's fascia, waterline and posts, after the tiles.
        if let Some(r) = self.fixtures.marina {
            crate::rail::draw_marina_skirt(static_layer, cam, map, r);
        }
        // Seal the 1-px seams a slope can leave between two tile tops — on the
        // land only: above the land line a gap is the sky, not a seam (B65).
        mark("fixtures", &mut t_dbg);
        seal_seams(static_layer, seal_clip, 1);
        mark("seams", &mut t_dbg);
        // B42f/B42g: the street lights' pools on the ground, after every tile
        // (a neighbour painted later used to cover them) and while the ground /
        // prop / building tags are still readable here.
        if self_glow > 0.35 && !self_street.lamps.is_empty() {
            static_layer.set_clip(land_clip);
            for &(lx, ly) in self_street.lamps.iter() {
                let mut near = 0u8;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        if (dx != 0 || dy != 0) && self_street.lamps.contains(&(lx + dx, ly + dy)) {
                            near = near.saturating_add(1);
                        }
                    }
                }
                let level = self_tech.lamp_level(lx, ly);
                crate::street::draw_lamp_pool(static_layer, cam, map, lx, ly, self_glow, near, level);
            }
            static_layer.reset_clip();
        }

        self.trees.settle(self.static_layer.depth().unwrap_or(&[]), self.static_layer.px());
        mark("lamps+trees.settle", &mut t_dbg);
        // B72: the whole layer was just drawn, so the window field is rebuilt
        // from what this pass recorded, and the lit panes are painted on top of
        // the dark ones the wall pass left.
        let faces = self.static_layer.take_faces();
        let kit = prune_kit_panes(self.static_layer.take_kit_panes(), self.static_layer.depth(), self.static_layer.w);
        self.windows.clear();
        self.windows.add_faces(faces);
        for (key, p) in kit {
            let i = self.windows.objs.len();
            let _ = i;
            self.windows_kit_add(key, p);
        }
        self.apply_window_plan();
        self.refresh_windows(None);
        mark("windows", &mut t_dbg);
        self.stats.full_rebuild_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.stats.last_flush_draws = drawn;
        self.stats.last_flush_visited = visited;
        self.stats.kit_draws = kit_draws;
        self.stats.engine_draws = engine_draws;
        self.dirty.clear();
        self.flush_queue.clear();
        self.lamp_drawn = 0; // (the pools go with the old ground)
        // B207 r3: the land at the back may have changed (a snowfall, the
        // season): the far plain takes its new colour now, not at the next band.
        self.regrade_current_sky();
    }

    /// B84 r2: how far the sliced re-rasterise has got, as (diagonal done,
    /// last diagonal), or `None` when no pass is running. A tool that wants a
    /// mid-pass picture steps to a *fixed* diagonal, so the frame it captures
    /// is the same picture whatever the machine's timing.
    pub fn rebuild_progress(&self) -> Option<(i32, i32)> {
        self.rebuild_job.as_ref().map(|j| (j.d, j.last))
    }

    /// B76 r2: ask for a re-rasterise of the static layer.
    ///
    /// A weather, season or holiday step changes *colour only* — no wall, roof
    /// or tree moves — so the pass can be spread over frames: draw a few
    /// diagonals at a time (into the same layer, over the old pixels, which
    /// keeps the depth plane and the tags coherent for everything reading them
    /// mid-pass), then publish with the B67 sliced re-tint. A tool or a test
    /// that does not opt in still gets the whole thing at once.
    fn request_static_rebuild(&mut self) {
        if !self.async_shadow {
            self.rebuild_static();
            self.retint_static();
            self.mark_full();
            return;
        }
        self.lamp_drawn = 0;
        self.retint_job = None;
        // B303: the end-of-pass window slices are counted afresh for this pass.
        self.win_slice_panes = 0;
        self.win_slice_count = 0;
        // B269 r7: a pass restarted part-way keeps the hold of the last whole layer.
        if self.rebuild_job.is_none() {
            let (w, top, bot) = (self.width(), self.scan_top().max(0) as usize, (self.sky_h as usize).min(self.height()));
            self.mask_hold = (top < bot).then(|| {
                let depth = self.static_layer.depth().map(|d| d[top * w..bot * w].to_vec()).unwrap_or_default();
                (top as i32, self.static_layer.px()[top * w..bot * w].to_vec(), depth)
            });
        }
        let last = self.viewport.w + self.viewport.h;
        let band_max = (cfg_bands(self.width()) - 1) as i32;
        self.rebuild_job = Some(RebuildJob {
            d: 0,
            last,
            bx: 0,
            band_max,
            kit_draws: 0,
            engine_draws: 0,
            drawn: 0,
            visited: 0,
            slices: 0,
            worst_ms: 0.0,
            fixtures: self.fixtures.clone(),
            city_key: self.city_key.clone(),
            claims: self.claims.clone(),
            derived: self.derived.clone(),
            driveways: self.driveways.clone(),
            street: self.street.clone(),
            tech: self.tech.clone(),
            civic: self.civic.stat,
            dress: self.spec_dress(),
            fest_host: festival_host(&self.city),
            land_clip: self.land_clip(),
            win: None,
        });
        // The tree layer is captured fresh, so the old one keeps drawing the
        // trees until the pass is published.
        if self.sway_on {
            let mut fresh = crate::sway::TreeLayer::default();
            fresh.reset(self.width(), self.height(), tree_floor(self.sky_h, self.height()));
            crate::sway::install(fresh);
        }
        self.static_layer.reset_clip();
        self.static_layer.set_clip(self.land_clip());
        // The windows are unchanged by a colour-only pass: do not record them.
        self.static_layer.record_windows = false;
    }

    /// B76 r2: the winter service has just driven these tiles — clear them a
    /// level (two passes reach the asphalt), repaint them, and put the pushed
    /// snow along their kerb.
    pub fn plough_tiles(&mut self, tiles: &[(i32, i32)]) {
        let mut touched = false;
        for &(x, y) in tiles {
            if !self.map.at(x, y).kind.is_lane() {
                continue;
            }
            let lvl = self.cleared.0.get(&(x, y)).copied().unwrap_or(0);
            if lvl < 2 {
                self.cleared.0.insert((x, y), lvl + 1);
                touched = true;
            }
            // The kerb of a cleared lane keeps the heap of what was pushed
            // aside, so the edge is a drift and not a tile boundary.
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                let n = self.map.at(nx, ny);
                if n.kind.is_lane() || n.is_water() {
                    continue;
                }
                let h = self.cleared.0.get(&(nx, ny)).copied().unwrap_or(0);
                if h < 2 {
                    self.cleared.0.insert((nx, ny), h.max(1).saturating_add(0));
                }
            }
        }
        if touched {
            // A plough is on the street: repaint the tiles it touched now (the
            // frame after, to keep the damage in one batch).
            for &(x, y) in tiles {
                for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                    self.dirty_tile(x + dx, y + dy);
                }
            }
        }
    }

    /// Drop the clearing (the snow has gone).
    pub fn clear_ploughed(&mut self) {
        if !self.cleared.is_empty() {
            self.cleared.clear();
            self.request_static_rebuild();
        }
    }

    /// Is a sliced static rebuild still running?
    pub fn static_rebuild_pending(&self) -> bool {
        self.rebuild_job.is_some()
    }

    /// Finish a sliced rebuild now (tools, tests and the spike's stills).
    pub fn flush_static(&mut self) {
        while self.static_rebuild_pending() {
            self.rebuild_work(1.0e9);
        }
        if self.retint_job.is_some() {
            while self.retint_work(1.0e9) {}
        }
    }

    /// Spend up to `budget_ms` on the running static rebuild. True while it has
    /// more to do.
    fn rebuild_work(&mut self, budget_ms: f64) -> bool {
        let Some(mut job) = self.rebuild_job.take() else {
            return false;
        };
        let t0 = Instant::now();
        let (w, h) = (self.width(), self.height());
        if self.static_layer.w != w || self.static_layer.h != h {
            // The layer changed shape under the job: do it the plain way.
            if self.sway_on {
                self.trees = crate::sway::uninstall();
            }
            self.rebuild_job = None;
            self.rebuild_static();
            self.retint_static();
            self.mark_full();
            return false;
        }
        let (glow, water, weather, season, biome) =
            (self.glow, self.water, self.weather, self.season, self.biome);
        let cleared = self.cleared.clone();
        let month_hour = self.light.hour;
        let sky_h = self.sky_h as i32;
        {
            let Scene {
                map,
                draw_map,
                landforms,
                buildings,
                cam,
                items,
                item_keys,
                item_bounds,
                index,
                city,
                city_diag,
                kit,
                holiday,
                market,
                static_layer,
                ..
            } = self;
            static_layer.reset_clip();
            static_layer.set_clip(job.land_clip);
            while job.d <= job.last {
                let (mut kd, mut ed) = (0usize, 0usize);
                let (drawn, visited) = draw_items(
                    draw_map,
                    landforms,
                    buildings,
                    cam,
                    items,
                    item_keys,
                    item_bounds,
                    index,
                    city,
                    city_diag,
                    kit,
                    &*holiday,
                    *market,
                    job.dress,
                    job.fest_host,
                    &mut kd,
                    &mut ed,
                    glow,
                    month_hour,
                    &water,
                    &weather,
                    &season,
                    &cleared,
                    &biome,
                    &job.city_key,
                    &job.claims,
                    &job.derived,
                    &job.driveways,
                    &job.fixtures,
                    &job.street,
                    &job.tech,
                    &job.civic,
                    static_layer,
                    job.d,
                    job.d,
                    job.bx,
                    (job.bx + SLICE_BANDS - 1).min(job.band_max),
                    sky_h,
                );
                job.kit_draws += kd;
                job.engine_draws += ed;
                job.drawn += drawn;
                job.visited += visited;
                job.bx += SLICE_BANDS;
                if job.bx > job.band_max {
                    job.bx = 0;
                    job.d += 1;
                }
                if t0.elapsed().as_secs_f64() * 1000.0 >= budget_ms {
                    break;
                }
            }
            static_layer.reset_clip();
        }
        job.slices += 1;
        if std::env::var("B76_REBUILD_DBG").is_ok() {
            eprintln!(
                "slice {} d {} -> {:.1} ms ({} kit, {} engine)",
                job.slices,
                job.d,
                t0.elapsed().as_secs_f64() * 1000.0,
                job.kit_draws,
                job.engine_draws
            );
        }
        job.worst_ms = job.worst_ms.max(t0.elapsed().as_secs_f64() * 1000.0);
        if job.d <= job.last {
            self.rebuild_job = Some(job);
            return true;
        }
        // --- B303: the diagonals are done. Tear down once, then bring the window field back a few
        // milliseconds a frame. `job.win` is what says the teardown has run; while the job is held
        // for these slices nothing may publish the layer (`retint_soft` and `retint_static` both
        // return while a rebuild job exists, and the land-line mask keeps reading the held rows).
        if job.win.is_none() {
            // --- done drawing: keep the new tree layer, drain what a soft pass discards ---
            let t_tear = Instant::now();
            if self.sway_on {
                let mut fresh = crate::sway::uninstall();
                fresh.release_scratch();
                fresh.reindex();
                self.trees = fresh;
            }
            let t_trees = t_tear.elapsed().as_secs_f64() * 1000.0;
            // B184: the airfield, quay, jetties, containers and cranes are drawn
            // after every tile, as the full bake does; the paint-over pass had put
            // grass over them.
            if !b184_off() {
                let (k, solid) = (self.static_layer.depth_key(), self.static_layer.solid);
                self.static_layer.set_clip(self.land_clip());
                self.static_layer.set_depth_key(self.fixture_paint.0);
                self.static_layer.solid = self.fixture_paint.1;
                draw_whole_fixtures(&mut self.static_layer, &self.cam, &self.map, &job.fixtures, self.glow, self.sky_h as i32);
                self.static_layer.set_depth_key(k);
                self.static_layer.solid = solid;
                self.static_layer.reset_clip();
            }
            // The geometry did not change: the live window field stays as it was.
            self.static_layer.record_windows = true;
            let t_lamps = Instant::now();
            // (No `seal_seams` here: a paint-over pass redraws the same tiles in
            // the same places, so the previous pass's seam fill is still under the
            // ones it rediscovered — sealing again cost 5 ms of the budget.)
            if self.glow > 0.35 && !self.street.lamps.is_empty() {
                self.static_layer.set_clip(self.land_clip());
                let lamps = self.street.lamps.clone();
                let tech = self.tech.clone();
                for &(lx, ly) in lamps.iter() {
                    let mut near = 0u8;
                    for dy in -2..=2 {
                        for dx in -2..=2 {
                            if (dx != 0 || dy != 0) && lamps.contains(&(lx + dx, ly + dy)) {
                                near = near.saturating_add(1);
                            }
                        }
                    }
                    let level = tech.lamp_level(lx, ly);
                    crate::street::draw_lamp_pool(
                        &mut self.static_layer,
                        &self.cam,
                        &self.map,
                        lx,
                        ly,
                        self.glow,
                        near,
                        level,
                    );
                }
                self.static_layer.reset_clip();
            }
            self.layer_gen = self.layer_gen.wrapping_add(1);
            self.stats.last_flush_draws = job.drawn;
            self.stats.last_flush_visited = job.visited;
            self.stats.kit_draws = job.kit_draws;
            self.stats.engine_draws = job.engine_draws;
            if std::env::var("B76_REBUILD_DBG").is_ok() {
                eprintln!(
                    "teardown: trees {:.1} ms, lamps {:.1} ms, total {:.1} ms",
                    t_trees,
                    t_lamps.elapsed().as_secs_f64() * 1000.0,
                    t_tear.elapsed().as_secs_f64() * 1000.0
                );
            }
            self.stats.rebuild_worst_ms = self.stats.rebuild_worst_ms.max(job.worst_ms);
            self.stats.rebuild_slices = self.stats.rebuild_slices.saturating_add(job.slices);
            // B269 r7: every wall was drawn over its panes, so the glass is as the wall pass leaves it
            // (unlit, shut), whatever the field had recorded; a pane whose recorded state is unchanged is
            // never repainted, so at dusk and night the lit windows were gone after every weather step
            // (flat walls). Record them as drawn, as a full pass does, and switch them on again — in
            // slices, so the field's 38-47 ms at 7040x1440 does not land on one frame (B303).
            for o in self.windows.objs.iter_mut() {
                o.force = true;
                o.painted = false;
                o.panes.iter_mut().for_each(|p| (p.lit, p.open, p.kept, p.look) = (false, 0, false, 0));
                o.kit.iter_mut().for_each(|p| (p.lit, p.open, p.kept, p.looks) = (false, 0, false, [0; 8]));
            }
            self.win_slice_count = 0;
            job.win = Some(WinSlice::default());
        }
        let t_win = Instant::now();
        let cur = job.win.as_mut().expect("set just above");
        let refreshed = self.refresh_windows_slice(cur, None, WIN_SLICE_MS);
        self.win_slice_count = self.win_slice_count.saturating_add(1);
        crate::steps::note("rb.windows", t_win);
        if !refreshed {
            self.rebuild_job = Some(job);
            return true;
        }
        // Publish: the B67 sliced re-tint, which damages each band it finishes,
        // so neither the re-tint nor the composite of a whole frame lands on
        // one frame (`mark_full` here cost a 70 ms full composite).
        self.mask_hold = None;
        self.regrade_current_sky();
        self.retint_soft();
        false
    }

    /// Conservative screen area a single tile can affect, including anything
    /// standing on it and the tallest hill behind it.
    fn tile_rect_at(&self, tx: i32, ty: i32, z: u8) -> Rect {
        let mut r = tile_bounds(&self.cam, tx, ty, [z as f32; 4]);
        r.y0 -= 24; // headroom for the tallest prop on the tile
        for b in &self.buildings {
            if tx >= b.tx && tx < b.tx + b.fw && ty >= b.ty && ty < b.ty + b.fh {
                r = r.union(&b.bounds);
            }
        }
        r.intersect(&self.static_layer.bounds())
    }

    /// B49: mark a whole lot's screen area (rooftop panels reach above the
    /// tile, so its anchor tile alone is not enough).
    pub fn dirty_lot(&mut self, x: i32, y: i32, w: i32, h: i32, level: u8) -> Rect {
        let base = level as i32 * crate::iso::height_unit();
        let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for (px, py) in [
            (x as f32, y as f32),
            ((x + w) as f32, y as f32),
            ((x + w) as f32, (y + h) as f32),
            (x as f32, (y + h) as f32),
        ] {
            for z in [base, base + 64] {
                let p = self.cam.project(px, py, z);
                r.x0 = r.x0.min(p.0.floor() as i32);
                r.y0 = r.y0.min(p.1.floor() as i32);
                r.x1 = r.x1.max(p.0.ceil() as i32);
                r.y1 = r.y1.max(p.1.ceil() as i32);
            }
        }
        let r = r.expanded(2).intersect(&self.static_layer.bounds());
        if !r.is_empty() {
            self.dirty.push(r);
        }
        r
    }

    /// Mark one tile's screen area for re-rasterisation.
    pub fn dirty_tile(&mut self, tx: i32, ty: i32) -> Rect {
        let z = self.map.at(tx, ty).max_level();
        let r = self.tile_rect_at(tx, ty, z);
        // A tile outside the framebuffer changes nothing: do not queue a
        // composite for it (the wallpaper's idle bug).
        if !r.is_empty() {
            self.dirty.push(r);
        }
        r
    }

    /// Replace one tile (surface/height/colour/prop) and mark its area dirty.
    /// Cached bounds are refreshed so height changes repaint correctly.
    pub fn set_tile(&mut self, tx: i32, ty: i32, tile: Tile) -> Rect {
        self.set_tile_in(tx, ty, tile, &mut None)
    }

    /// B269: many tiles at once, as one [`Self::set_tile`] after another would leave them: the passes
    /// over the whole map (the soft ground, the water's row index) run once, at the end.
    pub fn set_tiles(&mut self, tiles: &[(i32, i32, Tile)]) {
        let mut items: std::collections::HashMap<(i32, i32), usize> = std::collections::HashMap::new();
        let want: std::collections::HashSet<(i32, i32)> = tiles.iter().map(|t| (t.0, t.1)).collect();
        for (k, it) in self.items.iter().enumerate() {
            if let Item::Tile(x, y) = it {
                if want.contains(&(*x, *y)) {
                    items.entry((*x, *y)).or_insert(k);
                }
            }
        }
        let mut batch = Some(TileBatch { items, soft: false, places: false });
        for &(x, y, t) in tiles {
            self.set_tile_in(x, y, t, &mut batch);
        }
        let Some(batch) = batch else { return };
        if batch.places {
            self.rebuild_place_index();
        }
        if batch.soft {
            for (x, y) in self.refresh_soft() {
                self.dirty_tile(x, y);
            }
        }
    }

    fn set_tile_in(&mut self, tx: i32, ty: i32, tile: Tile, batch: &mut Option<TileBatch>) -> Rect {
        if !self.map.in_bounds(tx, ty) {
            return Rect::EMPTY;
        }
        let old = self.map.at(tx, ty);
        if old.is_water() != tile.is_water() {
            if tile.is_water() {
                self.water_count += 1;
                if !self.water_tiles.contains(&(tx, ty)) {
                    self.water_tiles.push((tx, ty));
                }
            } else {
                self.water_count = self.water_count.saturating_sub(1);
                self.water_tiles.retain(|&t| t != (tx, ty));
            }
            // B61e: the animated water's row index follows the tiles.
            match batch {
                Some(b) => b.places = true,
                None => self.rebuild_place_index(),
            }
        }
        // B87: a river's ripples read its neighbours' levels.
        self.water_prims.clear();
        self.map.set(tx, ty, tile);
        self.planting_stale = true;
        // B46d: the drawing map follows, but keeps its own (flattened) heights.
        let mut dtile = tile;
        let drawn = self.draw_map.at(tx, ty).corner;
        if drawn != old.corner {
            // This tile was reshaped by a landform's footprint: keep that shape.
            dtile.corner = drawn;
        }
        self.draw_map.set(tx, ty, dtile);
        {
            let mut atile = dtile;
            if self.city_key.get((ty * self.map.w + tx) as usize).is_some_and(|&k| k != 0) {
                atile.corner = tile.corner;
            }
            self.actor_map.set(tx, ty, atile);
        }
        // B109c: the drawn heights moved, so the haze elevation map is stale.
        if self.draw_map.at(tx, ty).corner != drawn {
            self.haze_dirty = true;
        }
        let tile = dtile;
        // B70: the neighbours' smoothing follows what this tile became.
        let soft_changed = if old.corner != tile.corner
            || crate::softground::soft_kind(old.kind) != crate::softground::soft_kind(tile.kind)
            || old.is_water() != tile.is_water()
        {
            match batch {
                Some(b) => {
                    b.soft = true;
                    Vec::new()
                }
                None => self.refresh_soft(),
            }
        } else {
            Vec::new()
        };
        self.field_dirty = true;
        let item = match batch {
            Some(b) => b.items.get(&(tx, ty)).copied(),
            None => self.items.iter().position(|it| matches!(it, Item::Tile(x, y) if *x == tx && *y == ty)),
        };
        if let Some(k) = item {
            let mut r = tile_bounds(&self.cam, tx, ty, tile.corner.map(|c| c as f32));
            let rise = if self.map.at(tx, ty).prop.is_tree() {
                26
            } else {
                0
            };
            r.y0 -= rise + 6;
            self.item_bounds[k] = r;
        }
        let mut r = self.tile_rect_at(tx, ty, old.max_level().max(tile.max_level()));
        if !r.is_empty() {
            self.dirty.push(r);
        }
        // B171: a bank tile that rises or falls stops (or starts) being soft
        // shore, and the smooth coast of the water beside it, which paints the
        // beach on its side of the line, changes with it: the whole 3x3 is
        // repainted, and reported.
        if (old.max_level() != tile.max_level() || old.kind != tile.kind)
            && (-1..=1).any(|dy| (-1..=1).any(|dx| self.map.at(tx + dx, ty + dy).is_water()))
        {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if (dx, dy) == (0, 0) || !self.map.in_bounds(tx + dx, ty + dy) {
                        continue;
                    }
                    let nr = self.tile_rect_at(tx + dx, ty + dy, self.map.at(tx + dx, ty + dy).max_level());
                    if !nr.is_empty() {
                        self.dirty.push(nr);
                        r = r.union(&nr);
                    }
                }
            }
        }
        // B180: the soft light is shared across vertices (pinned ground too), so the
        // neighbours whose look changed are part of what this call repainted.
        let mut r = r;
        for (sx, sy) in soft_changed {
            if (sx, sy) != (tx, ty) {
                let dr = self.dirty_tile(sx, sy);
                if !dr.is_empty() {
                    r = if r.is_empty() { dr } else { r.union(&dr) };
                }
            }
        }
        r
    }

    /// Mark one building (and the ground under it) for re-rasterisation.
    pub fn dirty_building(&mut self, idx: usize) -> Rect {
        let (btx, bty, fw, fh, h) = {
            let b = &self.buildings[idx];
            (b.tx, b.ty, b.fw, b.fh, self.map.at(b.tx, b.ty).max_level())
        };
        let mut r = self.buildings[idx].bounds;
        for dy in 0..fh {
            for dx in 0..fw {
                r = r.union(&tile_bounds(&self.cam, btx + dx, bty + dy, [h as f32; 4]));
            }
        }
        let r = r.intersect(&self.land_clip());
        if !r.is_empty() {
            self.dirty.push(r);
        }
        r
    }

    /// Repaint what is dirty, or in the wallpaper leave it to the frame's own (budgeted) flush.
    fn flush_soon(&mut self) {
        if !self.async_shadow {
            self.flush_dirty();
        }
    }

    /// Tools (B269): repaint `rects` of the static layer, whole or cut up; pixels, painter keys and tinted
    /// pixels that came out different from what was there.
    /// `budgeted`: a few ms at a time until it is done, as the wallpaper does.
    pub fn reflush_check(&mut self, rects: &[Rect], chunks: bool, budgeted: bool) -> (usize, usize, usize) {
        let (px, depth, tinted) = (self.static_layer.px().to_vec(), self.depth().to_vec(), self.tinted_static.px().to_vec());
        let was = std::mem::replace(&mut self.flush_chunks, chunks);
        let was_async = std::mem::replace(&mut self.async_shadow, budgeted);
        self.dirty.extend(rects.iter().copied());
        let (mut calls, mut worst, mut sum) = (0, 0.0f64, 0.0);
        loop {
            let t = Instant::now();
            self.flush_dirty();
            let ms = t.elapsed().as_secs_f64() * 1e3;
            (calls, worst, sum) = (calls + 1, worst.max(ms), sum + ms);
            if !self.has_dirty() {
                break;
            }
        }
        self.stats.reflush = (calls, worst, sum);
        self.flush_chunks = was;
        self.async_shadow = was_async;
        let n = |a: &[u32], b: &[u32]| a.iter().zip(b).filter(|(x, y)| x != y).count();
        if std::env::var("B269_REFLUSH").as_deref() == Ok("2") {
            let w = self.width();
            let mut rows: std::collections::BTreeMap<(usize, usize), usize> = Default::default();
            for i in 0..depth.len() {
                if px[i] != self.static_layer.px()[i] {
                    *rows.entry(((i % w) / 32, (i / w) / 32)).or_default() += 1;
                }
            }
            let mut v: Vec<_> = rows.into_iter().collect();
            v.sort_by_key(|e| std::cmp::Reverse(e.1));
            for ((x, y), k) in v.iter().take(8) {
                let mut ex = Vec::new();
                for yy in y * 32..(y * 32 + 32).min(self.height()) { for xx in x * 32..x * 32 + 32 { let i = yy * w + xx; if i < depth.len() && xx < w && px[i] != self.static_layer.px()[i] && ex.len() < 3 { ex.push((xx, yy, depth[i], self.depth()[i], format!("{:08x}->{:08x}", px[i], self.static_layer.px()[i]))); } } }
                eprintln!("REF cell {},{}: {k} {ex:?}", x * 32, y * 32);
            }
        }
        (n(&px, self.static_layer.px()), depth.iter().zip(self.depth()).filter(|(a, b)| a != b).count(), n(&tinted, self.tinted_static.px()))
    }

    pub fn has_dirty(&self) -> bool {
        !self.flush_queue.is_empty() || self.dirty.iter().any(|r| !r.is_empty())
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty.len() + self.flush_queue.len()
    }

    /// Re-rasterise only the damaged rectangles (and their depth keys). All
    /// geometry is redrawn but clipped, so no ordering logic is special-cased.
    pub fn flush_dirty(&mut self) {
        // B76 r2: a sliced rebuild owns the layer (and the tree capture sink)
        // while it runs. Leave the dirty tiles queued; the pass covers most of
        // them, and whatever changed behind its cursor is flushed on the next
        // frame after it finishes.
        if self.rebuild_job.is_some() {
            return;
        }
        if self.dirty.is_empty() && self.flush_queue.is_empty() {
            self.stats.last_flush_ms = 0.0;
            self.stats.last_flush_rects = 0;
            self.stats.last_flush_area = 0;
            self.stats.last_flush_draws = 0;
            self.stats.last_flush_visited = 0;
            self.stats.last_flush_rects_raw = 0;
            return;
        }
        let t0 = Instant::now();
        let raw = std::mem::take(&mut self.dirty);
        let raw_count = raw.len();
        // 1 px of slack also merges rectangles that merely abut, which is
        // the common case for a burst of neighbouring tiles.
        let mut rects = merge_rects(raw, 1);
        if (self.async_shadow && !crate::b261_off("spread")) || self.flush_chunks {
            rects = rects.into_iter().flat_map(flush_chunks_of).collect();
        }
        // The pieces left from earlier frames come first, as they are: merged again they would be the
        // big rectangle they were cut from, and never end.
        let mut queued = std::mem::take(&mut self.flush_queue);
        queued.retain(|q| !rects.iter().any(|r| r.intersect(q) == *q));
        queued.append(&mut rects);
        rects = queued;
        // Lamps that changed are a whole-layer pass: before a big repaint it gets a frame of its own.
        let sig = self.lamp_sig();
        let lamps_only = self.async_shadow && rects.len() > 4 && self.glow > 0.35 && sig != self.lamp_drawn;
        if self.async_shadow && self.flush_halve && !lamps_only {
            halve_first(&mut rects);
        }
        // B269: in the wallpaper a big change is repainted over a few frames (what is left stays dirty).
        let mut done = 0usize;
        let mut area = 0i64;
        let mut draws = 0usize;
        let mut visited = 0usize;
        let mut n = 0usize;
        let mut kit_total = 0usize;
        let mut engine_total = 0usize;
        // B61d: everything the tile painter needs that does not depend on the
        // rectangle is taken **once** for the whole flush. It used to be cloned
        // inside the loop — `street` twice, `fixtures`, the festival host and a
        // city scan — for every rectangle, which is what a four-rectangle flush
        // spent its 2 ms on.
        let flush_fixtures = self.fixtures.clone();
        let fixtures_box = whole_fixtures_box(&self.cam, &self.map, &flush_fixtures);
        let fixture_paint = self.fixture_paint;
        let flush_street = self.street.clone();
        let flush_dress = self.spec_dress();
        let flush_fest_host = festival_host(&self.city);
        let flush_civic = self.civic.stat;
        let flush_land_clip = self.land_clip();
        let flush_seal_clip = self.seal_clip();
        // B69: trees in the repainted tiles are re-captured, not painted.
        if self.sway_on {
            crate::sway::install(std::mem::take(&mut self.trees));
        }
        for r in &rects {
            if lamps_only {
                break;
            }
            // Another piece only if one like those so far still fits.
            if done > 0 && self.async_shadow && !crate::b261_off("spread") {
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                if ms + ms / done as f64 > FLUSH_BUDGET_MS {
                    break;
                }
            }
            done += 1;
            let r = r.intersect(&self.land_clip());
            if r.is_empty() {
                continue;
            }
            n += 1;
            area += r.area();
            // Diagonals whose item can overlap this rectangle. An item on
            // diagonal d has its base line at `oy + d * HALF_H`, reaches up to
            // `reach_px` above it and down to `HALF_H` below it:
            //   base - reach <= r.y1  and  base + HALF_H >= r.y0
            // B169: a sprite leans past its lot, so an item on an earlier diagonal
            // can reach down into this rect: scan back far enough to repaint it.
            let d0 = ((r.y0 - self.cam.oy - 2 * half_h() - self.reach_down_px) / half_h()) - 1;
            let d1 = ((r.y1 - self.cam.oy + self.reach_px.max(self.reach_up_city_px)) / half_h()) + 1;

            let self_glow = self.glow;
        let self_hour = self.light.hour;
            let self_water = self.water;
            let self_weather = self.weather;
            let self_season = self.season;
            let self_cleared = self.cleared.clone();
            let self_biome = self.biome;
            let self_fixtures = &flush_fixtures;
            let self_street = &flush_street;
            let self_dress = flush_dress;
            let self_fest_host = flush_fest_host;
            let self_civic = flush_civic;
            let mut kit_draws = 0usize;
            let mut engine_draws = 0usize;
            let land_clip = flush_land_clip;
            let seal_clip = flush_seal_clip;
            // (the widest: a turbine's mast above its tile, a pole's wires beside and below it)
            let (wires, mast) = (!self.tech.poles.is_empty(), !self.tech.turbines.is_empty());
            let up = if mast { MAST_REACH } else { ITEM_OVERHANG };
            let side = if wires { wire_reach() } else { ITEM_OVERHANG };
            let (d0, d1) = (d0 - ITEM_OVERHANG.max(side / 2) / half_h(), d1 + up / half_h());
            let bx0 = band_of(r.x0 - side);
            let bx1 = band_of(r.x1 + side);
            let Scene {
                map,
                draw_map,
                landforms,
                buildings,
                cam,
                items,
                item_keys,
                item_bounds,
                index,
                city,
                city_diag,
                kit,
                holiday,
                market,
                static_layer,
                city_key: self_city_key,
                claims: self_claims,
                derived: self_derived,
                driveways: self_driveways,
                ..
            } = self;
            static_layer.set_clip(r.intersect(&land_clip));
            static_layer.clear_rect(r, TRANSPARENT);
            crate::sway::with_sink(|l| l.forget_parks_in(r));
            let (d, v) = draw_items(
                draw_map,
                landforms,
                buildings,
                cam,
                items,
                item_keys,
                item_bounds,
                index,
                city,
                city_diag,
                kit,
                &*holiday,
                *market,
                self_dress,
                self_fest_host,
                &mut kit_draws,
                &mut engine_draws,
                self_glow,
                self.light.hour,
                &self_water,
                &self_weather,
                &self_season,
                &self_cleared,
                &self_biome,
                &self_city_key,
                &self_claims,
                &self_derived,
                &self_driveways,
                &self_fixtures,
                &self_street,
                &self.tech,
                &self_civic,
                static_layer,
                d0,
                d1,
                bx0,
                bx1,
                self.sky_h as i32,
            );
            draws += d;
            visited += v;
            kit_total += kit_draws;
            engine_total += engine_draws;
            // B184: the whole-surface fixtures the full bake draws after every
            // tile (airfield, quay, jetties, containers, cranes). Without them a
            // repaint here put bare grass where the runway and terminal were.
            if fixtures_box.is_some_and(|b| b.intersects(&r)) && !b184_off() {
                let (k, solid) = (static_layer.depth_key(), static_layer.solid);
                static_layer.set_depth_key(fixture_paint.0);
                static_layer.solid = fixture_paint.1;
                draw_whole_fixtures(static_layer, cam, map, self_fixtures, self_glow, self.sky_h as i32);
                static_layer.set_depth_key(k);
                static_layer.solid = solid;
            }
            let seal = seal_clip.intersect(&r);
            seal_seams(&mut self.static_layer, seal, 1);
        }
        self.flush_queue = rects.split_off(done);
        crate::steps::note("fl.paint", t0);
        let t_post = Instant::now();
        if self.sway_on {
            self.trees = crate::sway::uninstall();
        }
        self.trees.release_scratch();
        self.trees.reindex();
        for r in &rects {
            self.trees.invalidate(r.expanded(2));
        }
        crate::steps::note("fl.reindex", t_post);
        let t_st = Instant::now();
        self.trees.settle(self.static_layer.depth().unwrap_or(&[]), self.static_layer.px());
        crate::steps::note("fl.settle", t_st);
        // The trees that came or went need their old and new boxes repainted.
        {
            let mut dmg = Vec::new();
            self.trees.take_damage(&mut dmg);
            for r in dmg {
                self.mark_rect(r);
            }
        }
        // B42g: the street lights' pools go on the ground itself, with the
        // ground's tags still readable (props and roofs must not take light),
        // and before the tint copy below so the light is not dimmed.
        let t_lp = Instant::now();
        if sig != self.lamp_drawn {
            self.lamp_drawn = sig;
            self.draw_lamp_pools(Rect::from_size(self.width(), self.height()));
        } else {
            for r in &rects {
                self.draw_lamp_pools(*r);
            }
        }
        crate::steps::note("fl.lamps", t_lp);
        self.static_layer.reset_clip();
        // Keep the tinted copy in step for the rectangles we just repainted
        // (B13/B34: tinting here, once per flush, is much cheaper than tinting
        // every composite's damage).
        let lut = crate::light::lut(self.tint);
        let bulbs: Vec<crate::palette::Color> =
            self.holiday.garland[..self.holiday.bulbs.max(1)].to_vec();
        let w = self.width();
        // B42: the same atmospheric haze `retint_static` bakes in, so a patched
        // rectangle keeps the horizon fade.
        let haze = self.haze_profile();
        let elev = std::mem::take(&mut self.haze_elev);
        let air = std::mem::take(&mut self.haze_row);
        let solid_air = self.solid_air();
        // B104e: the evening state is read here, before the paint loop borrows
        // the layers, so the patch below lands exactly what `retint_static` and
        // the band job would write (B167).
        let cold = self.ground_cold();
        let night_blue = palette::rgb(0x18, 0x22, 0x3e);
        let (gdim, ggrey) = self.ground_night();
        if std::env::var("CITYLIVE_TRACE_FLUSH").is_ok() {
            eprintln!(
                "flush: rects {} first {:?} cold {:.3} gdim {:.3} ggrey {:.3} tint {:?} glow {:.2} async {}",
                rects.len(),
                rects.first(),
                cold,
                gdim,
                ggrey,
                self.tint,
                self.glow,
                self.async_shadow,
            );
        }
        let water = std::mem::take(&mut self.water_mask);
        // B167/D157: while a re-tint job is filling the off-screen layer, a flush
        // must land in *both* layers — in the one on screen at the light it is
        // being shown at, and in the one that will replace it at the job's light.
        // Otherwise the patch would be reverted (or left a step of light away
        // from its neighbours) the moment the new layer is published.
        let retint_job = self.retint_job.take();
        for r in &rects {
            let r = r.intersect(&self.land_clip());
            if r.is_empty() {
                continue;
            }
            for y in r.y0..r.y1 {
                let row_amount = haze.get(y as usize).copied().unwrap_or(0.0);
                for x in r.x0..r.x1 {
                    let amount = if row_amount > 0.0 { elev.amount(&haze, x as usize, y as usize) } else { 0.0 };
                    let i = y as usize * w + x as usize;
                    let s = self.static_layer.px()[i];
                    let depth = self.static_layer.depth().and_then(|d| d.get(i)).copied();
                    let amount = foot_amount(amount, s, depth, &haze, self.cam.oy);
                    let is_water = water.get(i / 64).is_some_and(|b| b >> (i % 64) & 1 == 1);
                    // B167: the same per-pixel tint the full pass and the band
                    // job run (`retint_px`), so a patched rectangle cannot be
                    // left at another light than its neighbours.
                    let c = retint_px(
                        s,
                        depth,
                        &lut,
                        &bulbs,
                        amount,
                        (air.len() == w).then(|| air[x as usize]),
                        solid_air,
                        cold,
                        night_blue,
                        gdim,
                        ggrey,
                        is_water,
                        (y as usize) < self.sky_h,
                    );
                    self.tinted_static.px_mut()[i] = c;
                    if let Some(job) = &retint_job {
                        let next_amount = if job.haze.get(y as usize).copied().unwrap_or(0.0) > 0.0 {
                            job.elev.amount(&job.haze, x as usize, y as usize)
                        } else {
                            0.0
                        };
                        let next_amount = foot_amount(next_amount, s, depth, &job.haze, self.cam.oy);
                        let c2 = retint_px(
                            s,
                            depth,
                            &job.lut,
                            &job.bulbs,
                            next_amount,
                            (job.air.len() == w).then(|| job.air[x as usize]),
                            job.solid_air,
                            cold,
                            night_blue,
                            gdim,
                            ggrey,
                            is_water,
                            (y as usize) < self.sky_h,
                        );
                        if let Some(next) = self.tinted_next.as_mut() {
                            next.px_mut()[i] = c2;
                        }
                    } else if self.tint_fade < 1.0 {
                        // B175 #11: while a light crossfade runs, patch tinted_next too
                        // so a building added or removed does not ghost in from the old frame.
                        if let Some(next) = self.tinted_next.as_mut() {
                            next.px_mut()[i] = c;
                        }
                    }
                }
            }
            self.draw_lamp_pools(r);
        }
        self.retint_job = retint_job;
        self.haze_row = air;
        self.haze_elev = elev;
        self.water_mask = water;
        // D71: the patched rows may have changed opacity.
        {
            let w = self.width();
            let mut seen = vec![false; self.height()];
            for r in &rects {
                for y in r.y0.max(0)..r.y1.min(self.height() as i32) {
                    if std::mem::replace(&mut seen[y as usize], true) {
                        continue;
                    }
                    let row = &self.tinted_static.px()[y as usize * w..(y as usize + 1) * w];
                    let opaque = row.iter().all(|&p| p != TRANSPARENT);
                    if let Some(slot) = self.static_opaque.get_mut(y as usize) {
                        *slot = opaque;
                    } else if y >= 0 {
                        self.static_opaque.resize(self.height(), true);
                        self.static_opaque[y as usize] = opaque;
                    }
                }
            }
        }
        crate::steps::note("fl.post", t_post);
        self.layer_gen = self.layer_gen.wrapping_add(1);
        self.stats.last_flush_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.stats.last_flush_rects = n;
        self.stats.last_flush_rects_raw = raw_count;
        // The flush draws a subset: add what it drew to the last full rebuild's
        // counts, so the totals always describe the whole layer.
        self.stats.kit_draws += kit_total;
        self.stats.engine_draws += engine_total;
        self.stats.last_flush_area = area;
        self.stats.last_flush_draws = draws;
        self.stats.last_flush_visited = visited;
        // B72: the buildings this flush redrew have new faces recorded; their
        // old panes are dropped and their lights re-applied over the fresh dark
        // art.
        // B269: only those in the rectangles: the rest of a building (a tower crosses many pieces) is as
        // it was, panes and pixels, and its panes are carried over.
        let t_win = Instant::now();
        let faces = self.static_layer.take_faces();
        let fresh = self.static_layer.take_kit_panes();
        if !faces.is_empty() || !fresh.is_empty() {
            let mut keys: Vec<u32> = faces.iter().map(|f| f.0).chain(fresh.iter().map(|f| f.0)).collect();
            keys.sort_unstable();
            keys.dedup();
            let mut old: std::collections::HashMap<u32, crate::windows::Old> = keys.iter().filter_map(|&k| Some((k, self.windows.forget_for_repaint(k)?))).collect();
            let mut at: std::collections::HashMap<(u32, u32, i16, i16, u16), crate::windows::KitPane> = Default::default();
            for (&k, o) in old.iter_mut() {
                for p in std::mem::take(&mut o.kit) {
                    at.insert((k, p.spr, p.ox, p.oy, p.idx), p);
                }
            }
            let mut kit: Vec<(u32, crate::windows::KitPane)> = Vec::with_capacity(fresh.len());
            for (key, p) in fresh {
                if let Some(q) = at.get(&(key, p.spr, p.ox, p.oy, p.idx)) {
                    // (its whole glass, as recorded anew: the old one may be pruned)
                    if q.zcols == p.zcols && q.slot == p.slot && q.at == p.at && crate::windows::clear_of(&p.rect(), &rects) {
                        let mut q = at.remove(&(key, p.spr, p.ox, p.oy, p.idx)).expect("just seen");
                        if old[&key].painted {
                            q.kept = true;
                            kit.push((key, q));
                        } else {
                            // (nothing was painted as recorded; only which glass is hidden still holds)
                            kit.push((key, carry_hidden_glass(q, p)));
                        }
                        continue;
                    }
                }
                kit.extend(prune_kit_panes(vec![(key, p)], self.static_layer.depth(), self.static_layer.w));
            }
            crate::steps::note("fl.prune", t_win);
            self.windows.add_faces(faces);
            for (key, p) in kit {
                self.windows.add_kit(key, p);
            }
            for (k, o) in &old {
                self.windows.keep(*k, o, &rects);
            }
            self.refresh_windows(Some(&keys));
        }
        crate::steps::note("fl.win", t_win);
        if self.async_shadow && done > 0 {
            // (a piece much like its neighbour: dense streets follow dense streets)
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            self.flush_halve = done == 1 && ms > if self.flush_halve { FLUSH_SLOW_MS / 2.0 } else { FLUSH_SLOW_MS };
        }
    }

    /// Advance life and weather by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        self.tick_windows(dt);
        self.life.update(dt, &self.map);
        if let Some(r) = &mut self.rain {
            r.update(dt);
        }
    }

    pub fn rain_on(&self) -> bool {
        self.rain.is_some()
    }

    pub fn set_rain(&mut self, on: bool) {
        match (on, self.rain.is_some()) {
            (true, false) => {
                self.rain = Some(Rain::new(
                    self.width(),
                    self.height(),
                    self.seed,
                    crate::rain::DEFAULT_DROPS,
                ));
            }
            (false, true) => self.rain = None,
            _ => {}
        }
    }

    pub fn toggle_rain(&mut self) {
        self.set_rain(!self.rain_on());
    }

    /// Vehicles to draw this frame (B29). Off-screen ones are dropped, so a
    /// city whose traffic is outside the frame costs nothing.
    /// B154: is this point on a lane tile the picture cannot show a vehicle on
    /// (see [`Scene::tunnel`])?
    #[inline]
    pub fn in_tunnel(&self, x: f32, y: f32) -> bool {
        let (tx, ty) = (x.floor() as i32, y.floor() as i32);
        self.map.in_bounds(tx, ty) && self.tunnel.get((ty * self.map.w + tx) as usize).copied().unwrap_or(false)
    }

    pub fn set_traffic(&mut self, bodies: Vec<crate::traffic::Body>) {
        // Filter on the *projected* position, not the tile flag: the map's
        // bounding box is larger than the frame's diamond, so a tile can be
        // "in the world" and still project off-screen (B29).
        let (w, h) = (self.width() as f32, self.height() as f32);
        let visible = |s: &Scene, b: &crate::traffic::Body| {
            if s.in_tunnel(b.x, b.y) {
                return false;
            }
            let z = s.actor_map.ground_px(b.x, b.y);
            let (sx, sy) = s.cam.project(b.x, b.y, z);
            // (B247: the people's floor, `ground_floor_y`: on a short screen
            // the dissolved strip under the land line is not ground either)
            let floor = if s.sky_h > 0 { (s.ground_floor_y() as f32 + 2.0).max(s.sky_h as f32 - 2.0) } else { -24.0 };
            sx > -16.0 && sx < w + 16.0 && sy > floor.max(-24.0) && sy < h + 16.0
        };
        // B30: the frame changed where a vehicle was and where it is now.
        let old: Vec<Rect> = self
            .traffic
            .iter()
            .filter(|b| visible(self, b))
            .map(|b| self.traffic_rect(b))
            .collect();
        for r in old {
            self.mark_rect(r);
        }
        self.traffic = bodies.into_iter().filter(|b| visible(self, b)).collect();
        // B61d: each vehicle's screen position, once, for the shadow pass (it
        // runs per damaged rectangle and used to re-project every one of them).
        let before_px = std::mem::take(&mut self.traffic_px);
        self.traffic_px.clear();
        self.traffic_px.reserve(self.traffic.len());
        for b in &self.traffic {
            let z = self.actor_map.ground_px(b.x, b.y);
            let (sx, sy) = self.cam.project(b.x, b.y, z);
            self.traffic_px.push((sx as i32, sy as i32));
        }
        let h = self.height() as i32;
        self.traffic_bands
            .rebuild(h, self.traffic_px.iter().enumerate().map(|(i, p)| (p.1, i as u32)));
        // B61e: a vehicle that moved (or came or went) is a changed frame.
        self.moving_changed |= before_px.len() != self.traffic_px.len()
            || before_px.iter().zip(self.traffic_px.iter()).any(|(a, b)| a != b);
        // B210: a bus kneeling or a nose dipping where it stands is a change too.
        let shapes: Vec<u8> = self.traffic.iter().map(|b| b.motion.shape()).collect();
        self.moving_changed |= shapes != self.traffic_shapes;
        self.traffic_shapes = shapes;
        self.traffic_px_buf = before_px;
        let now: Vec<Rect> = self.traffic.iter().map(|b| self.traffic_rect(b)).collect();
        for r in now {
            self.mark_rect(r);
        }
    }

    pub fn traffic_count(&self) -> usize {
        self.traffic.len()
    }

    /// B150 stage 2: what stands at the open emergency scenes — the cordon, the
    /// crews, the trolley and the town's memorials. Both the outgoing and the
    /// incoming lists are marked dirty (B30), or a cone would stay on the road
    /// after the incident had closed.
    pub fn set_emergency(&mut self, items: Vec<crate::emergency::Item>) {
        // B247: nothing of a scene on ground behind the land line.
        let mut items: Vec<crate::emergency::Item> = items.into_iter().filter(|it| !self.ground_behind_land(it.at.0, it.at.1)).collect();
        // B123: heights on a burning building's wall follow its drawn storeys.
        let mut fit: Vec<((i32, i32), Option<f32>)> = Vec::new();
        for it in items.iter_mut() {
            let Some(b) = it.bld else { continue };
            let s = match fit.iter().find(|(k, _)| *k == b) {
                Some((_, s)) => *s,
                None => {
                    let s = crate::emergency::storey_px(&self.window_rects(b.0, b.1));
                    fit.push((b, s));
                    s
                }
            };
            if let Some(s) = s {
                crate::emergency::fit_to_wall(it, s);
            }
        }
        let old = std::mem::replace(&mut self.em, items);
        for it in &old {
            if let Some(r) = self.em_rect(it) {
                self.mark_rect(r);
            }
        }
        for it in &self.em.clone() {
            if let Some(r) = self.em_rect(it) {
                self.mark_rect(r);
            }
        }
    }

    /// One scene item's screen box (a generous margin: a cone's glow and a
    /// figure's shadow both reach past their anchor).
    fn em_rect(&self, it: &crate::emergency::Item) -> Option<Rect> {
        // B123: the reach of a jet, a ladder or a hose (and the tape's run).
        let (x0, y0, x1, y1) = crate::emergency::bounds(&self.cam, &self.actor_map, it);
        let r = Rect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32)
            .intersect(&Rect::from_size(self.width(), self.height()));
        (!r.is_empty()).then_some(r)
    }

    /// B59: the cars standing in bays. They do not move, so their damage is
    /// marked only when the set changes — a full car park costs no more than an
    /// empty one.
    pub fn set_parked(&mut self, bodies: Vec<crate::traffic::Body>) {
        let (w, h) = (self.width() as f32, self.height() as f32);
        let keep: Vec<crate::traffic::Body> = bodies
            .into_iter()
            .filter(|b| {
                // B124: the constable's car stands at its kerb even where the
                // scene draws that street as a ramp. B316: so does the fire
                // service's apparatus at its station's kerb (the fleet parks on
                // the street: a real-scale station fills its plot).
                let service = b.style == crate::traffic::Style::Police || b.kind == crate::traffic::Kind::Emergency;
                let on_ramp = service && {
                    let i = b.y.floor() as i32 * self.map.w + b.x.floor() as i32;
                    !self.tunnel_core.get(i.max(0) as usize).copied().unwrap_or(true)
                };
                if self.in_tunnel(b.x, b.y) && !on_ramp {
                    return false;
                }
                let (sx, sy) = self.cam.project(b.x, b.y, self.level_px(0) + b.lift as i32);
                let floor = if self.sky_h > 0 { (self.ground_floor_y() as f32 + 2.0).max(self.sky_h as f32 - 2.0) } else { -24.0 };
                sx > -16.0 && sx < w + 16.0 && sy > floor.max(-24.0) && sy < h + 16.0
            })
            .collect();
        let same = keep.len() == self.parked.len()
            && keep.iter().zip(self.parked.iter()).all(|(a, b)| {
                a.x == b.x && a.y == b.y && a.lift == b.lift && a.kind == b.kind && a.variant == b.variant
            });
        if same {
            return;
        }
        let old: Vec<Rect> = self.parked.iter().map(|b| self.screen_rect(b.x, b.y, 10)).collect();
        for r in old {
            self.mark_rect(r);
        }
        self.parked = keep;
        // B101: the bays never move, so their screen rows are indexed once, when
        // the set changes (they were scanned in full for every damaged rectangle).
        let h = self.height() as i32;
        // Keyed 32 px above the car's feet: the renderer's band search reaches 48 px
        // either way, and a tall vehicle (a van, a bus) reaches further up than that.
        let draw_rows: Vec<(i32, u32)> = self
            .parked
            .iter()
            .enumerate()
            .map(|(i, b)| (self.cam.project(b.x, b.y, self.actor_map.ground_px(b.x, b.y) + b.lift as i32).1 as i32 - 32, i as u32))
            .collect();
        self.parked_bands.rebuild(h, draw_rows);
        let ground_rows: Vec<(i32, u32)> = self
            .parked
            .iter()
            .enumerate()
            // B174: keyed where the shadow is drawn (the bay's ground and its
            // deck), as `draw_moving_shadows` projects it.
            .map(|(i, b)| (self.cam.project(b.x, b.y, self.map.ground_px(b.x, b.y) + b.lift as i32).1 as i32, i as u32))
            .collect();
        self.parked_shadow_bands.rebuild(h, ground_rows);
        let now: Vec<Rect> = self.parked.iter().map(|b| self.screen_rect(b.x, b.y, 10)).collect();
        for r in now {
            self.mark_rect(r);
        }
    }

    pub fn parked_count(&self) -> usize {
        self.parked.len()
    }

    /// Movers on screen after culling (D71: the idle rule's half).
    pub fn movers_shown_count(&self) -> usize {
        self.movers.len()
    }

    /// How many rectangles are waiting for the next composite, and how many
    /// the last animation step added (D71: "did anything move" without a scan).
    /// B261 (`--stats`): the area, in px, of the rectangles waiting for the next composite.
    pub fn pending_px(&self) -> i64 {
        self.pending.iter().chain(self.tree_pending.iter()).chain(self.water_pending.iter()).map(|r| r.area()).sum()
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len() + self.tree_pending.len() + self.water_pending.len()
    }

    /// B31: rail track, the station platform, the yard, the marina and the port.
    /// These never move, so they are baked into the static layer (a dirty-rect
    /// composite would otherwise paint over them).
    pub fn set_fixtures(&mut self, f: crate::rail::Fixtures) {
        let changed = f.track != self.fixtures.track
            || f.portals != self.fixtures.portals
            || f.crossings != self.fixtures.crossings
            || f.station != self.fixtures.station
            || f.station_platform != self.fixtures.station_platform
            || f.tram_line != self.fixtures.tram_line
            || f.tram_stops != self.fixtures.tram_stops
            || f.yard != self.fixtures.yard
            || f.marina != self.fixtures.marina
            || f.port != self.fixtures.port
            || f.containers != self.fixtures.containers
            || f.transit != self.fixtures.transit;
        self.fixtures = f;
        // B261: the claims and derived trees are a function of the map, the city
        // and the fixtures. The city rebuilds them itself (`set_city`), so a call
        // with the same fixtures (every frame) only rebuilds when a tile has been
        // set since; it used to rescan the whole map every frame (~9 ms).
        if changed || self.planting_stale || crate::b261_off("planting") {
            self.rebuild_planting();
        }
        if changed {
            self.rebuild_static();
            self.retint_static();
            self.mark_full();
        }
    }

    /// B31: trains, trams, boats and planes to draw this frame.
    pub fn set_movers(&mut self, mut movers: Vec<crate::rail::Body>) {
        // B124: the helicopter is drawn on its own (`crate::copter`).
        let copter = movers.iter().position(crate::copter::is_copter).map(|i| movers.remove(i));
        if let Some(b) = self.copter.take() {
            self.mark_rect(crate::copter::rect(&self.cam, &b));
        }
        if let Some(b) = &copter {
            self.mark_rect(crate::copter::rect(&self.cam, b));
        }
        self.copter = copter;
        let (w, h) = (self.width() as f32, self.height() as f32);
        let keep = |s: &Scene, b: &crate::rail::Body| {
            let z = if matches!(b.kind, crate::rail::Kind::Plane | crate::rail::Kind::Aircraft) {
                b.lift
            } else {
                s.actor_map.ground_px(b.x, b.y)
            };
            let (sx, sy) = s.cam.project(b.x, b.y, z);
            sx > -40.0 && sx < w + 40.0 && sy > -60.0 && sy < h + 40.0
        };
        // B79: a towel, an umbrella or a sunbather that has not changed since the
        // last frame costs no repaint at all.
        let shore_key = |b: &crate::rail::Body| (b.x.to_bits(), b.y.to_bits(), b.set, b.lift, b.phase.to_bits());
        // B188: a signal whose aspect has not changed is still too.
        let still = |k: crate::rail::Kind| matches!(k, crate::rail::Kind::Shore | crate::rail::Kind::Signal);
        let same: std::collections::HashSet<(u32, u32, u8, i32, u32)> = {
            let new_keys: std::collections::HashSet<_> = movers
                .iter()
                .filter(|b| still(b.kind))
                .map(|b| shore_key(b))
                .collect();
            self.movers
                .iter()
                .filter(|b| still(b.kind))
                .map(|b| shore_key(b))
                .filter(|k| new_keys.contains(k))
                .collect()
        };
        let old: Vec<Rect> = self
            .movers
            .iter()
            .filter(|b| keep(self, b))
            .filter(|b| !(still(b.kind) && same.contains(&shore_key(b))))
            .map(|b| self.mover_rect(b))
            .collect();
        for r in old {
            self.mark_rect(r);
        }
        self.movers = movers.into_iter().filter(|b| keep(self, b)).collect();
        let has_boats = self.movers.iter().any(|b| {
            matches!(b.kind, crate::rail::Kind::Boat | crate::rail::Kind::Ship | crate::rail::Kind::Ferry)
        });
        if !has_boats {
            self.mover_haze.clear();
        } else if self.mover_haze.is_empty() {
            self.mover_haze = self.boat_haze_rows();
        }
        // B61d: the shadow pass's screen positions, once per frame.
        let before_movers = std::mem::take(&mut self.movers_px);
        self.movers_px.clear();
        self.movers_px.reserve(self.movers.len());
        for b in &self.movers {
            let z = if matches!(b.kind, crate::rail::Kind::Plane | crate::rail::Kind::Aircraft) {
                b.lift
            } else {
                self.actor_map.ground_px(b.x, b.y)
            };
            let (sx, sy) = self.cam.project(b.x, b.y, z);
            self.movers_px.push((sx as i32, sy as i32));
        }
        let h = self.height() as i32;
        self.mover_bands
            .rebuild(h, self.movers_px.iter().enumerate().map(|(i, p)| (p.1, i as u32)));
        self.moving_changed |= before_movers.len() != self.movers_px.len()
            || before_movers.iter().zip(self.movers_px.iter()).any(|(a, b)| a != b);
        self.movers_px_buf = before_movers;
        let pad = self.movers.iter().zip(&self.movers_px).map(|(b, &(_, y))| {
            let r = self.mover_rect(b);
            (y - r.y0).max(r.y1 - y)
        });
        self.mover_pad = pad.max().unwrap_or(0);
        let now: Vec<Rect> = self
            .movers
            .iter()
            .filter(|b| !(still(b.kind) && same.contains(&shore_key(b))))
            .map(|b| self.mover_rect(b))
            .collect();
        for r in now {
            self.mark_rect(r);
        }
    }

    /// B93: a moving thing's damage box grown by the shadow it throws.
    ///
    /// `draw_moving_shadows` lays a shadow of up to `SHADOW_REACH` px along the
    /// light, outside the sprite's own box; boxes without it left the shadow's
    /// tip cut off or stale when the thing moved on (worst at dawn and dusk).
    /// The reach is the same 56 px the shadow pass culls with.
    fn with_shadow(&self, r: Rect, x: f32, y: f32, height: f32) -> Rect {
        self.with_shadow_px(r, x, y, height, height)
    }

    /// B104f: how tall a pedestrian's cast shadow may be drawn.
    ///
    /// A figure is 17 px tall, and at a 2° sun the swept footprint runs ~70 px
    /// across the ground — four times the figure — and `with_shadow` grew the
    /// *damage* box by the same amount. With ~3000 walkers that alone was most
    /// of why a dusk frame asked for a megapixel. The cap is two sprite heights;
    /// it is reached only when the sun is already very low, and it scales the
    /// height the shadow is drawn from, so `draw_actor_shadow_in` still lays one
    /// complete soft footprint rather than cutting a long one off.
    fn figure_shadow_height(&self, height: f32) -> f32 {
        const CAP_PX: f32 = 34.0; // two 17-px figures
        let Some(sh) = self.light.actor() else {
            return height;
        };
        // Screen px of shadow per px of caster height. `draw_actor_shadow_in`
        // offsets the ground point by (sh.dx, sh.dy) tiles, and this camera
        // turns that into ((dx - dy)·HALF_W, (dx + dy)·HALF_H) on screen.
        let kx = (sh.dx - sh.dy) * map::iso_consts::half_w() as f32;
        let ky = (sh.dx + sh.dy) * map::iso_consts::half_h() as f32;
        let per_px = (kx * kx + ky * ky).sqrt();
        if per_px <= 1e-3 {
            return height;
        }
        height.min(CAP_PX / per_px)
    }

    /// As [`with_shadow`], from a shadow the caller has already sized.
    fn with_shadow_px(&self, r: Rect, x: f32, y: f32, height: f32, shadow_h: f32) -> Rect {
        let Some(sh) = self.light.actor() else {
            return r;
        };
        let _ = height;
        let z = self.actor_map.ground_px(x, y);
        let a = self.cam.project(x, y, z);
        let b = self.cam.project(x + sh.dx * shadow_h, y + sh.dy * shadow_h, z);
        let reach = SHADOW_REACH as f32;
        let ox = (b.0 - a.0).clamp(-reach, reach) as i32;
        let oy = (b.1 - a.1).clamp(-reach, reach) as i32;
        r.union(&Rect::new(r.x0 + ox, r.y0 + oy, r.x1 + ox, r.y1 + oy)).expanded(1)
    }

    /// B269: where `draw_moving_shadows` lays a mover's shadow: on the ground under it, its footprint
    /// and the same swept along the light (the bounds `draw_actor_shadow_in` paints in, and a pixel).
    fn shadow_box(&self, x: f32, y: f32, hw: f32, hh: f32, height: f32) -> Rect {
        let Some(sh) = self.light.actor() else {
            return Rect::EMPTY;
        };
        let h = shadow_cap(&sh, height);
        let z = self.actor_map.ground_px(x, y);
        let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for t in [0.0f32, 1.0] {
            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let c = self.cam.project(x + sx * hw + sh.dx * h * t, y + sy * hh + sh.dy * h * t, z);
                r = Rect::new(r.x0.min(c.0 as i32), r.y0.min(c.1 as i32), r.x1.max(c.0 as i32), r.y1.max(c.1 as i32));
            }
        }
        r.expanded(3)
    }

    /// B126 r2: the screen box an aircraft can touch (see `mover_rect`).
    fn aircraft_rect(&self, b: &crate::rail::Body, sx: f32, sy: f32) -> Rect {
        let pose = crate::rail::air_pose_of(b);
        let kind = crate::aircraft_model::Kind::from_code(pose.kind);
        let (hw, up, down) = crate::aircraft_model::extent(kind);
        let (x, y) = (sx as i32, sy as i32);
        let mut r = Rect::new(x - hw, y - up, x + hw + 1, y + down + 1);
        if b.kind == crate::rail::Kind::Plane {
            // (B307: the trail runs up to its full length behind along the
            // screen heading, which can be steep: a half-length vertical
            // reach left the top of a trail on screen.)
            let c = crate::rail::CONTRAIL_PX + 5;
            return Rect::new(r.x0 - c, r.y0 - c, r.x1 + c, r.y1 + c).expanded(2);
        }
        let ground = self.actor_map.ground_px(b.x, b.y);
        let lift = (b.lift - ground).max(0) as f32;
        let (gx, gy) = self.cam.project(b.x, b.y, ground);
        let (gx, gy) = (gx as i32, gy as i32);
        // The ground under it: smoke, spray, wake, the beam's pool and the soft
        // contact shadow.
        let reach = (crate::aircraft_model::BEAM_TILES * map::iso_consts::half_w() as f32 * 1.5) as i32;
        let g = Rect::new(gx - hw - reach, gy - reach / 2 - 24, gx + hw + reach, gy + reach / 2 + 8);
        r = r.union(&g);
        // The cast shadow, offset by the world's rule for its height.
        if let Some((tx, ty)) = self.light.ground_offset(lift) {
            let (ax, ay) = self.cam.project(b.x + tx, b.y + ty, self.actor_map.ground_px(b.x + tx, b.y + ty).min(b.lift));
            let (ox, oy) = (ax as i32 - gx, ay as i32 - gy);
            if self.light.caster().is_some_and(|c| c.alt >= 8.0) {
                // The shadow of the whole airframe stretches the same way.
                let stretch = (up as f32 / (self.light.caster().map(|c| c.alt).unwrap_or(45.0).to_radians().tan() * 2.0)) as i32;
                let s = Rect::new(gx + ox - hw - stretch, gy + oy - down - stretch, gx + ox + hw + stretch, gy + oy + down + stretch);
                r = r.union(&s);
            }
        }
        r.expanded(2)
    }

    /// B104f: a figure's damage box, grown only by the shadow it actually draws.
    fn with_figure_shadow(&self, r: Rect, x: f32, y: f32, height: f32) -> Rect {
        let h = self.figure_shadow_height(height);
        self.with_shadow_px(r, x, y, height, h)
    }

    /// The screen box one vehicle can touch: its sprite, its lamps and signals
    /// (B93: they reach 20 px behind and 8 px past the old 20 x 30 box, and an
    /// emergency flash 15 px above it) and its shadow.
    pub fn traffic_rect(&self, b: &crate::traffic::Body) -> Rect {
        let mut r = self.screen_rect(b.x, b.y, 10);
        // The indicator sits on the nose corner, half a tile across and 0.42
        // along (`traffic.rs`): heading -y its right lamp projects ~0.92 of a
        // half tile right of the anchor, the mirror of the left lamp the 21 px
        // on the left was sized for (B302 r2: the old 9 px left it 11 px out).
        r.x0 -= 21;
        r.x1 += 21;
        r.y1 += 6;
        if b.kind == crate::traffic::Kind::Emergency {
            r.y0 -= 16;
            // B124: the cruiser's light wash reaches 18 px either side.
            if b.style == crate::traffic::Style::Police {
                r.x1 += 12;
                r.y0 -= 6;
            }
        }
        self.with_shadow(r, b.x, b.y, b.kind.height_px() as f32)
    }

    /// The screen rect one mover can touch: its head, every unit following it
    /// and the wake. A freight train is eight cars long, so this is not a fixed
    /// box any more (B58: the rects were sized for four).
    pub fn mover_rect(&self, b: &crate::rail::Body) -> Rect {
        let z = if matches!(b.kind, crate::rail::Kind::Plane | crate::rail::Kind::Aircraft) {
            b.lift
        } else if b.kind == crate::rail::Kind::Train {
            crate::trains::unit_z(&self.actor_map, b.x, b.y, b.dir, b.car.model)
        } else {
            self.actor_map.ground_px(b.x, b.y)
        };
        let (sx, sy) = self.cam.project(b.x, b.y, z);
        // B93: half-width, height above and depth below the anchor, measured
        // against what each kind paints (`tests/damage_equiv.rs`): a train, tram
        // or bus stands 30 px tall (the old 14 left its roof and wires behind), a
        // plane on the runway reaches 38 px below its anchor, a crossing's arms
        // 39 px sideways and 47 px down.
        let (px, up, down) = match b.kind {
            crate::rail::Kind::Plane | crate::rail::Kind::Aircraft => (0, 0, 0),
            // B216: ground vehicles (a baggage train trails ~0.5 tile), the
            // beacon on the tower and a jet bridge (its root rides in the
            // trail, which the box takes in below).
            crate::rail::Kind::Airside => match b.set {
                crate::airfield::code::BEACON => (14, b.lift + 8, 4),
                crate::airfield::code::BRIDGE => (20, 30, 8),
                _ => (30, 30, 18),
            },
            crate::rail::Kind::Crossing => (39, 30, 47),
            crate::rail::Kind::Crane => (24, 30, 33),
            crate::rail::Kind::Crew => (6, 8, 8),
            crate::rail::Kind::Signal => crate::transit::SIGNAL_EXTENT,
            crate::rail::Kind::Shore => crate::shore::extent(b.set, b.lift),
            // B182: one unit of a train, its own model's box (smoke included).
            crate::rail::Kind::Train => b.car.model.extent(),
            crate::rail::Kind::Tram | crate::rail::Kind::Bus => (24, 30, 16),
            _ => (24, 14, 14),
        };
        let mut r = Rect::new(
            sx as i32 - px,
            sy as i32 - up,
            sx as i32 + px,
            sy as i32 + down,
        );
        // B91: a boat's own box, wake and mast included, plus a pixel to bob in.
        if matches!(b.kind, crate::rail::Kind::Boat | crate::rail::Kind::Ship | crate::rail::Kind::Ferry) {
            let class = match b.kind {
                crate::rail::Kind::Boat => crate::boats::Class::Boat,
                crate::rail::Kind::Ship => crate::boats::Class::Ship,
                _ => crate::boats::Class::Ferry,
            };
            let (bk, _) = crate::boats::BoatKind::decode(class, b.set);
            let (hw, up, down) = bk.extent();
            r = Rect::new(sx as i32 - hw, sy as i32 - up - 1, sx as i32 + hw, sy as i32 + down + 1);
        }
        // B126 r2: an aircraft's box is its 3D model's at any pose, its shadow
        // where the sun puts it for its height, the landing light's beam and
        // pool ahead, the smoke and spray behind; a cruising airliner's carries
        // its contrail.
        if matches!(b.kind, crate::rail::Kind::Aircraft | crate::rail::Kind::Plane) {
            return self.aircraft_rect(b, sx, sy);
        }
        // B93: the shadow it throws (not a boat's, not an airborne thing's, not
        // a barrier's: the shadow pass skips those).
        if b.lift <= 8
            && !matches!(
                b.kind,
                crate::rail::Kind::Boat
                    | crate::rail::Kind::Ship
                    | crate::rail::Kind::Ferry
                    | crate::rail::Kind::Crossing
                    | crate::rail::Kind::Crane
                    | crate::rail::Kind::Crew
                    | crate::rail::Kind::Signal
                    | crate::rail::Kind::Airside
            )
        {
            let (hw, hh, height) = mover_foot(b);
            r = self.with_shadow(r, b.x, b.y, height);
            // Nothing casts in twilight, under a dead overcast or with no moon: a union with the empty
            // box would reach back to the frame's corner.
            let sb = self.shadow_box(b.x, b.y, hw, hh, height);
            if !sb.is_empty() {
                r = r.union(&sb);
            }
        }
        // The trailing units hang back along the route; a train's last car can
        // be 300 px away.
        if b.cars > 0 {
            for t in b.trail.iter().take(b.cars as usize) {
                let z2 = self.actor_map.ground_px(t.0, t.1);
                let (cx, cy) = self.cam.project(t.0, t.1, z2);
                let (hw, up, down) = if matches!(b.kind, crate::rail::Kind::Boat | crate::rail::Kind::Ship | crate::rail::Kind::Ferry) {
                    crate::boats::BoatKind::Barge.extent()
                } else {
                    (24, 30, 16)
                };
                r = r.union(&Rect::new(
                    cx as i32 - hw,
                    cy as i32 - up - 1,
                    cx as i32 + hw,
                    cy as i32 + down + 1,
                ));
            }
        }
        r
    }

    pub fn mover_count(&self) -> usize {
        self.movers.len()
    }

    /// Actors only: the part of the frame the depth plane affects.
    pub fn draw_actors(&self, dst: &mut Framebuffer) {
        self.life
            .draw(dst, &self.cam, &self.actor_map, self.depth(), self.depth_mode);
    }

    /// B60/D74 item 3: the small projected shadow every moving thing throws,
    /// from the same [`LightState`] as the static shadows. Drawn once per frame
    /// over the baked ground and *under* the thing itself, depth-tested against
    /// the static layer so a shadow behind a wall stays behind it.
    ///
    /// Extents are the actor's ground footprint in tiles and its height in
    /// pixels — the numbers the sprites are drawn from, so a bus throws a
    /// longer shadow than a person.
    pub fn draw_moving_shadows(&self, dst: &mut Framebuffer) {
        let Some(sh) = self.light.actor() else {
            return;
        };
        let depth = self.depth();
        let cam = &self.cam;
        let map = &self.actor_map;
        // B61c: a damage-limited composite draws this once per *damaged
        // rectangle*, and a rush hour has nine hundred residents — drawing a
        // shadow for every one of them for every rectangle was 62 % of a
        // rush-hour frame (`perf`). The clip is what put_blended would enforce
        // anyway, so an actor whose shadow cannot land in it is skipped before
        // any projection.
        let clip = dst.clip();
        // B174: the cull reaches the shadow's offset (capped at `SHADOW_REACH`
        // below) plus the footprint swept with it (a bus or a tram is ~35 px
        // from its anchor to its end), or a damaged rectangle over the far end
        // of a long low-light shadow skipped it while a full frame drew it.
        const REACH: i32 = SHADOW_REACH + SHADOW_FOOT;
        // B174: no mover's shadow is drawn longer than `SHADOW_REACH` px: the
        // damage box (`with_shadow_px`) is clamped there too, so a longer one
        // (a car under a 5° moon is ~250 px) was neither culled in nor damaged.
        // Figures already have a tighter cap (`figure_shadow_height`).
        let cap = move |h: f32| shadow_cap(&sh, h);
        let in_clip = |px: i32, py: i32| {
            px + REACH >= clip.x0
                && px - REACH < clip.x1
                && py + REACH >= clip.y0
                && py - REACH < clip.y1
        };
        // B101: the cheap exact cull. The swept footprint of a shadow lies inside
        // the box from the anchor, grown by the footprint and by the shadow's own
        // offset, so an actor whose box misses the clip never reaches the 8
        // projections `draw_actor_shadow_in` does to find that out. (The REACH
        // test above stays: it decides which shadows exist at all.)
        let reaches = |x: f32, y: f32, z: i32, hw: f32, hh: f32, height: f32| -> bool {
            let (sx, sy) = cam.project(x, y, z);
            let (sx, sy) = (sx as i32, sy as i32);
            let foot = hw.max(hh).max(0.01) * 2.0;
            let fx = (foot * map::iso_consts::half_w() as f32).ceil() as i32 + 3;
            let fy = (foot * map::iso_consts::half_h() as f32).ceil() as i32 + 3;
            let ox = ((sh.dx - sh.dy) * map::iso_consts::half_w() as f32 * height) as i32;
            let oy = ((sh.dx + sh.dy) * map::iso_consts::half_h() as f32 * height) as i32;
            sx + fx + ox.max(0) + 2 >= clip.x0
                && sx - fx + ox.min(0) - 2 < clip.x1
                && sy + fy + oy.max(0) + 2 >= clip.y0
                && sy - fy + oy.min(0) - 2 < clip.y1
        };
        // B59b: cars standing in bays cast the sun's shadow too (the deck's
        // roof cars stand at their deck's height).
        let mut parked_shadow = |i: usize| {
            let b = &self.parked[i];
            // B174: culled where the shadow is drawn, at the bay's ground and
            // deck height (it was projected at 0: on raised ground or an upper
            // deck a small rectangle over the shadow skipped it).
            let z = map.ground_px(b.x, b.y) + b.lift as i32;
            let (px, py) = self.cam.project(b.x, b.y, z);
            if !in_clip(px as i32, py as i32) {
                return;
            }
            let len = b.kind.length_px() as f32 / map::iso_consts::tile_w() as f32;
            let wid = b.kind.width_px() as f32 / map::iso_consts::tile_w() as f32;
            let (hl, hw2) = (len * 0.5, wid * 0.5);
            let diag = 1.0 - 0.35 * b.dir.0.abs().min(b.dir.1.abs());
            let (hw, hh) = ((b.dir.0.abs() * hl + b.dir.1.abs() * hw2) * diag, (b.dir.1.abs() * hl + b.dir.0.abs() * hw2) * diag);
            let height = cap(b.kind.height_px() as f32);
            if !reaches(b.x, b.y, z, hw, hh, height) {
                return;
            }
            let key = crate::actors::actor_key(b.x.floor() as i32, b.y.floor() as i32);
            let _ = crate::light::draw_actor_shadow_in(dst, cam, depth, &self.shadow, key, b.x, b.y, z, hw, hh, height, &sh, true);
        };
        if self.parked_shadow_bands.is_empty() {
            for i in 0..self.parked.len() {
                parked_shadow(i);
            }
        } else {
            self.parked_shadow_bands.for_each(clip, REACH, |i| parked_shadow(i as usize));
        }
        let mut one = |x: f32, y: f32, hw: f32, hh: f32, height: f32, key: u16| {
            let height = cap(height);
            let z = map.ground_px(x, y);
            if !reaches(x, y, z, hw, hh, height) {
                return;
            }
            let _ = crate::light::draw_actor_shadow_in(dst, cam, depth, &self.shadow, key, x, y, z, hw, hh, height, &sh, true);
        };
        for c in &self.life.cars {
            let (x, y) = c.position();
            let (px, py) = self.screen_of(x, y);
            if !in_clip(px, py) {
                continue;
            }
            one(x, y, 0.15, 0.15, 12.0, crate::actors::actor_key(c.tx, c.ty));
        }
        for p in &self.life.peds {
            let (px, py) = self.screen_of(p.x, p.y);
            if !in_clip(px, py) {
                continue;
            }
            one(p.x, p.y, 0.04, 0.04, 8.0, crate::actors::actor_key(p.x.floor() as i32, p.y.floor() as i32));
        }
        // B61e: nine hundred residents, visited by band instead of by the
        // whole list once per damaged rectangle.
        let mut person = |i: usize| {
            let f = self.people[i];
            if let Some(&(px, py)) = self.people_px.get(i) {
                if !in_clip(px, py) {
                    return;
                }
            }
            // B195: somebody on a roof casts no shadow on the street below
            // (the deck's own shade is the building's).
            if f.lift >= crate::people::ROOF_LIFT {
                return;
            }
            let h = if f.child { 11.0 } else { 17.0 };
            // B104f: the same capped height the damage box is sized with.
            let h = self.figure_shadow_height(h);
            one(f.x, f.y, 0.05, 0.05, h, crate::actors::actor_key(f.x.floor() as i32, f.y.floor() as i32));
        };
        if self.people_bands.is_empty() {
            for i in 0..self.people.len() {
                person(i);
            }
        } else {
            self.people_bands.for_each(clip, REACH, |i| person(i as usize));
        }
        // B61d: every kind of actor is culled against the clip from a screen
        // position computed once a frame (B61c did this for the residents only).
        // Without it each vehicle, tram and settler was projected *and* its
        // shadow diamonds walked for every damaged rectangle — 3 ms of a
        // rush-hour frame at 7040x1440.
        let mut vehicle = |i: usize| {
            let b = &self.traffic[i];
            if let Some(&(px, py)) = self.traffic_px.get(i) {
                if !in_clip(px, py) {
                    return;
                }
            }
            let len = b.kind.length_px() as f32 / map::iso_consts::tile_w() as f32;
            let wid = b.kind.width_px() as f32 / map::iso_consts::tile_w() as f32;
            let (hl, hw2) = (len * 0.5, wid * 0.5);
            let diag = 1.0 - 0.35 * b.dir.0.abs().min(b.dir.1.abs());
            let (hw, hh) = ((b.dir.0.abs() * hl + b.dir.1.abs() * hw2) * diag, (b.dir.1.abs() * hl + b.dir.0.abs() * hw2) * diag);
            one(
                b.x,
                b.y,
                hw,
                hh,
                b.kind.height_px() as f32,
                crate::actors::actor_key(b.x.floor() as i32, b.y.floor() as i32),
            );
        };
        if self.traffic_bands.is_empty() {
            for i in 0..self.traffic.len() {
                vehicle(i);
            }
        } else {
            self.traffic_bands.for_each(clip, REACH, |i| vehicle(i as usize));
        }
        let mut mover = |i: usize| {
            let m = &self.movers[i];
            if m.lift > 8 {
                return; // in the air: nothing to fall on
            }
            if matches!(
                m.kind,
                crate::rail::Kind::Crossing
                    | crate::rail::Kind::Crane
                    | crate::rail::Kind::Crew
                    | crate::rail::Kind::Signal
                    | crate::rail::Kind::Shore
                    | crate::rail::Kind::Airside
                    // B126: an aeroplane throws its own airframe-shaped shadow,
                    // drawn with the sprite (the generic ellipse is a person's).
                    | crate::rail::Kind::Aircraft
            ) {
                return; // a barrier, a trolley and a worker's own shadow is not ours to cast
            }
            if matches!(
                m.kind,
                crate::rail::Kind::Boat | crate::rail::Kind::Ship | crate::rail::Kind::Ferry
            ) {
                return; // B91: a boat sits in the water with its own dark contact ring
            }
            let (hw, hh, height) = mover_foot(m);
            one(m.x, m.y, hw, hh, height, crate::actors::actor_key(m.x.floor() as i32, m.y.floor() as i32));
        };
        // B269: not by `mover_bands`: those rows are the sprites' (a train's on its rails, a plane's at
        // its lift), and the shadow falls on the ground, elsewhere on a slope. `reaches` is the cull.
        for i in 0..self.movers.len() {
            mover(i);
        }
        for &(x, y, _f) in &self.walkers {
            let (px, py) = self.screen_of(x, y);
            if !in_clip(px, py) {
                continue;
            }
            one(x, y, 0.04, 0.04, 8.0, crate::actors::actor_key(x as i32, y as i32));
        }
        for &(x, y, _kind, _phase) in &self.settlers {
            let (px, py) = self.screen_of(x, y);
            if !in_clip(px, py) {
                continue;
            }
            one(x, y, 0.05, 0.05, 10.0, crate::actors::actor_key(x as i32, y as i32));
        }
        // B43c: cranes and site plant throw their own, from the same light.
        for rig in &self.rigs {
            if rig.bounds.expanded(120).intersects(&clip) {
                rig.shadow(dst, depth, cam, &sh, self.rig_t());
            }
        }
    }

    /// Compose one frame: sky, cached static layer, depth-tested actors, weather.
    pub fn composite(&self, dst: &mut Framebuffer) {
        self.composite_rect(dst, Rect::from_size(dst.w, dst.h));
    }

    /// The sky band's pixel `i` as the composite lays it down.
    ///
    /// B167 r2: mid-ease that is the blended colour, not the newest band, or the land line would
    /// show again where [`mask_above_land`](Self::mask_above_land) puts it.
    fn sky_px(&self, i: usize) -> Color {
        let n = self.sky.px()[i];
        match &self.sky_prev {
            Some(old) if self.tint_fade < 1.0 => {
                crate::framebuffer::Fade::new(self.tint_fade).px(n, old.px().get(i).copied().unwrap_or(n))
            }
            _ => n,
        }
    }

    /// B269: what lies behind a mover at pixel `i`: the ground's colour, or where the map has none
    /// the sky or the far haze the base passes lay there. (It used to be read back from the frame,
    /// at the mover's own point, which a damaged rectangle or a band need not hold.)
    fn behind_px(&self, i: usize) -> Color {
        match self.tinted_static.px().get(i).copied() {
            Some(c) if c != TRANSPARENT => c,
            _ if i < self.sky.px().len() => self.sky_px(i),
            _ => self.haze_row.get(i % self.width().max(1)).or(self.haze_row.first()).copied().unwrap_or(TRANSPARENT),
        }
    }

    /// Hide the map's bare ground above the land line, and nothing else
    /// (B42b).
    ///
    /// The world is painted a little way into the sky band so a tree or a spire
    /// on the back row is not cut off. Bare ground up there is replaced by the
    /// band's own pixel, so the ground simply ends where the painted distance
    /// begins — no melt, no slab, no seam. Anything standing up (a wall, a
    /// canopy, a lamp post) is kept whole, drawn over the band.
    fn mask_above_land(&self, dst: &mut Framebuffer, r: Rect) {
        if self.sky_h == 0 || self.sky.h == 0 {
            return;
        }
        let top = self.scan_top();
        let y0 = r.y0.max(top);
        let y1 = r.y1.min(self.sky_h as i32);
        if y1 <= y0 {
            return;
        }
        let r = r.intersect(&dst.bounds());
        let (y0, y1) = (y0.max(r.y0), y1.min(r.y1));
        let x0 = r.x0.max(0) as usize;
        let x1 = r.x1.max(0) as usize;
        if x1 <= x0 {
            return;
        }
        let w = self.width();
        // B269 r7: while a paint-over runs, the rows of the last whole layer (`mask_hold`).
        let (base, px, depth) = match &self.mask_hold {
            Some((t, px, d)) if self.rebuild_job.is_some() => (*t as usize * w, &px[..], &d[..]),
            _ => (0, self.static_layer.px(), self.static_layer.depth().unwrap_or(&[])),
        };
        for y in y0..y1 {
            let row = y as usize * w;
            let Some(rpx) = row.checked_sub(base).and_then(|k| px.get(k + x0..k + x1)) else { continue };
            if rpx.iter().all(|&p| p == TRANSPARENT) {
                continue;
            }
            for x in x0..x1 {
                let i = row + x;
                let src = rpx[x - x0];
                if src == TRANSPARENT {
                    continue;
                }
                // B90: anything that stands up (a prop, a building) may rise
                // past the horizon and keeps every pixel; bare ground and lanes
                // belong to the world behind it and go.
                // B105: a lane only *looked* like an upstand because it is a
                // [`TAG_BUILT`] work surface. It is ground, and the highway that
                // leaves the map is drawn on the back rows of the map, above the
                // land line: keeping it painted it over the far ridges and into
                // the sky. It goes with the ground here.
                // B250: and every other pixel a building paints (its lit and
                // open panes, 0xFE; a frame's steel and work lights) stands
                // up with its walls, or a back-row tower's upper floors show
                // the sky through every lit window.
                // B243 round 5 (merged into `stands_up`): so do its unlit
                // night panes (alpha 0) and its night floor colour; masking
                // those left a wireframe ghost of a back-row tower at night.
                if !stands_up(src, depth.get(i - base).copied()) {
                    dst.set_at(i, self.sky_px(i));
                }
            }
        }
    }

    /// Compose only `r` (B30): the same layers, clipped. The caller guarantees
    /// that nothing outside `r` changed since the last composite.
    pub fn composite_rect(&self, dst: &mut Framebuffer, r: Rect) {
        self.base_passes(dst, r);
        self.compose_over(dst, r);
    }

    /// B269: compose `rects` with the pool's threads: the same pixels as calling
    /// [`composite_rect`](Self::composite_rect) on each in order, whatever the thread count.
    ///
    /// The frame is cut into bands of whole rows of about equal work; each band is drawn by one
    /// thread, through a window of the frame that holds only those rows. A composite is a function
    /// of the scene and the clip, so where it is cut cannot change a pixel.
    ///
    /// Serial when the work is too small to share, and for an ending (its caches follow the map
    /// as it was when they were filled, per thread) and the test scene's rain (it ignores the clip).
    pub fn composite_rects(&self, dst: &mut Framebuffer, rects: &[Rect], pool: &crate::par::Pool) {
        let serial = |dst: &mut Framebuffer| {
            for r in rects {
                self.composite_rect(dst, *r);
            }
        };
        if pool.threads() < 2 || self.ending.is_some() || self.rain.is_some() || !dst.splittable() {
            return serial(dst);
        }
        let (w, h) = (dst.w, dst.h);
        let Some(bands) = crate::par::plan_bands(rects, w, h, pool.threads()) else {
            return serial(dst);
        };
        let em = crate::emergency::shared_sprites();
        // Each band's rows, taken once by whichever thread draws the band.
        let mut rows = Vec::with_capacity(bands.len());
        let mut rest = dst.px_mut();
        let mut at = 0usize;
        for &(y0, y1) in &bands {
            let (_, tail) = rest.split_at_mut((y0 - at) * w);
            let (mine, tail) = tail.split_at_mut((y1 - y0) * w);
            rows.push(std::sync::Mutex::new(Some(mine)));
            rest = tail;
            at = y1;
        }
        let ok = pool.run(bands.len(), &|i| {
            let Some(mine) = rows[i].lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
            let (y0, y1) = bands[i];
            crate::emergency::adopt_sprites(&em);
            let band = Rect::new(0, y0 as i32, w as i32, y1 as i32);
            // SAFETY: `mine` is this closure's exclusive borrow of these rows and outlives `fb`.
            let mut fb = unsafe { Framebuffer::window(w, h, y0, mine) };
            for r in rects {
                let r = r.intersect(&band);
                if !r.is_empty() {
                    self.composite_rect(&mut fb, r);
                }
            }
        });
        drop(rows);
        if !ok {
            // A pass reached outside its band (a bug: the panic is in the log). The frame must
            // still be right, so it is drawn again in one piece. B320: and the failure is counted
            // and said once a minute — a drawer that panics on every frame must not be a silent
            // doubling of the frame cost.
            crate::par::note_band_panic();
            serial(dst);
        }
    }

    /// The passes that lay down the world under the water's ripples: the sky,
    /// the static layer, the cast shadows, the horizon mask and the trees.
    fn base_passes(&self, dst: &mut Framebuffer, r: Rect) {
        let mut lap = pass_time::Lap::new();
        dst.set_clip(r);
        // B167 r2: the band eases with the ground when a big light step is
        // crossing, so the horizon and the land under it can never differ.
        dst.copy_sky_fade(&self.sky, self.sky_prev.as_ref(), self.tint_fade);
        lap.mark(0);
        // B42c/D71: the far-ground haze is laid down with the static layer in
        // one pass. Where the map's diamond has not reached (its back corners,
        // on some seeds) the zig-zag edge of the world would otherwise show
        // bare frame.
        let fade = if self.tint_fade < 1.0 {
            self.tinted_next.as_ref().map(|old| (old, self.tint_fade))
        } else {
            None
        };
        dst.blit_fb_hazed_fade(
            &self.tinted_static,
            fade,
            &self.haze_row,
            self.sky_h as i32,
            &self.static_opaque,
            self.scan_top(),
        );
        lap.mark(1);
        // B60: the cast-shadow plane, applied over what the static layer laid down.
        // B109c item 3: the plane is baked with the distance haze already in it
        // (see `rebake_shadow`), so a shadow cannot darken ground that has
        // dissolved into the air at the back of the map.
        dst.shade_rows(&self.shadow, &self.shadow_lut);
        lap.mark(2);
        self.mask_above_land(dst, r);
        lap.mark(3);
        // B69: the trees, swayed by the wind, over the ground and under
        // everything that stands in front of them.
        // B109c item 3: the ones at the back of the map take the distance haze,
        // so the world's edge dissolves into the treeline instead of ending on
        // a row of crisp canopies.
        let haze_px = |x: i32, y: i32| -> f32 {
            if x < 0 || y < 0 {
                return 0.0;
            }
            self.haze_elev
                .amount(&self.haze_prof, x as usize, y as usize)
        };
        self.trees.set_horizon_y(tree_floor(self.sky_h, self.height()));
        self.trees.draw(
            dst,
            r.intersect(&self.land_clip()),
            self.static_layer.depth().unwrap_or(&[]),
            self.static_layer.px(),
            // B167 r2: the canopies keep the light the ground on screen is at,
            // easing with it — a canopy must never change colour before the
            // ground under it does.
            self.shade_tint(),
            &self.holiday.garland[..self.holiday.bulbs.max(1)],
            night_pixel,
            {
                // The grade of the light the ground on screen is at (`shade_tint`
                // eases it through a step), or every canopy would jump the whole
                // grade on the publish frame while the lawn under it eases.
                let (dim, grey) = ground_night_of(&self.shade_tint(), &self.light);
                (dim * SOLID_NIGHT, grey * SOLID_NIGHT)
            },
            &self.haze_row,
            &haze_px,
        );
        lap.mark(4);
        dst.set_clip(r);
        // B50: the ending's sky (the swollen sun, the falling moon, the comet)
        // and its ground (lava, ice, the machine traces, the flood's foam).
        if self.ending.is_some() {
            if let Some(ctx) = self.ending_ctx() {
                dst.set_clip(r);
                if r.intersects(&self.ending_gbb) {
                    crate::ending::draw_ground(dst, &ctx);
                }
            }
        }
        lap.mark(5);
        // B62: the rainbow hangs in the sky band, behind the clouds.
        if self.spec.rainbow_on() {
            dst.set_clip(r.intersect(&Rect::new(0, 0, self.width() as i32, self.sky_h as i32)));
            self.draw_rainbow(dst);
            dst.set_clip(r);
        }
    }

    /// B87: everything painted over the base plane: the water's ripples, the
    /// nightlife, the cloud shade, the traffic, the people and the weather.
    fn compose_over(&self, dst: &mut Framebuffer, r: Rect) {
        let mut lap = pass_time::Lap::new();
        dst.set_clip(r);
        if self.water.anim {
            dst.set_clip(r.intersect(&self.land_clip()));
            // B42f: the animated ripple highlights are *not* hazed by
            // `retint_static` (they are painted per frame, after it), so a lake
            // at the back of the map threw bright cyan streaks across the
            // horizon. In the rows where the haze is nearly opaque the water is
            // left to the hazed static layer alone: its highlights would be
            // invisible under the haze anyway.
            let strong = (self.haze_depth() * 0.142) as i32;
            let haze_bottom = self.sky_h as i32 + strong;
            // D71: only the tiles inside the damage rectangle can change a
            // pixel; a partial composite has no business walking the map.
            let clip = dst.clip();
            // B61e: the water's screen positions and row index are static (built
            // with the static layer), so a rectangle visits its own rows only.
            // B87: when the strokes of the last water tick are known, paint
            // those; they are what `water_overlay` yields, without redoing its
            // lookups for every damaged box.
            let cached = self.water_prims.len() == self.water_px.len() && self.water_haze == strong;
            // B171 r3: strokes only where the static layer shows bare ground, so a
            // tree, wall or bridge deck in front of the water is never streaked.
            let sd = self.static_layer.depth().unwrap_or(&[]);
            let fw = self.width();
            let masked = !sd.is_empty();
            let mut scratch = terrain::TilePrims::default();
            let mut draw = |i: usize| {
                let (x, y, xs, ys) = self.water_px[i];
                if cached {
                    for st in self.water_prims[i].iter() {
                        if st.bounds().intersect(&clip).is_empty() {
                            continue;
                        }
                        if masked {
                            st.paint_open(dst, sd, fw, crate::actors::static_key(x + y, false));
                        } else {
                            st.paint(dst);
                        }
                    }
                    return;
                }
                if strong > 0 && ys < haze_bottom {
                    return;
                }
                let row = self.water_row[i];
                if row + 48 < clip.y0
                    || row - 48 >= clip.y1
                    || xs + 48 < clip.x0
                    || xs - 48 >= clip.x1
                {
                    return;
                }
                if masked {
                    scratch.clear();
                    terrain::water_overlay_c(&mut scratch, &self.cam, &self.map, &self.water, x, y, self.water_coast.get(i).copied(), self.water_ground.get(i).copied());
                    for st in scratch.iter() {
                        st.paint_open(dst, sd, fw, crate::actors::static_key(x + y, false));
                    }
                    return;
                }
                terrain::water_overlay_c(dst, &self.cam, &self.map, &self.water, x, y, self.water_coast.get(i).copied(), self.water_ground.get(i).copied());
            };
            if self.water_bands.is_empty() {
                for i in 0..self.water_px.len() {
                    draw(i);
                }
            } else {
                self.water_bands
                    .for_each_x(clip, 48, 48, |i| self.water_px[i as usize].2, |i| draw(i as usize));
            }
            dst.set_clip(r);
        }
        lap.mark(6);
        // B73/D80: the nightlife — signs in their opening hours, crown lights,
        // aviation beacons. Drawn over the world and under the movers, from
        // descriptors (never a baked sprite per state).
        if !self.night.is_empty() {
            let look = crate::nightlife::Look {
                night: self.glow,
                hour: self.light.hour,
                t: self.sign_t(),
                wet: self.weather.wet,
                land: crate::nightlife::Land::of(self.map.biome),
            };
            crate::nightlife::draw(&self.night, dst, r, &look, self.static_layer.depth(), Some(self.static_layer.px()));
            dst.set_clip(r);
        }
        // B195 r2: the lights of the roofs in use (string lights, pool glow).
        if !self.roof_lit.is_empty() {
            self.draw_roof_lights(dst);
        }
        lap.mark(7);
        // B57/D72: the clouds' shadows. They move every frame, so they are a
        // multiply applied *after* the world is down — over ground, roads, roofs
        // and walls alike — rather than a second baked plane.
        // B84 r3: the sky takes no cloud shadow (the pass skips every pixel the
        // static layer has nothing on), so it is clipped to the land — over a
        // sky-band rectangle it was 20 ms of scanning 3 Mpx of sky, and a cloudy
        // frame names the whole band.
        if self.cloud_k > 0.002 && !self.clouds.is_empty() {
            dst.set_clip(r);
            self.clouds.draw_shadows(
                dst,
                r,
                &self.cam,
                &self.map,
                &self.light,
                &self.cloud_lut,
                &self.static_layer,
                Some((&self.sky, self.sky_prev.as_ref().filter(|p| self.tint_fade < 1.0 && (p.w, p.h) == (self.sky.w, self.sky.h)), self.tint_fade)),
                &self.far_shadow_top,
            );
        }
        lap.mark(8);
        // B41: traffic lights cycle, and the crews move along their street.
        if !self.street.lights.is_empty() || !self.street_crews.is_empty() {
            let phase = (self.started_at_secs() * 0.02).fract();
            let horizon_y = self.sky_h as f32;
            let clip = dst.clip();
            let mut saved: Vec<(usize, Color)> = Vec::new();
            for &(x, y) in self.street.lights.iter() {
                let (_, sy) = self.cam.project(x as f32, y as f32, 0);
                // B174: cull and occlude with the box the light really paints, at
                // the tile's ground height (it was projected at height 0 with a
                // 40 px margin: on raised ground, or with the product view's taller
                // post, a damaged rectangle dropped the head while a full frame
                // drew it).
                let lb = crate::street::traffic_light_box(&self.cam, &self.map, x, y);
                if sy < horizon_y || !lb.intersects(&clip) {
                    continue;
                }
                // B165 r2: a signal behind a building is hidden by it (it was
                // drawn over the roof): save the pixels it can touch, draw, then
                // put back every one a nearer painter key owns.
                let depth = self.static_layer.depth().unwrap_or(&[]);
                let key = crate::actors::actor_key(x, y);
                let area = lb.expanded(2).intersect(&clip);
                let w = dst.w;
                saved.clear();
                if !depth.is_empty() && !area.is_empty() {
                    for yy in area.y0..area.y1 {
                        for xx in area.x0..area.x1 {
                            let i = yy as usize * w + xx as usize;
                            if depth.get(i).is_some_and(|&d| d > key) {
                                saved.push((i, dst.at(i)));
                            }
                        }
                    }
                }
                crate::street::draw_traffic_light(dst, &self.cam, &self.map, x, y, phase, self.glow);
                for &(i, c) in &saved {
                    dst.set_at(i, c);
                }
            }
            for &(x, y, kind) in &self.street_crews {
                if self.cam.project(x as f32, y as f32, 0).1 < horizon_y {
                    continue;
                }
                crate::street::draw_crew(dst, &self.cam, &self.map, x, y, kind);
            }
        }
        // B49b: the wind farm's rotors, turning at the frame rate (the scene
        // damages only each rotor's own rectangle — `turbine_tick`).
        if !self.turbines.is_empty() {
            let t = self.started_at_secs();
            let depth = self.depth();
            let _ = depth;
            for &(x, y) in &self.turbines {
                if self.cam.project(x as f32, y as f32, 0).1 < self.sky_h as f32 {
                    continue;
                }
                crate::tech::draw_turbine_rotor(dst, &self.cam, &self.map, x, y, t);
            }
        }
        // B243: the theme's movers (sails, night glows, flyers), per frame,
        // through the depth plane.
        if let Some(live) = &self.theme_live {
            let t = self.sign_t();
            let depth = self.depth();
            for (i, &(x, y, level)) in live.look.mills.iter().enumerate() {
                let _ = i;
                let step = crate::theme::sail_step(t, x + y);
                crate::theme::draw_sails(dst, &self.cam, &self.map, x, y, level, step, depth, self.tint);
            }
            for h in &live.look.halos {
                crate::theme::draw_halo(dst, &self.cam, h, self.glow);
            }
            // Round 2: the kingdom's lantern-lit streets, a warm halo round
            // every lamp head.
            if live.look.theme.lamp_halos() && self.glow > 0.35 {
                let clip = dst.clip();
                for &(lx, ly) in self.street.lamps.iter() {
                    let h = crate::theme::Halo {
                        x: lx as f32 + 0.5,
                        y: ly as f32 + 0.5,
                        level: self.map.at(lx, ly).min_level(),
                        z: crate::street::lamp_h() as f32 + 4.0,
                        r: 54.0,
                        c: palette::rgb(0xff, 0xb4, 0x5a),
                        k: 0.48,
                    };
                    if crate::theme::halo_rect(&self.cam, &h).intersects(&clip) {
                        let key = crate::actors::actor_key(lx, ly) + 2;
                        crate::theme::draw_halo_behind(dst, &self.cam, &h, self.glow, Some((depth, key)));
                    }
                }
            }
            for b in &live.look.boards {
                crate::theme::draw_board(dst, &self.cam, depth, b, t, self.glow);
            }
            for h in &live.look.holos {
                crate::theme::draw_holo(dst, &self.cam, depth, h, t, self.glow);
            }
            let ts = (t * crate::theme::SIGN_STEPS).floor() / crate::theme::SIGN_STEPS;
            for g in &live.look.glows {
                crate::theme::draw_glows(dst, &self.cam, g, ts, self.glow);
            }
            // Stage 4: the brass city's clocks and the smoke over the
            // gasworks and the fire barrels.
            let clip = dst.clip();
            for c in &live.look.clocks {
                if crate::theme::clock_rect(&self.cam, c).intersects(&clip) {
                    crate::theme::draw_clock(dst, &self.cam, depth, c, self.light.hour, t);
                }
            }
            for pf in &live.look.puffs {
                if crate::theme::puff_rect(&self.cam, pf).intersects(&clip) {
                    crate::theme::draw_puffs(dst, &self.cam, depth, pf, ts, self.tint);
                }
            }
            // Stage 4: only the flyers this rectangle touches (an airship is
            // ~20k pixels; drawing every one into each of ~26 repaint
            // rectangles cost the brass city ~11 ms a frame).
            for f in crate::theme::all_flyers(&live.look, &live.lanes, t) {
                if crate::theme::flyer_rect(&self.cam, &self.map, &f).intersects(&clip) {
                    crate::theme::draw_flyer(dst, &self.cam, &self.map, &f, depth, self.tint, self.glow);
                }
            }
            // Only the actors this rectangle touches (a frame repaints many
            // small rectangles; the giant is 24k pixels).
            let clip = dst.clip();
            for a in &live.actors {
                if crate::theme::actor_rect(&self.cam, &self.map, a).intersects(&clip) {
                    crate::theme::draw_actor(dst, &self.cam, &self.map, a, depth, self.tint, &live.giant);
                }
            }
        }
        // B49b: the technology crews stand on the road and the pavement, and are
        // hidden by whatever is in front of them (the van never lands on a roof).
        if !self.tech_crews.is_empty() {
            let depth = self.depth();
            let horizon_y = self.sky_h as f32;
            for &(x, y, kind) in &self.tech_crews {
                if self.cam.project(x as f32, y as f32, 0).1 < horizon_y {
                    continue;
                }
                let key = crate::actors::actor_key(x, y);
                crate::tech::draw_crew(dst, &self.cam, &self.map, x, y, kind, depth, key);
            }
        }
        // B49: the delivery drones, per frame, with their shadows.
        if !self.drones.is_empty() {
            let t = self.started_at_secs();
            for &(dx, dy) in &self.drones {
                crate::tech::draw_drone(dst, &self.cam, &self.map, dx, dy, 0.0, t + dx);
            }
        }
        // B39: the settlement — logs on the ground, the camp, the party, and
        // the trees coming down (B40).
        for &(x, y, kind) in &self.logs {
            crate::holiday::log_pile(dst, &self.cam, &self.map, x, y, kind);
        }
        for &(x, y, frac, dir, size, variant) in &self.falling {
            crate::holiday::falling_tree(dst, &self.cam, &self.map, x, y, frac, dir, size, variant);
        }
        if let Some((fx, fy, tents, fire)) = &self.camp {
            let t = self.started_at_secs();
            // B41b: no fire once its ground belongs to the village.
            let fire = fire.unwrap_or((i32::MIN / 2, i32::MIN / 2));
            if !tents.is_empty() || fire.0 != i32::MIN / 2 {
                crate::holiday::camp(dst, &self.cam, &self.map, *fx, *fy, tents, fire, self.glow, t);
            }
        }
        for &(x, y, kind, phase) in &self.settlers {
            crate::holiday::settler(dst, &self.cam, &self.map, x, y, kind, phase);
        }
        // B62: parade floats and the gameday lot, under the people.
        lap.mark(9);
        self.draw_spec_under(dst, r);
        lap.mark(15);
        // B60: every mover's own shadow, before the movers are drawn on top.
        self.draw_moving_shadows(dst);
        lap.mark(16);
        self.draw_actors(dst);
        lap.mark(17);
        if !self.traffic.is_empty() {
            self.traffic_sprites.draw(
                dst,
                &self.cam,
                &self.actor_map,
                &self.traffic,
                &self.traffic_bands,
                self.depth(),
                self.glow,
                self.depth_mode,
                &self.city_key,
                self.weather.roof_cover(),
                self.weather.depth_px(),
            );
        }
        lap.mark(18);
        if !self.parked.is_empty() {
            self.traffic_sprites.draw(
                dst,
                &self.cam,
                &self.actor_map,
                &self.parked,
                &self.parked_bands,
                self.depth(),
                self.glow,
                self.depth_mode,
                &self.city_key,
                self.weather.roof_cover(),
                self.weather.depth_px(),
            );
        }
        lap.mark(19);
        for &(x, y, f) in &self.walkers {
            let level = self.map.surface_level_at(x, y);
            let (fx, fy) = self.cam.project(x, y, self.level_px(level as u8));
            let (sx, sy) = (fx as i32, fy as i32);
            let c = pal::WALKER;
            dst.put(sx, sy - 2, c);
            dst.put(sx, sy - 1, c);
            if f == 0 {
                dst.put(sx, sy, c);
            } else {
                dst.put(sx - 1, sy, c);
            }
        }
        // B43: people belong on the land. Clipped to the land band, so a figure
        // on the far edge can never stand in the sky (D64/B42).
        dst.set_clip(r.intersect(&self.land_clip()));
        // B43: the timber and bricks at every site, under the crews.
        if !self.sites.is_empty() {
            self.people_sprites.draw_sites(
                dst,
                &self.cam,
                &self.actor_map,
                &self.sites,
                self.depth(),
                self.depth_mode,
            );
        }
        // B43c: cranes, the digger, trucks and the site cabin, depth-tested so
        // a building in front of a rig hides it.
        if !self.rigs.is_empty() {
            let clip = dst.clip();
            let (clock, work) = (self.rig_t(), self.rig_work);
            let depth = self.static_layer.depth().unwrap_or(&[]);
            for rig in &self.rigs {
                if !rig.bounds.intersects(&clip) {
                    continue;
                }
                let mut pen = crate::rigs::Pen {
                    fb: dst,
                    depth,
                    key: rig.key,
                    tint: self.tint,
                    glow: self.glow,
                };
                rig.draw(&mut pen, &self.cam, clock, work);
            }
        }
        // B150 stage 2: the emergency scenes — the cordon, the crews, the
        // trolley — over the traffic (they stand where the cars have stopped)
        // and under the residents.
        if !self.em.is_empty() {
            crate::emergency::draw(
                dst,
                &self.cam,
                &self.actor_map,
                &self.em,
                self.depth(),
                self.tint,
                self.glow,
            );
        }
        lap.mark(20);
        // B43/D65: the residents — builders, farmers, commuters, the park.
        if !self.people.is_empty() {
            self.people_sprites.draw(
                dst,
                &self.cam,
                &self.actor_map,
                &self.people,
                &self.people_px,
                &self.people_bands,
                self.depth(),
                self.depth_mode,
                self.holiday_t,
                &self.city_key,
                self.spec.extra_from,
            );
        }
        lap.mark(21);
        dst.set_clip(r);
        // B31: trains, trams, boats and planes, above the traffic. B58d: the
        // ground ones are clipped to the land band (the city clips everything it
        // draws there), so nothing rolls up over the sky; the sky overflight is
        // drawn with the whole frame, because the band is where it belongs.
        if !self.movers.is_empty() {
            let land = self.land_clip();
            dst.set_clip(r.intersect(&land));
            // B91: boats fade into the distance haze the way the water does.
            let haze = if self.mover_haze.is_empty() { None } else { Some(self.mover_haze.as_slice()) };
            lap.mark(22);
            // B126 r2: the aircraft are lit by this frame's sun and weather.
            self.mover_sprites.set_air_env(crate::aircraft_model::AirEnv {
                light: self.light,
                cloud: self.weather.cloud,
                temp_c: self.weather.temp_c,
                rain: self.weather.rain,
                wet: self.weather.wet,
                fog: self.weather.fog,
                glow: self.glow,
                ground_top: self.sky_h as f32,
            });
            self.mover_sprites.draw(
                dst,
                &self.cam,
                &self.actor_map,
                &self.movers,
                &self.mover_bands,
                self.mover_pad,
                self.depth(),
                false,
                haze,
                &|i| self.behind_px(i),
            );
            dst.set_clip(r);
            self.mover_sprites.draw(
                dst,
                &self.cam,
                &self.actor_map,
                &self.movers,
                &self.mover_bands,
                self.mover_pad,
                self.depth(),
                true,
                None,
                &|_| TRANSPARENT,
            );
        }
        lap.mark(23);
        // B124: the police helicopter, above the roofs, and its light.
        if let Some(b) = &self.copter {
            if crate::copter::rect(&self.cam, b).intersects(&r) {
                dst.set_clip(r);
                crate::copter::light(dst, &self.cam, b, self.depth());
                crate::copter::draw(dst, &self.cam, b, self.glow);
            }
        }
        // (B62: the parade is part of the spectacle layer now: floats under the
        // people, the band and the kerb crowd as people.)
        // B62: spectacle over the world (Bills win fireworks are in there).
        self.draw_spec_over(dst, r);
        // B52: fires, smoke, posters, cats and the rest of the civic layer.
        self.draw_civic_over(dst, r);
        if self.holiday.holiday == crate::holiday::Holiday::BillsWin {
            // drawn by draw_spec_over
        } else if self.holiday.holiday.is_night_fireworks() && self.glow > 0.45 && self.spec.events.fireworks.is_none() {
            // B36: fireworks over the city on New Year's Eve and the 4th of July.
            // B212: not when the calendar's real show is on (it replaces this
            // one; B36's water smear below the 30% line would veil the land and
            // the real show over it).
            crate::holiday::fireworks(
                dst,
                self.width(),
                self.height(),
                self.holiday_t,
                self.seed,
                &self.holiday,
            );
        }
        // B50: smoke, fire, creatures and ships over the world.
        if self.ending.is_some() {
            if let Some(ctx) = self.ending_ctx() {
                dst.set_clip(r);
                if r.intersects(&self.ending_wbb) {
                    crate::ending::draw_world(dst, &ctx);
                }
            }
        }
        // B251 stage 3: a wildfire over the world.
        if let Some(fx) = self.wildfire.as_ref() {
            let ctx = self.wildfire_ctx(fx, self.ending_clock.unwrap_or_else(|| self.started_at_secs()));
            dst.set_clip(r);
            crate::wildfire::draw(dst, &ctx);
        }
        lap.mark(11);
        // B57/D72: the weather. The band's deck first — only where the static
        // layer is empty, so a spire still stands in front of it — then the low
        // field drifting over the land and the buildings, semi-transparent.
        if !self.clouds.is_empty() {
            dst.set_clip(r);
            // B57b: the weather is *only* in the sky band — the camera is below
            // the clouds, so nothing is painted over the land. What the city
            // feels is the shade (`draw_cloud_shadows` above).
            self.clouds.draw_band_over(dst, &self.cloud_ink, Some(self.static_layer.px()));
        }
        lap.mark(12);
        dst.reset_clip();
        // B62: the lightning bolt, in front of the clouds.
        if self.spec.bolt_on() {
            dst.set_clip(r);
            self.draw_bolt(dst);
            dst.reset_clip();
        }
        // Rain covers the whole frame, so a rainy frame is always a full one.
        if let Some(rr) = &self.rain {
            rr.draw(dst);
        }
        lap.mark(13);
        // B61b: the weather's washes and cloud shadows belong to the scene, not
        // to a per-frame pass over the finished frame. `r` clips both, so a
        // damaged rectangle costs a damaged rectangle.
        // B207 r3: the flash lights the surfaces first; the rain's mist and
        // the overcast dimming then lie over the lit city as they do over the
        // dark one (lit after them, the veil itself was lifted and the whole
        // city went milky).
        if !self.flash_cols.is_empty() {
            let tf = Instant::now();
            self.draw_flash_light(dst, r);
            if std::env::var("CITYLIVE_FLASH_TRACE").is_ok() {
                eprintln!("flash pass {}x{} {:.2} ms", r.x1 - r.x0, r.y1 - r.y0, tf.elapsed().as_secs_f64() * 1000.0);
            }
        }
        if self.ambient.is_active() {
            self.ambient.apply(dst, r);
        }
        lap.mark(14);
    }

    /// B207 stage 2 / r3: a lightning flash lights the city as a brief
    /// blue-white light from the sky. Roofs, ground and canopies face the sky
    /// and take the most, the walls facing the strike a rim of it, the walls
    /// facing away and the ground in the flash's shadow almost none, so the
    /// city stays solid and the shadows jump out for the frames it lasts.
    /// A lit surface brightens by a share of its own colour, pulled a little
    /// towards the flash's cold white; a lit pane, a lamp or a sign (the
    /// static layer's emissive tag) is left as it is. Above the land line the
    /// band (the far hills and the cloud deck) is lifted towards the flash's
    /// colour: the clouds lit from inside.
    ///
    /// (r2 lifted every pixel towards its daylight colour and then drained it
    /// to grey, after the rain's mist veil: walls, roofs, windows and the air
    /// all came out one pale grey, and the city read as see-through.)
    fn draw_flash_light(&self, dst: &mut Framebuffer, r: Rect) {
        // B320: a composite worker holds a window onto some rows (a band), whose rows end at
        // `bounds()`; the flash lights only the rows this buffer really holds.
        let r = r
            .intersect(&dst.bounds())
            .intersect(&Rect::from_size(dst.w.min(self.flash_cols.len()), dst.h));
        let w = dst.w;
        let n = w * dst.h;
        let plane: &[u8] = match &self.flash_plane {
            Some((side, _, p)) if *side == self.flash_side && p.len() == n => p,
            _ => return,
        };
        if r.is_empty() {
            return;
        }
        let land = self.sky_h.min(dst.h);
        const TR: u32 = 214;
        const TG: u32 = 224;
        const TB: u32 = 250;
        const BLEND: usize = 48;
        let cols = &self.flash_cols;
        // B320: the window's slice plus the whole-frame number of its first pixel.
        let (px, base) = dst.band_mut();
        // A lit surface: its own colour lifted, leaning to the flash's white.
        #[inline(always)]
        fn lift(c: Color, g: &FlashCol, cls: usize) -> [u32; 3] {
            let (cr, cg, cb) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
            let l = (cr * 77 + cg * 150 + cb * 29) >> 8;
            let (mc, ml, a) = (g.mc[cls], &g.ml[cls], &g.add[cls]);
            [
                (cr + ((cr * mc + l * ml[0]) >> 8) + a[0]).min(255),
                (cg + ((cg * mc + l * ml[1]) >> 8) + a[1]).min(255),
                (cb + ((cb * mc + l * ml[2]) >> 8) + a[2]).min(255),
            ]
        }
        let (x0, x1) = (r.x0 as usize, r.x1 as usize);
        for y in r.y0 as usize..r.y1 as usize {
            let row = y * w;
            let slot = row - base; // this window's own row
            if y >= land {
                // The land: every pixel a surface (the hot loop).
                let (prow, crow) = (&mut px[slot + x0..slot + x1], &plane[row + x0..row + x1]);
                for (k, (p, &cls)) in prow.iter_mut().zip(crow).enumerate() {
                    if cls == FLASH_OWN {
                        continue; // a lit pane, a lamp, a sign: its own light
                    }
                    let c = *p;
                    let o = lift(c, &cols[x0 + k], cls as usize);
                    *p = (c & 0xFF00_0000) | (o[0] << 16) | (o[1] << 8) | o[2];
                }
                continue;
            }
            // The band: the cloud deck lit from inside, brightest high up and
            // about a third of that down at the land line (lifted there, the
            // belt trees standing in the band went pale and see-through). Only a
            // kit building standing into it is a surface for sure; the far
            // plain, the hazed ground under it and the belt trees drawn over it
            // grade from a surface at the line to the lit cloud deck `BLEND`
            // rows up, so no edge runs along the line.
            let vy = 256 - (170 * y / land.max(1)) as u32;
            let ws = (256 * (BLEND - (land - y).min(BLEND)) / BLEND) as u32;
            for x in x0..x1 {
                let i = row + x;
                let k = plane[i];
                if k == FLASH_OWN {
                    continue;
                }
                let g = &cols[x];
                let c = px[slot + x];
                let o = if k & FLASH_BUILT != 0 {
                    lift(c, g, (k & 3) as usize)
                } else {
                    let (cr, cg, cb) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
                    let kk = (g.sky * vy) >> 8;
                    let lerp = |v: u32, t: u32| if t > v { v + (((t - v) * kk) >> 8) } else { v };
                    let band = [lerp(cr, TR), lerp(cg, TG), lerp(cb, TB)];
                    if ws == 0 {
                        band
                    } else {
                        let s = lift(c, g, 0);
                        let mx = |a: u32, b: u32| (a * ws + b * (256 - ws)) >> 8;
                        [mx(s[0], band[0]), mx(s[1], band[1]), mx(s[2], band[2])]
                    }
                };
                px[slot + x] = (c & 0xFF00_0000) | (o[0] << 16) | (o[1] << 8) | o[2];
            }
        }
    }

    /// B207 r3: (re)build the class plane for the strike side now, once per
    /// side (a pass over the frame's pixels, ~10 ms at 7040x1440), and only
    /// when the face plane exists (until then a flash lights nothing: the
    /// storm's first seconds, while the masks bake).
    fn ensure_flash_plane(&mut self) {
        let side = self.flash_side;
        let n = self.static_layer.w * self.static_layer.h;
        let masked = side.is_some_and(|s| self.flash_masks[s].is_some());
        if matches!(&self.flash_plane, Some((s, m, p)) if *s == side && *m == masked && p.len() == n) {
            return;
        }
        let Some(faces) = self.flash_faces.as_deref().filter(|f| f.len() * 4 >= n) else {
            self.flash_plane = None;
            return;
        };
        let mask: &[u64] = side.and_then(|s| self.flash_masks[s].as_deref()).filter(|m| m.len() * 64 >= n).unwrap_or(&[]);
        let lit_face = side.map(|s| if s == 0 { crate::shadow::FACE_Y } else { crate::shadow::FACE_X });
        let mut tab = [0u8; 8];
        for (k, t) in tab.iter_mut().enumerate() {
            let (face, shadowed) = ((k & 3) as u8, k & 4 != 0);
            *t = match face {
                crate::shadow::FACE_X | crate::shadow::FACE_Y => match lit_face {
                    Some(lf) if lf != face => 2,
                    _ => 1,
                },
                _ if shadowed => 2,
                _ => 0,
            };
        }
        let stat = self.static_layer.px();
        let w = self.static_layer.w;
        let land = self.sky_h * w;
        let mut plane = match self.flash_plane.take() {
            Some((_, _, mut p)) if p.len() == n => {
                p.fill(0);
                p
            }
            _ => vec![0u8; n],
        };
        for (i, o) in plane.iter_mut().enumerate() {
            let sp = stat[i];
            if sp != TRANSPARENT && sp >> 24 == 0xFE {
                *o = FLASH_OWN;
                continue;
            }
            let f = ((faces[i >> 2] >> ((i & 3) * 2)) & 3) as usize;
            if i < land {
                *o = if sp != TRANSPARENT && palette::alpha(sp) == TAG_BUILT { FLASH_BUILT | tab[f] } else { FLASH_BAND };
                continue;
            }
            let s = if mask.is_empty() { 0 } else { ((mask[i >> 6] >> (i & 63)) & 1) as usize };
            *o = tab[f | s << 2];
        }
        self.flash_plane = Some((side, masked, plane));
    }

    /// B207 stage 2 / r3: the per-column light of the flash the scene is lit
    /// with now (the held level, see [`FlashHold`]).
    fn rebuild_flash_cols(&mut self) {
        let f = self.ambient.flash;
        if f <= 0.004 {
            if !self.flash_cols.is_empty() {
                self.flash_cols.clear();
                self.mark_full();
            }
            return;
        }
        let w = self.width();
        let kind = self.ambient.flash_kind;
        let xs = (self.ambient.flash_x % 1024) as f32 / 1024.0 * w as f32;
        // (gain on the flash level, spread across the frame, floor of the
        // falloff far from the strike, then the light a sky-facing surface, a
        // lit wall and a wall facing away take at full strength, and the band)
        // A ground stroke is bright and local with a side; a sheet is the whole
        // deck glowing, a light from straight above (both wall faces alike);
        // a flicker is in between.
        let (gain, spread, base, top, rim, away, sky) = match kind {
            1 => (2.4, 0.28, 0.32, 3.0, 1.3, 0.08, 1.00),
            0 => (2.4, 0.55, 0.45, 1.4, 0.62, 0.62, 1.00),
            _ => (2.0, 0.34, 0.38, 1.4, 0.62, 0.62, 0.85),
        };
        // The flash's own blue-white, added at full strength on a sky-facing
        // surface (the rest scale with their share), and the cold white the
        // lit share of a surface's brightness takes.
        let wc = [24.0f32, 27.0, 32.0];
        let wl = [0.78f32, 0.86, 1.0];
        let sw = (spread * w as f32).max(1.0);
        self.flash_cols.resize(w, FlashCol::default());
        for x in 0..w {
            let d = (x as f32 - xs) / sw;
            let fall = base + (1.0 - base) * (-d * d).exp();
            let lit = (gain * f * fall).min(1.0);
            let k = |s: f32| -> [u32; 3] { std::array::from_fn(|c| (lit * s / 2.2 * wc[c]) as u32) };
            let mc = |s: f32| (0.70 * lit * s * 256.0) as u32;
            let ml = |s: f32| -> [u32; 3] { std::array::from_fn(|c| (0.30 * lit * s * wl[c] * 256.0) as u32) };
            self.flash_cols[x] = FlashCol {
                mc: [mc(top), mc(rim), mc(away)],
                ml: [ml(top), ml(rim), ml(away)],
                add: [k(top), k(rim), k(away)],
                sky: (lit * sky * 256.0) as u32,
            };
        }
        if std::env::var("CITYLIVE_FLASH_TRACE").is_ok() {
            eprintln!("flash {f:.2} kind {kind} x {xs:.0} sky_h {} tint {:?} faces {} col {:?}", self.sky_h, self.tint, self.flash_faces.is_some(), self.flash_cols.get(xs as usize));
        }
        // Only a ground stroke throws hard shadows from one side.
        self.flash_side = (kind == 1).then_some(if xs < w as f32 * 0.5 { 0 } else { 1 });
        self.ensure_flash_plane();
        self.mark_full();
    }

    /// B207 stage 2: the flash-shadow mask for a strike on the left (0) or
    /// right (1) of the frame: the sun-shadow march for a low light from that
    /// side, kept as one bit per pixel; the first job of a storm also bakes the
    /// face plane (r3). Baked in slices of a few ms (like the sun's), so the
    /// storm's first minute never freezes a frame (one whole mask is ~0.75 s
    /// of work at 7040x1440).
    fn flash_job_begin(&mut self, side: usize) {
        if self.field_dirty {
            self.field.rebuild(&self.draw_map, &self.buildings, &self.city, &self.kit);
            stamp_landforms(&mut self.field, &self.landforms);
            self.field_dirty = false;
        }
        let (tx, ty) = if side == 0 { (-0.6f32, 1.4f32) } else { (1.4, -0.6) };
        let l = (tx * tx + ty * ty).sqrt();
        let caster = crate::light::Caster { alt: 22.0, toward: (tx / l, ty / l), strength: 1.0, moon: false };
        let n = self.static_layer.w * self.static_layer.h;
        self.flash_job = Some(FlashJob {
            side,
            faces: self.flash_faces.is_none().then(|| vec![0; n]),
            caster,
            mask: vec![0; self.field.w * self.field.h],
            ceil: crate::shadow::Ceil::new(&self.field),
            facet: 0,
            plane: vec![0; n],
            j: 0,
            y: self.static_row0().min(self.static_layer.h),
            spent_ms: 0.0,
        });
    }

    fn flash_job_work(&mut self, budget_ms: f64) {
        let Some(mut job) = self.flash_job.take() else { return };
        let n = self.static_layer.w * self.static_layer.h;
        if job.plane.len() != n || job.mask.len() != self.field.w * self.field.h || job.faces.as_ref().is_some_and(|f| f.len() != n) {
            return; // the layer changed under it: the next tick starts again
        }
        let t0 = Instant::now();
        let left = |t: &Instant| t.elapsed().as_secs_f64() * 1000.0 < budget_ms;
        while job.j < self.field.h && left(&t0) {
            let j1 = (job.j + 4).min(self.field.h);
            crate::shadow::bake_mask_rows(&self.field, &job.caster, &mut job.mask, job.j, j1);
            crate::shadow::bake_ceil_rows(&self.field, &job.caster, &mut job.ceil, job.j, j1);
            job.j = j1;
        }
        while job.j >= self.field.h && job.facet < self.field.roofs.len() && left(&t0) {
            let r1 = (job.facet + 64).min(self.field.roofs.len());
            crate::shadow::bake_facets(&self.field, &job.caster, &mut job.ceil, job.facet, r1);
            job.facet = r1;
        }
        while job.j >= self.field.h && job.facet >= self.field.roofs.len() && job.y < self.static_layer.h && left(&t0) {
            let y1 = (job.y + 8).min(self.static_layer.h);
            crate::shadow::bake_screen_rows(&self.static_layer, &self.cam, &self.field, &job.mask, &job.caster, &job.ceil, &mut job.plane, job.y, y1);
            if let Some(f) = job.faces.as_mut() {
                crate::shadow::bake_face_rows(&self.static_layer, &self.cam, &self.field, &job.ceil, f, job.y, y1);
            }
            job.y = y1;
        }
        job.spent_ms += t0.elapsed().as_secs_f64() * 1000.0;
        if job.j >= self.field.h && job.facet >= self.field.roofs.len() && job.y >= self.static_layer.h {
            let mut bits = vec![0u64; n.div_ceil(64)];
            for (i, &v) in job.plane.iter().enumerate() {
                if v > 90 {
                    bits[i >> 6] |= 1 << (i & 63);
                }
            }
            if let Some(f) = job.faces.take() {
                let mut packed = vec![0u8; n.div_ceil(4)];
                for (i, &v) in f.iter().enumerate() {
                    packed[i >> 2] |= (v & 3) << ((i & 3) * 2);
                }
                self.flash_faces = Some(packed);
            }
            if std::env::var("CITYLIVE_MOTION_TRACE").is_ok() || std::env::var("CITYLIVE_FLASH_TRACE").is_ok() {
                eprintln!("FLASH MASK side {} sliced, {:.1} ms total", job.side, job.spent_ms);
            }
            self.flash_masks[job.side] = Some(bits);
        } else {
            self.flash_job = Some(job);
        }
    }

    /// B207 stage 2: while a thunderstorm is on, bake the two flash masks a
    /// few ms per tick when nothing else is baking. Returns true while one is
    /// still to bake. The town changing drops them.
    fn flash_mask_tick(&mut self) -> bool {
        if self.weather.storm < 0.5 {
            self.flash_job = None;
            // (The class plane is 1 byte a pixel: not kept past the storm.)
            self.flash_plane = None;
            return false;
        }
        let key = (self.city.len() as u64) << 40 ^ (self.buildings.len() as u64) << 20 ^ self.kit.len() as u64 ^ (self.width() as u64) << 50;
        if key != self.flash_mask_key {
            self.flash_mask_key = key;
            self.flash_masks = [None, None];
            self.flash_faces = None;
            self.flash_plane = None;
            self.flash_job = None;
        }
        let pending = self.flash_masks.iter().any(|m| m.is_none());
        if !pending || self.rebuild_job.is_some() || self.shadow_job.is_some() {
            return pending;
        }
        if self.flash_job.is_none() {
            if let Some(side) = self.flash_masks.iter().position(|m| m.is_none()) {
                self.flash_job_begin(side);
            }
        }
        self.flash_job_work(3.0);
        self.flash_masks.iter().any(|m| m.is_none())
    }

    /// B207 r3: the tile of the tallest structure's lot (the one a ground
    /// stroke goes to), for the feed.
    pub fn tallest_tile(&self) -> Option<(i32, i32)> {
        let hu = crate::iso::height_unit();
        self.city
            .iter()
            .filter(|o| o.stage == crate::city::Stage::Finished && o.kit != 0)
            .filter_map(|o| self.kit.get(o.kit as usize - 1).map(|k| (o, k)))
            .max_by_key(|(o, k)| k.top as i32 + o.level as i32 * hu)
            .map(|(o, _)| (o.x + o.w / 2, o.y + o.h / 2))
    }

    /// B207 r3: the winter play drawn in the last frame, for the feed: how
    /// many snowmen stand and where one is, and the tile of a child sledging.
    pub fn winter_play(&self) -> (usize, Option<(i32, i32)>, Option<(i32, i32)>) {
        let tile = |f: &crate::people::Figure| (f.x.floor() as i32, f.y.floor() as i32);
        let snowmen: Vec<_> = self.winter_figs.iter().filter(|f| f.prop == crate::people::PROP_SNOWMAN).collect();
        let sled = self.winter_figs.iter().find(|f| f.prop == crate::people::PROP_SLEDGE).map(tile);
        (snowmen.len(), snowmen.get(snowmen.len() / 2).map(|f| tile(f)), sled)
    }

    /// B207 r3: lit relights spent on the flash now (0 when none is on).
    pub fn flash_relights(&self) -> u8 {
        self.flash_hold.relights
    }

    /// B207 r3: are the flash's shadow masks and face plane baked?
    pub fn flash_ready(&self) -> bool {
        self.flash_faces.is_some() && self.flash_masks.iter().all(|m| m.is_some())
    }

    /// B207 stage 2: where the tallest structure's roof is on screen: x as a
    /// fraction of the frame width and the roof's top row (a ground stroke
    /// goes to it now and then). The tallest is the kit building with the
    /// greatest true height (`KitSprite::top`) plus its ground level; the
    /// point is the top of its own sprite (the middle of its highest drawn
    /// row), so the stroke ends on the roof or spire, never on a nearer roof
    /// in front of its foot (stage 2 r1 walked the depth plane up from the
    /// lot's foot, which a nearer block hides).
    pub fn tallest_target(&self) -> Option<(f32, i32)> {
        let hu = crate::iso::height_unit();
        let (o, k) = self
            .city
            .iter()
            .filter(|o| o.stage == crate::city::Stage::Finished && o.kit != 0)
            .filter_map(|o| self.kit.get(o.kit as usize - 1).map(|k| (o, k)))
            .max_by_key(|(o, k)| k.top as i32 + o.level as i32 * hu)?;
        let (mut row, mut x0, mut x1) = (usize::MAX, usize::MAX, 0usize);
        for (n, c) in k.px.iter().enumerate() {
            if c == TRANSPARENT {
                continue;
            }
            let (x, y) = (n % k.w.max(1), n / k.w.max(1));
            if y < row {
                (row, x0, x1) = (y, x, x);
            } else if y == row {
                x1 = x1.max(x);
            } else {
                break;
            }
        }
        if row == usize::MAX {
            return None;
        }
        let base = o.level as i32 * hu;
        let (sx, sy) = self.cam.project(o.x as f32, o.y as f32, base);
        let x = sx as i32 - k.ox + ((x0 + x1) / 2) as i32;
        let y = sy as i32 - k.oy + row as i32;
        let w = self.width() as i32;
        if std::env::var("CITYLIVE_FLASH_TRACE").is_ok() {
            eprintln!("tallest: lot {},{} kit top {} sprite {}x{} row {} -> screen {x},{y}", o.x, o.y, k.top, k.w, k.h, row);
        }
        if x < 0 || x >= w || y < 0 || y >= self.height() as i32 {
            return None;
        }
        Some((x as f32 / w as f32, y))
    }
    fn ending_ctx(&self) -> Option<crate::ending::Ctx<'_>> {
        let fx = self.ending.as_ref()?;
        Some(crate::ending::Ctx {
            fx,
            cam: &self.cam,
            map: &self.map,
            tiles: &self.ending_tiles,
            marks: &self.ending_marks,
            drones: &self.ending_drones,
            depth: self.depth(),
            stat: self.static_layer.px(),
            tint: self.tint,
            glow: self.glow,
            t: self.ending_clock.unwrap_or_else(|| self.started_at_secs()),
            sky_h: self.sky_h as i32,
            w: self.width() as i32,
            h: self.height() as i32,
        })
    }

    /// B50: pin the ending's motion clock (a still, or a loop frame at a
    /// chosen time) instead of following the wall clock.
    pub fn set_ending_clock(&mut self, t: Option<f32>) {
        self.ending_clock = t;
    }

    /// B61b: replace the weather's static contribution (the washes). Returns
    /// true when the washes changed, which means every pixel moved: the caller
    /// composites once and then the sky costs nothing until the weather book
    /// ticks again (1 Hz at most).
    ///
    /// No allocation: the blob list and the per-row table are copied in place.
    pub fn set_ambient(&mut self, a: &crate::weather::Ambient, frame: Rect) -> bool {
        let changed = self.ambient.rows_height() != frame.y1.max(1) as usize;
        // B61d: the washes are compared at a 64th of full strength, not a
        // 512th. A live weather book wobbles by a few 512ths every frame while
        // rain is falling, and every wobble re-composited *the whole frame*
        // (30-45 ms at 7040x1440) — which is why a rainy rush hour was 60 % of a
        // core while the same city in clear weather was 25 %. A 64th is under
        // one percent on any pixel a wash tints, and the washes are a slow
        // gradient anyway (D71 forbids cutting animation, not quantising a
        // value nobody can see move).
        let q = |v: f32| (v.clamp(0.0, 1.0) * 64.0 + 0.5) as u32;
        let key_now = q(a.dim) | q(a.fog) << 8 | q(a.mist) << 16 | q(a.haze) << 24;
        let key_old = q(self.ambient.dim)
            | q(self.ambient.fog) << 8
            | q(self.ambient.mist) << 16
            | q(self.ambient.haze) << 24;
        // B207 r3: the scene is lit at the stroke peaks only (FlashHold).
        let held = self.flash_hold.follow(a.flash);
        let wash_changed = key_now != key_old
            || (held - self.ambient.flash).abs() > 1.0 / 64.0
            || q(a.near) != q(self.ambient.near)
            || (a.washes_active() || held > 0.004) != self.ambient.washes_active();
        let flash_moved = (held - self.ambient.flash).abs() > 1.0 / 256.0
            || (held > 0.004 && (a.flash_kind != self.ambient.flash_kind || a.flash_x != self.ambient.flash_x));
        self.ambient.copy_fields(a);
        self.ambient.flash = held;
        // Only a breath of the flat white wash (the lit rain in the air): the
        // per-pixel pass lights the city (r2 kept 15 %, a milky veil).
        self.ambient.flash_dim = 0.95;
        if flash_moved || (a.flash > 0.004) != !self.flash_cols.is_empty() {
            self.rebuild_flash_cols();
        }
        let air_moved = self.ambient.set_air(self.sky_h, self.tint);
        self.spec_flash(a.flash, a.flash_kind, a.flash_x);
        let wash_changed = wash_changed || (air_moved && a.washes_active());
        if wash_changed || changed {
            self.ambient.rebuild_rows(frame.y1.max(1) as usize);
            self.mark_full();
        }
        wash_changed || changed
    }

    /// The ambient the next composite will draw (for tests and the presenter).
    pub fn ambient(&self) -> &crate::weather::Ambient {
        &self.ambient
    }

    /// Seconds since the scene was made, for the smoke drift (B39),
    /// rotors (B49b), crews and traffic lights (B41, B175 #10).
    fn started_at_secs(&self) -> f32 {
        if self.holiday_t > 0.0 {
            self.holiday_t
        } else {
            (self.sign_clock % 65536.0) as f32
        }
    }

    /// Does the weather overlay have to be redrawn over the whole frame?
    pub fn rain_active(&self) -> bool {
        self.rain.is_some()
    }

    /// Level (0..=MAX_LEVEL) of the tallest terrain, for reporting.    /// Level (0..=MAX_LEVEL) of the tallest terrain, for reporting.
    pub fn max_level(&self) -> u8 {
        self.map
            .tiles
            .iter()
            .map(|t| t.max_level())
            .max()
            .unwrap_or(0)
    }

    /// Screen y of a diagonal's base line (used by tests and the handback).
    pub fn diagonal_y(&self, d: i32) -> i32 {
        self.cam.oy + d * 8
    }

    /// How water picks up the sky (B21 item 4). The colour is baked into the
    /// static layer, so a real change re-rasterises it — which happens on the
    /// palette cadence (about once a minute), not per frame.
    pub fn set_water_tint(&mut self, tint: crate::palette::Color) {
        let night_moved = self.water_baked_night != self.water.night_q;
        if self.water.tint != tint || night_moved {
            self.water_prims.clear();
            self.water.tint = tint;
            self.water_baked_night = self.water.night_q;
            // B261: a colour-only change of the baked water: with the wallpaper's sliced
            // passes on, spread the re-raster over frames like the weather and season
            // steps do (one synchronous pass was 1.1-1.7 s on the 7040x1440 frame).
            if self.async_shadow && !crate::b261_off("water") {
                self.request_static_rebuild();
                return;
            }
            self.rebuild_static();
            if night_moved {
                // B64: the baked tiles are the *source*; the tinted copy the
                // compositor reads must follow, or the water's new night
                // colour only shows at the next unrelated re-tint.
                self.retint_static();
                self.mark_full();
            }
        }
    }

    /// The villagers to draw on the next composite (D45).
    /// Replace the villagers. Walkers outside the framebuffer are dropped here
    /// (B26d): they cannot change a pixel, and keeping them made the wallpaper
    /// wake at 6 fps for figures nobody can see.
    pub fn set_walkers(&mut self, walkers: Vec<(f32, f32, u8)>) {
        let old: Vec<Rect> = self
            .walkers
            .iter()
            .map(|&(x, y, _)| self.screen_rect(x, y, 4))
            .collect();
        for r in old {
            self.mark_rect(r);
        }
        self.walkers = walkers
            .into_iter()
            .filter(|&(x, y, _)| self.is_visible(x.floor() as i32, y.floor() as i32))
            .collect();
        let old: Vec<Rect> = self
            .walkers
            .iter()
            .map(|&(x, y, _)| self.screen_rect(x, y, 4))
            .collect();
        for r in old {
            self.mark_rect(r);
        }
    }

    /// The villager list, for the caller to compare with the next one.
    pub fn walkers_snapshot(&self) -> Vec<(f32, f32, u8)> {
        self.walkers.clone()
    }

    /// Replace the residents' layer (B43/D65). Figures outside the frame are
    /// dropped — they cannot change a pixel — and both the old and the new
    /// positions are marked dirty, so a figure leaving a spot repaints it.
    ///
    /// D71: this runs once per display frame, so it allocates nothing, keeps
    /// the vector's capacity, and marks **only the figures that would change a
    /// pixel** — a standing crowd on a still frame costs the comparison and no
    /// composite work at all. Returns true when anything moved.
    /// B103: tell the people layer which tiles the street lamps light, so a
    /// figure under a lit lamp at night gets a warm rim. Rebuilt only when the
    /// light or the lamps change (a cheap key test otherwise).
    fn refresh_people_lamps(&mut self) {
        let on = self.glow > 0.35 && !self.street.lamps.is_empty();
        let key = (if on { (self.glow * 50.0) as u32 + 1 } else { 0 }, self.street.lamps.len());
        if key == self.people_lamp_key {
            return;
        }
        self.people_lamp_key = key;
        let (w, h) = (self.map.w as i32, self.map.h as i32);
        let mut lit = Vec::new();
        if on {
            lit = vec![0u8; (w * h) as usize];
            for &(x, y) in self.street.lamps.iter() {
                if self.civic.stat.is_dark(x, y) {
                    continue;
                }
                for dy in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let (tx, ty) = (x + dx, y + dy);
                        if tx < 0 || ty < 0 || tx >= w || ty >= h {
                            continue;
                        }
                        let v = if dx == 0 && dy == 0 { 2 } else { 1 };
                        let i = (ty * w + tx) as usize;
                        lit[i] = lit[i].max(v);
                    }
                }
            }
        }
        self.people_sprites.set_lamp_light(lit, w, self.glow);
    }

    /// B195: where a roof figure stands. The sim places it on its lot in deck
    /// fractions (`map::rooftop::deck_to_lot`); this maps that onto the deck
    /// the kit drew and projects it at the deck's height. The figure's tile is
    /// moved to the one just past the lot's front corner, so its painter key is
    /// one step in front of its own building (its roof never hides it) and
    /// behind anything standing on a nearer diagonal (a taller building in
    /// front still does). `None` when the roof has no deck (the lot is not
    /// drawn from the kit), so nobody floats over a roof that is not there.
    fn on_roof(&self, f: &crate::people::Figure) -> Option<((i32, i32), (f32, f32))> {
        let &i = self.roof_lots.get(&(f.x.floor() as i32, f.y.floor() as i32))?;
        let o = self.city.get(i as usize)?;
        if o.kit == 0 {
            return None;
        }
        let deck = self.kit.get(o.kit as usize - 1)?.deck?;
        let (u, v) = map::rooftop::lot_to_deck(f.x, f.y, o.x, o.y, o.w, o.h);
        let (dx, dy) = map::rooftop::on_deck(u, v, deck.x0, deck.y0, deck.x1, deck.y1);
        let base = o.level as i32 * crate::iso::height_unit();
        let extra = (f.lift - crate::people::ROOF_LIFT) as i32;
        let (sx, sy) = self.cam.project(o.x as f32 + dx, o.y as f32 + dy, base + deck.z.round() as i32 + extra);
        let front = ((o.x + o.w) as f32 + 0.5, (o.y + o.h - 1) as f32 + 0.5);
        Some(((sx as i32, sy as i32), front))
    }

    /// B195: where a point of a lot's roof deck is on the screen (`(x, y)` in
    /// the sim's deck-fraction terms on the lot), or `None` when that lot has
    /// no furnished deck. For the shot tools.
    pub fn roof_point(&self, x: f32, y: f32) -> Option<(i32, i32)> {
        let f = crate::people::Figure {
            x,
            y,
            pose: 0,
            tone: 0,
            child: false,
            prop: 0,
            dir: 0,
            open: false,
            lift: crate::people::ROOF_LIFT,
            frame: 0,
            gait: crate::people::Gait::NONE,
        };
        self.on_roof(&f).map(|(p, _)| p)
    }

    pub fn set_people(&mut self, people: &[crate::people::Figure], t: f32) -> bool {
        self.advance_rigs(t);
        self.refresh_people_lamps();
        let mut new = std::mem::take(&mut self.people_buf);
        let mut new_px = std::mem::take(&mut self.people_px_buf);
        new.clear();
        new_px.clear();
        // B62: the festival crowd, the band and the street performers are
        // people like any other: same sprites, same depth, same damage rules.
        let extra = std::mem::take(&mut self.spec.extra);
        let civic_figs = std::mem::take(&mut self.civic.dynamic.figures);
        // B207: the snow city's children on their sledges and the snowmen in
        // the gardens (derived from the map, the lots and the weather).
        let mut winter_figs = std::mem::take(&mut self.winter_figs);
        winter_figs.clear();
        if self.weather.depth_cm >= crate::winter::SNOWMAN_CM.min(crate::winter::SLEDGE_CM) - 2.0 {
            self.winter.refresh(&self.map, &self.city, &self.claims, &self.derived);
            self.winter.figures(
                t,
                self.weather.depth_cm,
                self.snow_age_h,
                self.light.hour,
                self.weather.snow,
                self.weather.slush,
                &mut winter_figs,
            );
            if std::env::var("CITYLIVE_WINTER_TRACE").is_ok() {
                eprintln!(
                    "winter: {} runs, {} snowman spots, {} figures (depth {:.1} cm, age {:.1} h, hour {:.1})",
                    self.winter.runs.len(),
                    self.winter.snowmen.len(),
                    winter_figs.len(),
                    self.weather.depth_cm,
                    self.snow_age_h,
                    self.light.hour
                );
            }
        }
        let mut regular = usize::MAX;
        let mut lit: Vec<u32> = Vec::new();
        let mut actors: Vec<crate::theme::Actor> = Vec::new();
        // B250 r2: the highest a figure's feet may stand: the land line (the
        // product view), or on a small screen the dissolved strip under it
        // (B197's floor for low lots).
        let feet_floor = if self.height().saturating_sub(self.sky_h) < 1000 {
            tree_floor(self.sky_h, self.height()) - 4
        } else {
            self.sky_h as i32 - 4
        };
        // B210: the wheels and the cycles want the sim seconds between frames.
        let dt = t - self.last_people_t;
        if dt.is_finite() && dt > 0.0 && dt < 120.0 {
            crate::gait::set_frame_dt(dt);
        }
        self.last_people_t = t;
        // B210/D182: people see each other coming and give way (side-step,
        // swing round, stop and wait at a crossing) before anything is drawn.
        let mut gw = std::mem::take(&mut self.give_buf);
        gw.clear();
        gw.extend_from_slice(people);
        self.give_report = if self.give_way { crate::giveway::give_way(&mut gw) } else { crate::giveway::Report::default() };
        let people: &[crate::people::Figure] = &gw;
        for (fi, f) in people.iter().chain(extra.iter()).chain(civic_figs.iter()).chain(winter_figs.iter()).enumerate() {
            if fi == people.len() {
                regular = new.len();
            }
            // B243 stage 3: a giant or cannon smoke goes to the theme pass.
            if crate::people::is_theme_actor(f) {
                actors.push(crate::theme::Actor::of(f));
                continue;
            }
            // B195 r2: not a person — the sim saying this roof's session is on
            // (its lights are painted with the roof, not as a figure).
            if f.lift >= crate::people::ROOF_LIFT && f.prop == crate::people::PROP_ROOF_LIGHTS {
                if let Some(&i) = self.roof_lots.get(&(f.x.floor() as i32, f.y.floor() as i32)) {
                    lit.push(i);
                }
                continue;
            }
            if f.lift < crate::people::ROOF_LIFT && !self.is_visible(f.x.floor() as i32, f.y.floor() as i32) {
                continue;
            }
            // B195: a resident on a roof stands on the deck the kit drew. Its
            // ground may be off the bottom of the frame while the roof is on
            // it, so it is culled by where it is drawn, not by its tile.
            if f.lift >= crate::people::ROOF_LIFT {
                let Some(((sx, sy), at)) = self.on_roof(f) else {
                    continue;
                };
                if sx < -16 || sy < -4 || sx >= self.width() as i32 + 16 || sy >= self.height() as i32 + 30 {
                    continue;
                }
                let frame = crate::people::walk_frame(f, t);
                new.push(crate::people::Figure { frame, x: at.0, y: at.1, ..*f });
                new_px.push((sx, sy));
                continue;
            }
            // One projection per figure per frame, kept for the composite.
            let z = self.actor_map.ground_px(f.x, f.y);
            // B250 r2: a figure (or a stall, a goal, a hoop) standing on ground
            // behind the land line stands on ground the horizon mask took away:
            // drawn, it would hang in the sky band. The static pass's own rule
            // for a lot rooted there (`behind_horizon`), at the figure's feet.
            if self.sky_h > 0 && (self.cam.project(f.x, f.y, z).1 as i32) < feet_floor {
                continue;
            }
            let (sx, sy) = self.cam.project(f.x, f.y, z + f.lift as i32 * 2);
            let mut frame = crate::people::walk_frame(f, t);
            if crate::people::kind_of(f) == crate::people::K_SIT {
                // B210: seated on what is there: a bench, a cafe chair, a
                // step, a wall or the grass, from the ground under the sitter.
                let (tx, ty) = (f.x.floor() as i32, f.y.floor() as i32);
                let ground = if self.actor_map.in_bounds(tx, ty) { self.actor_map.at(tx, ty).kind } else { map::Kind::Grass };
                let h = ((f.x * 16.0) as i32 as u32).wrapping_mul(0x9E37_79B1) ^ ((f.y * 16.0) as i32 as u32).wrapping_mul(0x85EB_CA6B);
                let seat = crate::people::Seat::for_ground(ground, f.open, f.child, h >> 7);
                frame |= (seat as u8) << crate::people::SEAT_SHIFT;
            }
            new.push(crate::people::Figure { frame, ..*f });
            new_px.push((sx as i32, sy as i32));
        }
        self.give_buf = gw;
        self.spec.extra = extra;
        self.civic.dynamic.figures = civic_figs;
        self.winter_figs = winter_figs;
        self.spec.extra_from = regular;
        // B247 (H250 r2 q1): the sim keeps a social roof's session lit all
        // day; its string lights and pool glow are painted only after dark (the
        // kit's `lights` come from a night bake, and a kit attached at night
        // kept them into the next noon). Same threshold as the bake's (0.3).
        if self.glow < ROOF_LIGHTS_GLOW {
            lit.clear();
        }
        if let Some(live) = self.theme_live.as_mut() {
            let frame = self.static_layer.bounds();
            for r in live.set_actors(&self.cam, &self.actor_map, actors) {
                let r = r.intersect(&frame);
                if !r.is_empty() {
                    self.pending.push(r);
                }
            }
        }
        let lights_changed = self.set_roof_lit(lit);
        // B75: put the list in painter order (top of the screen first), so the
        // band index and a plain walk of the list visit the figures in the same
        // order and an overlapping crowd composites identically either way.
        // Without this a packed square flickered between two composites.
        let mut sorted = std::mem::take(&mut self.people_sorted);
        sorted.clear();
        sorted.extend(
            new.iter()
                .copied()
                .zip(new_px.iter().copied())
                .map(|(f, (px, py))| (py, px, f)),
        );
        sorted.sort_unstable_by_key(|(py, px, _)| (*py, *px));
        new.clear();
        new_px.clear();
        for (py, px, f) in sorted.iter() {
            new.push(*f);
            new_px.push((*px, *py));
        }
        // B84 r2: damage **after** the sort, so index `i` of this frame is the
        // same rank as index `i` of the last one. Comparing before the sort
        // paired the painter order of the previous frame with the sim's own
        // order of this one — i.e. every figure with a different person — and
        // every figure's box became the distance between two strangers: 10.4 M
        // pixels of damage for 150 figures, 29 % of the frame, every frame.
        let mut changed = false;
        let mut moved = 0usize;
        for i in 0..new.len() {
            let f = new[i];
            let (px, py) = new_px[i];
            let old = self.people.get(i).copied();
            let old_px = self.people_px.get(i).copied();
            if matches!(old, Some(o) if o.same_pixel_quantised(&f, f.frame, old_px == Some((px, py)))) {
                continue;
            }
            changed = true;
            moved += 1;
            // One rectangle per figure: the old and the new position almost
            // always overlap, and one box is half the composite work of two.
            // B103: an 18 px figure, its hat, umbrella, dog or pram: the same box
            // the sprites in `people_art` draw inside.
            let r = Rect::new(px - 14, py - 25, px + 14, py + 5);
            // B195: a figure on a roof has no ground shadow to repaint.
            let roof = |f: &crate::people::Figure| f.lift >= crate::people::ROOF_LIFT;
            let r = if roof(&f) { r } else { self.with_figure_shadow(r, f.x, f.y, if f.child { 11.0 } else { 17.0 }) };
            if let Some(o) = old {
                let (ox, oy) = self.people_px.get(i).copied().unwrap_or((px, py));
                let ro = Rect::new(ox - 14, oy - 25, ox + 14, oy + 5);
                let ro = if roof(&o) { ro } else { self.with_figure_shadow(ro, o.x, o.y, if o.child { 11.0 } else { 17.0 }) };
                // B269: when somebody enters or leaves, every rank after theirs pairs two strangers;
                // one box around both was up to 27 Mpx of damage a frame. Two boxes cover the same figures.
                let u = r.union(&ro);
                if u.area() <= r.area() + ro.area() {
                    self.mark_rect(u);
                } else {
                    self.mark_rect(ro);
                    self.mark_rect(r);
                }
            } else {
                self.mark_rect(r);
            }
        }
        // Everything the old list had beyond the new one has left the screen.
        if self.people.len() > new.len() {
            for i in new.len()..self.people.len() {
                let o = self.people[i];
                let r = if o.lift >= crate::people::ROOF_LIFT {
                    // B195: where it was drawn (its tile is not where it stood).
                    let (ox, oy) = self.people_px.get(i).copied().unwrap_or((0, 0));
                    Rect::new(ox - 14, oy - 25, ox + 14, oy + 5)
                } else {
                    let r = self.screen_rect(o.x, o.y, 14);
                    self.with_figure_shadow(r, o.x, o.y, if o.child { 11.0 } else { 17.0 })
                };
                self.mark_rect(r);
                changed = true;
            }
        }
        self.people_moved = moved;
        self.people_sorted = sorted;
        self.people_buf = std::mem::replace(&mut self.people, new);
        self.people_px_buf = std::mem::replace(&mut self.people_px, new_px);
        // B61e: one index per frame, from the positions just computed.
        let h = self.height() as i32;
        self.people_bands
            .rebuild(h, self.people_px.iter().enumerate().map(|(i, p)| (p.1, i as u32)));
        let changed = changed || lights_changed;
        self.moving_changed |= changed;
        changed
    }

    /// B195 r2: switch the roofs' lights to this set (city object indices),
    /// damaging the roofs that went on or off. True when anything changed.
    fn set_roof_lit(&mut self, mut lit: Vec<u32>) -> bool {
        lit.sort_unstable();
        lit.dedup();
        if lit == self.roof_lit {
            return false;
        }
        let old = std::mem::take(&mut self.roof_lit);
        let mut marks = Vec::new();
        for &i in old.iter().filter(|i| lit.binary_search(i).is_err()) {
            marks.extend(self.roof_light_rect(i));
        }
        for &i in lit.iter().filter(|i| old.binary_search(i).is_err()) {
            marks.extend(self.roof_light_rect(i));
        }
        self.roof_lit = lit;
        for r in marks {
            self.mark_rect(r);
        }
        true
    }

    /// B195 r2: where a venue roof's switchable lights are drawn: the kit
    /// sprite, its screen origin and the painter key a roof figure has (one
    /// step in front of its own building, behind anything nearer).
    fn roof_lights_of(&self, i: u32) -> Option<(&KitSprite, i32, i32, u16)> {
        let o = self.city.get(i as usize)?;
        if o.kit == 0 {
            return None;
        }
        let k = self.kit.get(o.kit as usize - 1)?;
        if k.lights.is_empty() {
            return None;
        }
        let base = o.level as i32 * crate::iso::height_unit();
        let (sx, sy) = self.cam.project(o.x as f32, o.y as f32, base);
        let key = crate::actors::actor_key(o.x + o.w, o.y + o.h - 1);
        Some((k, sx as i32 - k.ox, sy as i32 - k.oy, key))
    }

    /// B195 r2: the screen box of a roof's lights (for the damage).
    fn roof_light_rect(&self, i: u32) -> Option<Rect> {
        let (k, ox, oy, _) = self.roof_lights_of(i)?;
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &(x, y, _) in &k.lights {
            x0 = x0.min(x as i32);
            y0 = y0.min(y as i32);
            x1 = x1.max(x as i32 + 1);
            y1 = y1.max(y as i32 + 1);
        }
        Some(Rect::new(ox + x0, oy + y0, ox + x1, oy + y1))
    }

    /// B195 r2: the venue roofs lit right now (city object indices; tools).
    pub fn roof_lit(&self) -> &[u32] {
        &self.roof_lit
    }

    /// B195 r2: paint the lights of the roofs in use: string lights, the warm
    /// pool of their light on the deck, the pool's glow, the stair door. Each
    /// pixel is hidden by anything nearer in the static layer (a taller
    /// building in front), like the traffic lights.
    fn draw_roof_lights(&self, dst: &mut Framebuffer) {
        let clip = dst.clip().intersect(&dst.bounds());
        if clip.is_empty() {
            return;
        }
        let depth = self.static_layer.depth();
        let w = dst.w;
        for &i in &self.roof_lit {
            let Some((k, ox, oy, key)) = self.roof_lights_of(i) else { continue };
            if !self.roof_light_rect(i).is_some_and(|r| r.intersects(&clip)) {
                continue;
            }
            for &(x, y, c) in &k.lights {
                let (sx, sy) = (ox + x as i32, oy + y as i32);
                if sx < clip.x0 || sx >= clip.x1 || sy < clip.y0 || sy >= clip.y1 {
                    continue;
                }
                let j = sy as usize * w + sx as usize;
                if depth.is_some_and(|d| d.get(j).is_some_and(|&d| d > key)) {
                    continue;
                }
                dst.set_at(j, (c & 0x00FF_FFFF) | (dst.at(j) & 0xFF00_0000));
            }
        }
    }


    /// B43c: advance the work clock and mark the rigs whose pixels changed.
    /// The clock only runs while the crews are in (the people's own working
    /// hours), so an idle site at night marks nothing at all.
    fn advance_rigs(&mut self, t: f32) {
        if self.rigs.is_empty() {
            self.rig_last_t = t;
            return;
        }
        let hour = (t / 3600.0).rem_euclid(24.0);
        let weekday = (((t as f64 / 86400.0) + 3.0).floor().rem_euclid(7.0)) as i32;
        let work = crate::rigs::site_hours(hour, weekday);
        let dt = if self.rig_last_t.is_nan() { 0.0 } else { (t - self.rig_last_t).clamp(0.0, 0.25) };
        self.rig_last_t = t;
        if work {
            self.rig_clock += dt as f64;
        }
        let work_changed = work != self.rig_work;
        self.rig_work = work;
        let clock = self.rig_t();
        let cam = self.cam;
        let shadow = self.light.actor();
        let mut marks: Vec<Rect> = Vec::new();
        for r in self.rigs.iter_mut() {
            let sig = r.signature(clock, work);
            let sig = if work_changed && matches!(r.kind, crate::rigs::Kind::Mixer | crate::rigs::Kind::Truck) {
                sig ^ 0x5555
            } else {
                sig
            };
            if sig != r.sig {
                let now = r.bbox(&cam, clock, shadow.as_ref());
                marks.push(now.union(&r.last));
                r.last = now;
                r.sig = sig;
            }
        }
        for m in marks {
            self.mark_rect(m);
        }
    }

    /// The rigs' work clock as they read it, wrapped like `sign_t` (B93: an f32
    /// that only grew stopped resolving a frame step after weeks of work hours).
    fn rig_t(&self) -> f32 {
        (self.rig_clock % 65536.0) as f32
    }

    /// Number of rigs on the map (for the reports).
    pub fn rig_count(&self) -> usize {
        self.rigs.len()
    }

    /// The materials standing at the construction sites (B43). Few and stable,
    /// so this marks only the squares that changed.
    pub fn set_sites(&mut self, sites: Vec<(f32, f32, u8)>) {
        if sites == self.sites {
            return;
        }
        let old: Vec<Rect> = self.sites.iter().map(|&(x, y, _)| self.screen_rect(x, y, 8)).collect();
        for r in old {
            self.mark_rect(r);
        }
        let new: Vec<Rect> = sites.iter().map(|&(x, y, _)| self.screen_rect(x, y, 8)).collect();
        for r in new {
            self.mark_rect(r);
        }
        self.sites = sites;
    }

    /// The residents' list, for the caller to compare with the next one.
    pub fn people_snapshot(&self) -> &[crate::people::Figure] {
        &self.people
    }

    /// On-screen figures (after culling), for the callers' idle checks.
    pub fn people_count(&self) -> usize {
        self.people.len()
    }

    /// The screen position of every drawn figure (B75: the frame's own report).
    pub fn people_px(&self) -> &[(i32, i32)] {
        &self.people_px
    }

    /// How many villagers would be drawn (0 means the tick can be skipped).
    pub fn walker_count(&self) -> usize {
        self.walkers.len()
    }

    /// Is there anything for the 6 fps water tick to change? (B26c: asking this
    /// every idle wake by scanning the item list cost ~0.9 % of a core on the owner's
    /// desktop, so the count is kept up to date instead.)
    pub fn water_live(&self) -> bool {
        self.water.anim && (self.water.brightness >= 0.08 || self.water.glint >= 0.05) && self.water_count > 0
    }

    /// Set the weather the ground and the overlays are drawn with. Returns true
    /// when it changed enough to re-rasterise the static layer.
    /// B207: hours since the snow stopped falling on the pack that lies now.
    pub fn set_snow_age(&mut self, hours: f32) {
        self.snow_age_h = hours.max(0.0);
    }

    pub fn set_weather(&mut self, wx: terrain::WeatherLook) -> bool {
        // B89: what the weather does to the sea. The cloud cover is baked (its
        // bucket re-rasterises below); roughness and rain only move strokes,
        // which the water tick diffs.
        let q = |v: f32, n: f32| (v.clamp(0.0, 1.0) * n).round() / n;
        self.water.cloud = q(wx.cloud, 10.0);
        self.water.rain = q(wx.rain, 4.0);
        self.water.chop = q(0.22 + wx.wind_kmh / 70.0 + 0.45 * wx.storm.clamp(0.0, 1.0) + 0.10 * wx.rain.clamp(0.0, 1.0), 8.0);
        // B205: the glitter path's width from the real wind (Cox & Munk).
        self.water.glint_w = (crate::light::glitter_width(wx.wind_kmh) * 8.0).round() / 8.0;
        self.sync_water_glint();
        let b = wx.buckets();
        let changed = b != self.weather_baked;
        let murk = |w: &terrain::WeatherLook| {
            (w.fog.clamp(0.0, 1.0) + 0.6 * w.rain.clamp(0.0, 1.0) + 0.5 * w.dust.clamp(0.0, 1.0))
                .clamp(0.0, 1.0)
        };
        let murk_changed = (murk(&wx) - murk(&self.weather)).abs() > 0.01;
        crate::snow::set_tone(wx.lying());
        crate::snow::set_icicles(wx.glaze);
        self.weather = wx;
        // B153a round 2: the figures hear the weather too — the pack they wade
        // in and the cold that breathes.
        self.people_sprites.set_weather_note(wx.cold(), wx.depth_px());
        if changed {
            self.weather_baked = b;
            // B109d: the aerial veil follows the weather (shadows fade with it).
            self.haze_prof = self.haze_profile();
            self.haze_gen += 1;
            // B76: wet roads and lying snow are *baked* into the static ground
            // (`weatherise`), so a visible step has to re-rasterise it. Until
            // B76 this only marked a full composite, which is why snow cover
            // never reached the screen outside an ending.
            self.request_static_rebuild();
        } else if murk_changed {
            self.haze_prof = self.haze_profile();
            self.haze_gen += 1;
            self.regrade_current_sky();
            self.retint_soft();
            self.mark_full();
        }
        changed
    }

    pub fn weather(&self) -> terrain::WeatherLook {
        self.weather
    }

    /// B28: hand the scene the season. Returns true when it changed enough to
    /// re-rasterise the static layer (a few times a day at most).
    pub fn set_season(&mut self, season: terrain::SeasonLook) -> bool {
        let b = season.buckets();
        let changed = b != self.season_baked;
        self.season = season;
        // B69: what the gusts shake loose: turning leaves in autumn, petals in
        // spring.
        {
            let col = |c: [u8; 3]| palette::rgb(c[0], c[1], c[2]);
            let shed = if season.autumn > 0.25 { season.autumn * (1.0 - 0.7 * season.bareness) } else { 0.0 };
            let petals = if season.blossom > 0.2 { season.blossom * 0.8 } else { 0.0 };
            if petals > shed {
                self.trees.set_leaf_look(
                    [palette::rgb(0xf6, 0xd2, 0xe0), palette::rgb(0xf2, 0xb8, 0xcc), palette::rgb(0xfa, 0xe4, 0xec)],
                    petals,
                );
            } else {
                self.trees.set_leaf_look([col(season.turn[0]), col(season.turn[1]), col(season.turn[2])], shed);
            }
        }
        // B76: winter clothes. The people are sprites, not the static layer, so
        // this costs nothing to switch (no rebuild).
        let winter = season.bareness > 0.55 || season.grass_dry > 0.55;
        self.people_sprites.set_winter(winter);
        if changed {
            self.season_baked = b;
            // The trees, grass and fields are baked into the static layer, so a
            // season change re-rasterises it (B28: at most a few times a day).
            self.request_static_rebuild();
        }
        changed
    }

    pub fn season(&self) -> terrain::SeasonLook {
        self.season
    }

    /// Dress the city for a holiday (B36). A change re-rasterises the static
    /// layer once (a holiday lasts a day, so that is cheap).
    pub fn set_holiday(&mut self, look: crate::holiday::HolidayLook) -> bool {
        // B76: the lights go up house by house through December, so the share
        // is compared in tenths — ten rebuilds over the season, not one a day.
        let lights = |v: f32| (v * 10.0).round() as i32;
        let same = self.holiday.holiday == look.holiday
            && self.holiday.bulbs == look.bulbs
            && self.holiday.garland == look.garland
            && lights(self.holiday.lights) == lights(look.lights);
        if same {
            return false;
        }
        self.holiday = look;
        self.request_static_rebuild();
        true
    }

    /// B242: the prices the gas station boards show (the real figures for the
    /// user's place). The boards are static-layer art, so a *new* sign asks for
    /// one rebuild, exactly as the holiday lights do; the same sign is left
    /// installed for every other scene in this process.
    pub fn set_fuel_sign(&mut self, sign: fuelprice::Sign) -> bool {
        if fuelprice::set_current(sign) {
            self.request_static_rebuild();
            return true;
        }
        false
    }

    /// The plaza gets its market stalls when the caller says it is a market day.
    pub fn set_market(&mut self, on: bool) -> bool {
        if self.market == on {
            return false;
        }
        self.market = on;
        self.request_static_rebuild();
        true
    }

    /// Run a parade along the main avenue (B36): `progress` 0..1 is how far the
    /// head of the procession has gone.
    pub fn set_parade(&mut self, progress: Option<f32>) -> bool {
        let changed = match (self.parade, progress) {
            (None, None) => false,
            (Some(a), Some(b)) => (a - b).abs() > 0.004,
            _ => true,
        };
        if !changed {
            return false;
        }
        // The floats move, so the band of the avenue they crossed is damaged.
        let old = self.parade;
        self.parade = progress;
        for p in [old, progress].into_iter().flatten() {
            for r in self.parade_rects(p) {
                self.mark_rect(r);
            }
        }
        true
    }

    /// The screen rectangles the procession covers at `progress`.
    fn parade_rects(&self, progress: f32) -> Vec<Rect> {
        let line = &self.fixtures.tram_line;
        if line.len() < 2 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let floats = 6;
        for i in 0..floats {
            let t = (progress - i as f32 * 0.02).rem_euclid(1.0);
            let idx = ((t * line.len() as f32) as usize).min(line.len() - 1);
            let (x, y) = line[idx];
            let z = self.actor_map.ground_px(x as f32, y as f32);
            let (sx, sy) = self.cam.project(x as f32, y as f32, z);
            out.push(Rect::new(sx as i32 - 22, sy as i32 - 24, sx as i32 + 22, sy as i32 + 10));
        }
        out
    }

    /// B251 stage 3: the wildfire as the sim describes it this frame (`None`
    /// when nothing burns). Everything in it moves, so every call damages the
    /// boxes it touched last frame and the ones it touches now. Returns true
    /// when the frame must be composited.
    pub fn set_wildfire(&mut self, fx: Option<crate::wildfire::Fx>) -> bool {
        if fx.is_none() && self.wildfire.is_none() {
            return false;
        }
        self.wildfire = fx;
        let new = match self.wildfire.as_ref() {
            Some(fx) => {
                let ctx = self.wildfire_ctx(fx, 0.0);
                crate::wildfire::damage_rects(&ctx)
            }
            None => Vec::new(),
        };
        let old = std::mem::take(&mut self.wildfire_rects);
        if !self.full_pending {
            let full = Rect::from_size(self.width(), self.height());
            // Last frame's boxes and this frame's mostly overlap: count the
            // merged area, not the sum.
            let both = merge_rects(old.iter().chain(new.iter()).copied().collect(), 0);
            let area: i64 = both.iter().map(|r| r.area() as i64).sum();
            if area >= full.area() as i64 / 2 {
                self.full_pending = true;
                self.pending.clear();
            } else {
                self.pending.extend(both);
            }
        }
        self.wildfire_rects = new;
        true
    }

    /// What the wildfire layer draws with.
    fn wildfire_ctx<'a>(&'a self, fx: &'a crate::wildfire::Fx, t: f32) -> crate::wildfire::Ctx<'a> {
        let sky = self.sky();
        let sky_c = if sky.w > 0 && sky.h > 0 {
            let y = ((self.sky_h as f32 * 0.8) as usize).min(sky.h - 1);
            sky.px()[y * sky.w + sky.w / 2]
        } else {
            crate::palette::rgb(0x20, 0x24, 0x30)
        };
        crate::wildfire::Ctx {
            fx,
            cam: &self.cam,
            map: &self.map,
            depth: self.depth(),
            tint: self.tint,
            glow: self.glow,
            t,
            w: self.width() as i32,
            h: self.height() as i32,
            stat: self.static_px(),
            sky: sky_c,
            wet: self.weather.wet,
            light: self.wildfire_light,
        }
    }

    /// The ambient multiply the frame is lit with (B13): layers drawn over the
    /// composite (the wildlife) take the same light.
    pub fn ambient_tint(&self) -> [f32; 3] {
        self.tint
    }

    /// D211: turn the fire's light off (a before/after frame) or on.
    pub fn set_wildfire_light(&mut self, on: bool) {
        self.wildfire_light = on;
    }

    /// Is a wildfire on screen (the frame animates)?
    pub fn wildfire_on(&self) -> bool {
        self.wildfire.is_some()
    }

    /// B50: the world's ending, as the sim describes it right now (`None`
    /// while the world simply lives). Returns true when the picture changed
    /// enough that the frame must be composited again.
    pub fn set_ending(&mut self, fx: Option<crate::ending::Fx>) -> bool {
        let key = fx.as_ref().map(|f| f.key()).unwrap_or(0);
        let was_none = self.ending.is_none();
        let now_none = fx.is_none();
        let slow = fx.as_ref().map(|f| (f.secs * 2.0) as u64 + 1).unwrap_or(0);
        let fires = !self.ending_marks.is_empty();
        self.ending = fx;
        if let Some(f) = self.ending.as_mut() {
            f.fires = fires;
        }
        // The slow things changed (or the ending began or ended): one full
        // composite, with the sky re-baked.
        if key != self.ending_key || was_none != now_none {
            self.ending_key = key;
            self.ending_slow = slow;
            if self.sky.h > 0 {
                self.bake_ending_sky();
                self.resample_haze();
            }
            self.ending_rects.clear();
            self.refresh_ending_bounds(true);
            // What changed is the sky band, the haze under it and the ground
            // overlays: recomposite those in slices over the next few frames
            // (a full-frame composite at 7040 wide is a visible hitch).
            self.ending_slices.clear();
            let w = self.width() as i32;
            let top = (self.sky_h as f32 + self.haze_depth()) as i32;
            let mut regions = vec![Rect::new(0, 0, w, top.min(self.height() as i32))];
            if !self.ending_gbb.is_empty() {
                regions.push(self.ending_gbb);
            }
            let full = Rect::from_size(self.width(), self.height());
            for r in regions {
                let r = r.intersect(&full);
                let mut y = r.y0;
                while y < r.y1 {
                    let y1 = (y + 300).min(r.y1);
                    self.ending_slices.push(Rect::new(r.x0, y, r.x1, y1));
                    y = y1;
                }
            }
            self.ending_slices.reverse();
            if was_none != now_none {
                self.ending_slices.clear();
                self.full_pending = true;
                self.pending.clear();
            } else if let Some(sl) = self.ending_slices.pop() {
                self.pending.push(sl);
            }
            return true;
        }
        // The next slice of a re-bake, if one is still being spread out.
        let mut popped = false;
        if let Some(sl) = self.ending_slices.pop() {
            self.pending.push(sl);
            popped = true;
        }
        // Everything else that moves is damage: where it was and where it is.
        let animated = self.ending.as_ref().map(|f| f.animated()).unwrap_or(false);
        if !animated {
            return popped;
        }
        let tick = slow != self.ending_slow;
        self.ending_slow = slow;
        let new = match self.ending_ctx() {
            Some(ctx) => crate::ending::damage_rects(&ctx, tick),
            None => Vec::new(),
        };
        let old = std::mem::take(&mut self.ending_rects);
        let full = Rect::from_size(self.width(), self.height());
        if !self.full_pending {
            for r in old.iter().chain(new.iter()) {
                if r.area() >= full.area() / 2 {
                    self.full_pending = true;
                    self.pending.clear();
                    break;
                }
            }
            if !self.full_pending {
                for r in old.iter().chain(new.iter()) {
                    self.pending.push(*r);
                }
            }
        }
        self.ending_rects = new;
        self.refresh_ending_bounds(false);
        true
    }

    /// B50: where the ending's layers can draw (see `ending::ground_bounds`).
    fn refresh_ending_bounds(&mut self, ground: bool) {
        let (g, w) = match self.ending_ctx() {
            Some(ctx) => (
                if ground { Some(crate::ending::ground_bounds(&ctx)) } else { None },
                crate::ending::world_bounds(&ctx, &self.ending_rects),
            ),
            None => (Some(Rect::EMPTY), Rect::EMPTY),
        };
        if let Some(g) = g {
            self.ending_gbb = g;
        }
        self.ending_wbb = w;
    }

    /// B50: is a re-bake still being spread over frames?
    pub fn ending_busy(&self) -> bool {
        !self.ending_slices.is_empty()
    }

    /// B50: is an ending on, and does it move every frame?
    pub fn ending_animated(&self) -> bool {
        self.ending.as_ref().map(|f| f.animated()).unwrap_or(false)
    }

    /// B50: is an ending on?
    pub fn ending_on(&self) -> bool {
        self.ending.is_some()
    }

    /// B50: the overlay tiles (lava, ice, traces, foam).
    pub fn set_ending_tiles(&mut self, tiles: Vec<(i32, i32, f32)>) {
        self.ending_tiles = tiles;
        self.full_pending = true;
        self.refresh_ending_bounds(true);
    }

    /// B50: lots that burn or smoulder, as `(x, y, code, z px)`.
    pub fn set_ending_marks(&mut self, marks: Vec<(f32, f32, u8, f32)>) -> bool {
        if self.ending_marks != marks {
            self.ending_marks = marks;
            self.refresh_ending_bounds(false);
            return true;
        }
        false
    }

    /// B50: converted residents, drawn as drones.
    pub fn set_ending_drones(&mut self, drones: Vec<(f32, f32)>) {
        self.ending_drones = drones;
    }

    /// B50: the morph. The viewer's copy of the map learns that the next land
    /// is coming in (`neighbour`), which tiles have turned, and their water.
    pub fn sync_morph(&mut self, neighbour: Option<map::Biome>, flipped: &[(i32, i32)], classes: &[(i32, i32, u8)]) {
        if let Some(n) = neighbour {
            self.map.begin_morph(n);
        }
        for &(x, y) in flipped {
            self.map.morph_tile(x, y);
        }
        let w = self.map.w;
        for &(x, y, c) in classes {
            if self.map.in_bounds(x, y) {
                self.map.water_class[(y * w + x) as usize] = c;
            }
        }
    }

    /// B39: the settlers walking in, the camp, and the logs they have cut.
    pub fn set_settlers(&mut self, party: Vec<(f32, f32, u8, f32)>) -> bool {
        let changed = party.len() != self.settlers.len()
            || party.iter().zip(self.settlers.iter()).any(|(a, b)| {
                (a.0 - b.0).abs() > 0.02 || (a.1 - b.1).abs() > 0.02 || a.2 != b.2
            });
        if !changed {
            return false;
        }
        self.settlers = party;
        true
    }

    /// B41: hand over the installed street furniture. Only the tiles that
    /// changed are redrawn (a crew installs one tile at a time).
    pub fn set_street(&mut self, look: &crate::street::StreetLook) {
        let mut paint = std::collections::BTreeMap::new();
        for &(x, y, s) in &look.paint {
            paint.insert((x, y), s);
        }
        let mut lamps = std::collections::BTreeSet::new();
        for &(x, y) in &look.lamps {
            lamps.insert((x, y));
        }
        let mut signs = std::collections::BTreeMap::new();
        for &(x, y, k) in &look.signs {
            signs.insert((x, y), k);
        }
        let mut lights = std::collections::BTreeSet::new();
        for &(x, y) in &look.lights {
            lights.insert((x, y));
        }
        let mut dirty: Vec<(i32, i32)> = Vec::new();
        for &(x, y) in paint.keys() {
            if self.street.paint.get(&(x, y)) != paint.get(&(x, y)) {
                dirty.push((x, y));
            }
        }
        for &(x, y) in self.street.paint.keys() {
            if !paint.contains_key(&(x, y)) {
                dirty.push((x, y));
            }
        }
        for &(x, y) in lamps.iter() {
            if !self.street.lamps.contains(&(x, y)) {
                dirty.push((x, y));
            }
        }
        for &(x, y) in self.street.lamps.iter() {
            if !lamps.contains(&(x, y)) {
                dirty.push((x, y));
            }
        }
        for &(x, y) in signs.keys() {
            if self.street.signs.get(&(x, y)) != signs.get(&(x, y)) {
                dirty.push((x, y));
            }
        }
        for &(x, y) in self.street.signs.keys() {
            if !signs.contains_key(&(x, y)) {
                dirty.push((x, y));
            }
        }
        for &(x, y) in lights.iter() {
            if !self.street.lights.contains(&(x, y)) {
                dirty.push((x, y));
            }
        }
        let mut removed_lights = Vec::new();
        for &(x, y) in self.street.lights.iter() {
            if !lights.contains(&(x, y)) {
                dirty.push((x, y));
                removed_lights.push(crate::street::traffic_light_box(&self.cam, &self.map, x, y));
            }
        }
        self.street.paint = paint;
        self.street.lamps = lamps;
        self.refresh_people_lamps();
        // B61e: the lamps' row index follows the furniture.
        self.rebuild_place_index();
        self.street.signs = signs;
        self.street.lights = lights;
        self.traffic_light_phase = u8::MAX;
        for r in removed_lights {
            self.mark_rect(r);
        }
        if std::env::var("CITYLIVE_TRACE_STREET").is_ok() {
            let (lo, hi) = dirty.iter().fold(((i32::MAX, i32::MAX), (0, 0)), |(a, b), &(x, y)| {
                ((a.0.min(x), a.1.min(y)), (b.0.max(x), b.1.max(y)))
            });
            eprintln!(
                "set_street: painted {} lamps {} signs {} lights {} | dirty tiles {} bounds {lo:?}..{hi:?}",
                self.street.paint.len(),
                self.street.lamps.len(),
                self.street.signs.len(),
                self.street.lights.len(),
                dirty.len()
            );
        }
        for (x, y) in dirty.into_iter() {
            self.dirty_tile(x, y);
        }
        self.flush_soon();
    }

    /// B123 stage 2: the hydrants come with the water mains, in the town era
    /// (`sim::Sim::has_hydrants`). Redraws the lamp tiles that carry one when
    /// it changes.
    pub fn set_hydrants(&mut self, on: bool) {
        if self.street.no_hydrants == !on {
            return;
        }
        self.street.no_hydrants = !on;
        let tiles: Vec<(i32, i32)> = self.street.lamps.iter().copied().filter(|&(x, y)| map::posts::hydrant(x, y)).collect();
        for (x, y) in tiles {
            self.dirty_tile(x, y);
        }
        self.flush_dirty();
    }

    /// B49: hand over what the technology crews have installed. Only the tiles
    /// that changed are redrawn (a crew installs one tile at a time), and a
    /// rooftop's panels dirty the whole lot, not just its anchor tile.
    pub fn set_tech(&mut self, look: &crate::tech::TechLook) {
        let mut next = crate::tech::TechKey::from_look(look);
        // B243 round 2: a kingdom's streets are lit by lanterns, whatever head
        // the crews fitted.
        if self.theme().is_horse_age() {
            next.lamp_base = 0;
            for l in next.lamps.values_mut() {
                *l = 0;
            }
            // No wires, masts, panels or chargers in a castle town.
            next.poles.clear();
            next.towers.clear();
            next.cells.clear();
            next.solar.clear();
            next.farm.clear();
            next.chargers.clear();
        }
        let bits = |k: &crate::tech::TechKey| {
            let mut m: std::collections::BTreeMap<(i32, i32), u32> =
                std::collections::BTreeMap::new();
            for (&(x, y), &l) in &k.lamps {
                *m.entry((x, y)).or_insert(0) |= (l as u32 + 1) & 0b11;
            }
            for &(x, y) in &k.poles {
                *m.entry((x, y)).or_insert(0) |= 1 << 2;
            }
            for &(x, y) in &k.buried {
                *m.entry((x, y)).or_insert(0) |= 1 << 3;
            }
            for &(x, y) in &k.towers {
                *m.entry((x, y)).or_insert(0) |= 1 << 4;
            }
            for &(x, y) in &k.cells {
                *m.entry((x, y)).or_insert(0) |= 1 << 5;
            }
            for &(x, y) in &k.farm {
                *m.entry((x, y)).or_insert(0) |= 1 << 6;
            }
            for &(x, y) in &k.turbines {
                *m.entry((x, y)).or_insert(0) |= 1 << 7;
            }
            for &(x, y) in &k.chargers {
                *m.entry((x, y)).or_insert(0) |= 1 << 8;
            }
            for (&(x, y), &s) in &k.solar {
                *m.entry((x, y)).or_insert(0) |= 1 << (9 + (s as u32 & 0b11));
            }
            m
        };
        let base_changed = next.lamp_base != self.tech.lamp_base;
        let old = bits(&self.tech);
        let new = bits(&next);
        let mut dirty: Vec<(i32, i32)> = Vec::new();
        for (k, v) in &new {
            if old.get(k) != Some(v) {
                dirty.push(*k);
            }
        }
        for k in old.keys() {
            if !new.contains_key(k) {
                dirty.push(*k);
            }
        }
        self.tech = next;
        // The world's lamp baseline moved (a new head the town fits now): every
        // lamp without an entry of its own has changed.
        if base_changed {
            dirty.extend(self.street.lamps.iter().copied());
        }
        if dirty.is_empty() {
            return;
        }
        for (x, y) in dirty {
            // A rooftop's panels reach above the tile: dirty the whole lot.
            let lot = self
                .city
                .iter()
                .find(|o| o.x == x && o.y == y)
                .map(|o| (o.x, o.y, o.w, o.h, o.level));
            match lot {
                Some((lx, ly, lw, lh, lv)) => {
                    self.dirty_lot(lx, ly, lw, lh, lv);
                }
                None => {
                    self.dirty_tile(x, y);
                }
            }
        }
        self.flush_soon();
    }

    /// B49b: the wind farm's turbine tiles (the masts are in the static layer;
    /// the rotors are drawn per frame and damaged per frame).
    pub fn set_turbines(&mut self, tiles: Vec<(i32, i32)>) {
        if tiles == self.turbines {
            return;
        }
        // Dirty the swap both ways: a turbine that has just gone up, and one
        // that has gone.
        let marks: Vec<(i32, i32)> = self.turbines.iter().chain(tiles.iter()).copied().collect();
        for (x, y) in marks {
            let r = crate::tech::rotor_rect(&self.cam, &self.map, x, y)
                .union(&self.tile_rect_at(x, y, self.map.at(x, y).max_level()));
            if !r.is_empty() {
                self.dirty.push(r);
            }
            self.dirty_tile(x, y);
        }
        self.turbines = tiles;
    }

    /// B250 r2: the lots the static pass draws (none rooted behind the
    /// horizon, [`behind_horizon`]). The nightlife plan is built from these, so
    /// a back-row tower the frame does not show hangs no crown lights, beacon or
    /// signs in the sky.
    fn drawn_city(&self) -> Vec<CityObj> {
        let (land_y, frame_h) = (self.sky_h as i32, self.height());
        self.city.iter().copied().filter(|o| !behind_horizon(&self.cam, o, land_y, frame_h)).collect()
    }

    /// B73r2: the sim's town facts (D80's gate: population and era, like the
    /// tower cap). Cheap — rebuilding the plan is ~0.5 ms and only happens when
    /// the numbers actually move.
    pub fn set_town_stats(&mut self, population: u32, era: u8) {
        let stats = crate::nightlife::TownStats { population, era };
        if stats == self.town_stats {
            return;
        }
        self.town_stats = stats;
        if self.city.is_empty() {
            return;
        }
        let land = crate::nightlife::Land::of(self.map.biome);
        self.night = crate::nightlife::build_in(
            &self.drawn_city(),
            &self.kit,
            &self.cam,
            land,
            self.width() as i32,
            self.height() as i32,
            stats,
            Some(&self.map),
        );
        self.sign_slot = -1;
        self.mark_full();
    }

    pub fn town_stats(&self) -> crate::nightlife::TownStats {
        self.town_stats
    }

    /// B175 #10: damage the signal box for every traffic light whenever the phase
    /// flips, so colour changes do not wait for another object to repaint them.
    pub fn traffic_light_tick(&mut self) -> bool {
        if self.street.lights.is_empty() {
            return false;
        }
        let phase = (self.started_at_secs() * 0.02).fract();
        let bin = crate::street::traffic_light_phase_bin(phase);
        if self.traffic_light_phase == u8::MAX {
            self.traffic_light_phase = bin;
            return false;
        }
        if bin != self.traffic_light_phase {
            self.traffic_light_phase = bin;
            let boxes: Vec<Rect> = self
                .street
                .lights
                .iter()
                .map(|&(x, y)| crate::street::traffic_light_box(&self.cam, &self.map, x, y))
                .collect();
            for r in boxes {
                self.mark_rect(r);
            }
            return true;
        }
        false
    }

    /// B73/D80: advance the nightlife's own clock and damage the animated panels
    /// (chasers, screens, slow crown cycles, bad tubes) a few times a second,
    /// plus the neon quarter's steam, which moves every frame.
    ///
    /// Only the panels whose picture actually changed on this slot are marked, so
    /// a night city costs a handful of small boxes — never a full frame. By day
    /// (`glow` low) nothing animates and nothing is marked.
    pub fn sign_tick(&mut self, dt: f32) -> bool {
        // B93: the clock is kept in f64 and handed out wrapped (`sign_t`): as an
        // f32 that only ever grew, it stopped resolving a frame step after about
        // twelve days and every sign froze.
        self.sign_clock += dt.max(0.0) as f64;
        let traffic_changed = self.traffic_light_tick();
        let slot = (self.sign_t() * crate::nightlife::ANIM_HZ) as i64;
        let new_slot = slot != self.sign_slot;
        self.sign_slot = slot;
        if self.night.is_empty() && !self.night.steam_live() {
            return traffic_changed;
        }
        if self.glow < 0.18 {
            return traffic_changed;
        }
        let frame = self.static_layer.bounds();
        let mut raw = std::mem::take(&mut self.sign_rects);
        raw.clear();
        if new_slot {
            // The panels that changed, and the steam's puffs: one damage pass,
            // a few times a second, so the puffs step with the signage's own
            // cadence rather than repainting the quarter every frame (D71's
            // budget is a few small boxes a frame, and a soft puff at 6 Hz reads
            // the same as the chaser bulbs do).
            self.night.animated_rects(frame, slot, &mut raw);
            if self.night.steam_live() && std::env::var("CITYLIVE_NO_STEAM").is_err() {
                self.night.steam_rects(frame, &mut raw);
            }
        }
        if raw.is_empty() {
            self.sign_rects = raw;
            return traffic_changed;
        }
        // Merge only what touches: a marquee and the screen next to it are one
        // repaint, but two panels a street apart stay two boxes (the coalesce
        // pass in `take_pending` widens each to its 64x60 cell anyway, and a
        // chain of them would repaint half the block).
        let merged = merge_rects(raw, 6);
        for r in &merged {
            self.mark_rect(*r);
        }
        self.sign_rects = merged;
        true
    }

    /// Pin the nightlife clock (still renders: a frame strip over ~10 s is the
    /// same city six times with the chasers and screens at different moments).
    pub fn set_sign_clock(&mut self, t: f32) {
        self.sign_clock = t.max(0.0) as f64;
        self.sign_slot = -1;
    }

    /// The nightlife clock as the signs read it: seconds, wrapped every 65536 s
    /// (a whole number of 1/ANIM_HZ slots, and an even number, so the slot lanes
    /// agree across the wrap) to keep the f32 fine-grained.
    pub fn sign_t(&self) -> f32 {
        (self.sign_clock % 65536.0) as f32
    }

    pub fn sign_clock(&self) -> f32 {
        self.sign_t()
    }

    /// The nightlife plan (tests, handback counts).
    pub fn nightlife(&self) -> &crate::nightlife::Plan {
        &self.night
    }

    /// Time the nightlife layer alone over a whole frame, `reps` times. Returns
    /// (fastest, mean) in ms — the fastest is the honest number on a shared box.
    pub fn sign_layer_ms(&self, dst: &mut Framebuffer, reps: usize) -> (f64, f64) {
        if self.night.is_empty() {
            return (0.0, 0.0);
        }
        let look = crate::nightlife::Look {
            night: self.glow,
            hour: self.light.hour,
            t: self.sign_t(),
            wet: self.weather.wet,
            land: crate::nightlife::Land::of(self.map.biome),
        };
        let clip = Rect::from_size(dst.w, dst.h);
        let mut best = f64::MAX;
        let mut sum = 0.0;
        for _ in 0..reps.max(1) {
            let t = std::time::Instant::now();
            crate::nightlife::draw(&self.night, dst, clip, &look, self.static_layer.depth(), Some(self.static_layer.px()));
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            best = best.min(ms);
            sum += ms;
        }
        (best, sum / reps.max(1) as f64)
    }

    /// B243: a themed world's look (the grade and the motion). Call after the
    /// city is set (the megacity's sky lanes run over the town) and before the
    /// light; a realistic look clears it.
    pub fn set_theme(&mut self, look: crate::theme::ThemeLook) {
        if self.theme_live.as_ref().is_some_and(|l| l.look == look) {
            return;
        }
        // A realistic world stays exactly as it was.
        if self.theme_live.is_none() && !look.theme.is_themed() {
            return;
        }
        if let Some(old) = self.theme_live.take() {
            for r in old.last.into_iter().chain(old.last_fly) {
                self.pending.push(r);
            }
        }
        // Round 2: the traffic and the people wear the theme too.
        self.traffic_sprites.set_theme(look.theme);
        self.people_sprites.set_theme(look.theme);
        // Stage 4: and the bus line is a horse coach.
        self.mover_sprites.set_horse_buses(look.theme.is_horse_age());
        // A kingdom's lamps are lanterns (redraw every lamp tile).
        if look.theme.is_horse_age() {
            let t = &mut self.tech;
            let mut tiles: Vec<(i32, i32)> = Vec::new();
            if t.lamp_base != 0 || t.lamps.values().any(|l| *l != 0) {
                t.lamp_base = 0;
                for l in t.lamps.values_mut() {
                    *l = 0;
                }
                tiles.extend(self.street.lamps.iter().copied());
            }
            for set in [&mut t.poles, &mut t.towers, &mut t.cells, &mut t.farm, &mut t.chargers] {
                tiles.extend(set.iter().copied());
                set.clear();
            }
            tiles.extend(t.solar.keys().copied());
            t.solar.clear();
            if !tiles.is_empty() {
                for (x, y) in tiles {
                    self.dirty_tile(x, y);
                }
                self.flush_dirty();
            }
        }
        self.theme_live = if look.theme.is_themed() {
            let cam = self.cam;
            let mut live = crate::theme::Live::new(look, &self.map, &self.city, self.seed);
            for (i, &(x, y, level)) in live.look.mills.iter().enumerate() {
                let _ = i;
                self.pending.push(crate::theme::sail_rect(&cam, &self.map, x, y, level));
            }
            live.last.clear();
            Some(live)
        } else {
            None
        };
        // Re-grade the light the caller last gave (or un-grade it).
        let ls = LightState { ambient: self.raw_ambient, ..self.light };
        self.set_light_state(ls);
    }

    /// B243: is this ground point on screen, below the land line and at
    /// least `margin` px inside the frame's sides and bottom? (Where a set
    /// piece may stand: the map is a diamond larger than the frame.)
    pub fn ground_visible(&self, x: f32, y: f32, level: u8, margin: i32) -> bool {
        let (sx, sy) = self.cam.project(x, y, self.level_px(level));
        let (sx, sy) = (sx as i32, sy as i32);
        sx >= margin
            && sx < self.width() as i32 - margin
            && sy >= self.sky_h as i32 + margin / 2
            && sy < self.static_layer.bounds().y1 - margin
    }

    /// B243: the world's theme (`Theme::None` when realistic).
    pub fn theme(&self) -> map::Theme {
        self.theme_live.as_ref().map_or(map::Theme::None, |l| l.look.theme)
    }

    /// B243: the sky lanes (tests, the handback's counts).
    pub fn theme_lanes(&self) -> usize {
        self.theme_live.as_ref().map_or(0, |l| l.lanes.len())
    }

    fn graded(&mut self, mut ls: LightState) -> LightState {
        self.raw_ambient = ls.ambient;
        if let Some(l) = &self.theme_live {
            ls.ambient = crate::theme::grade(l.look.theme, ls.ambient, ls.glow);
        }
        ls
    }

    /// B243: mark the theme's movers' rectangles for repaint (old and new
    /// places), like [`Self::turbine_tick`]. Nothing when the world is
    /// realistic, so the idle cost stays zero.
    pub fn theme_tick(&mut self) {
        let Some(live) = self.theme_live.as_mut() else {
            return;
        };
        let t = (self.sign_clock % 65536.0) as f32;
        let rects = live.tick(&self.cam, &self.map, t, self.glow);
        let frame = self.static_layer.bounds();
        let land = self.land_clip();
        let _ = land;
        for r in rects {
            let r = r.intersect(&frame);
            if !r.is_empty() {
                self.pending.push(r);
            }
        }
    }

    /// B49b/D71: mark every visible rotor's own rectangle for repaint, so the
    /// blades turn smoothly without repainting the frame. Nothing is marked when
    /// there is no turbine in the picture, which is what keeps the idle cost at
    /// zero (the animation is never cut, only scoped — D71).
    pub fn turbine_tick(&mut self) {
        if self.turbines.is_empty() {
            return;
        }
        let frame = self.static_layer.bounds();
        let land = self.land_clip();
        for &(x, y) in &self.turbines {
            let r = crate::tech::rotor_rect(&self.cam, &self.map, x, y)
                .intersect(&frame)
                .intersect(&land);
            if !r.is_empty() && r.intersects(&land) {
                // B61d: the rotor is drawn into the *frame*, not the static
                // layer (which only holds the mast), so this is frame damage and
                // not a static-layer repaint. Queueing it as a dirty *tile* made
                // every flush re-rasterise the buildings around every rotor —
                // four rotors, 2 ms a frame, forever.
                self.pending.push(r);
            }
        }
    }

    /// B49b: the technology crews at work (van, ladder, worker), drawn per frame
    /// through the depth plane so a building in front hides them.
    /// B247 (H250 r2 q3): the highest screen row a thing standing on the
    /// ground may stand at: the land line on the product view, or on a short
    /// screen the dissolved strip under it (B197's floor). The people's rule
    /// (`set_people`), shared by every per-frame layer that stands on the
    /// ground: traffic, parked cars, crews, the emergency scenes.
    pub(crate) fn ground_floor_y(&self) -> i32 {
        if self.height().saturating_sub(self.sky_h) < 1000 {
            tree_floor(self.sky_h, self.height()) - 4
        } else {
            self.sky_h as i32 - 4
        }
    }

    /// B247: does ground at tile point `(x, y)` lie behind the land line (the
    /// horizon mask took it away, so whatever stands on it would hang in the
    /// sky band)? Never on a frame without a sky band.
    pub(crate) fn ground_behind_land(&self, x: f32, y: f32) -> bool {
        if self.sky_h == 0 {
            return false;
        }
        let z = self.actor_map.ground_px(x, y);
        (self.cam.project(x, y, z).1 as i32) < self.ground_floor_y()
    }

    pub fn set_tech_crews(&mut self, crews: Vec<(i32, i32, u8)>) -> bool {
        let crews: Vec<(i32, i32, u8)> = crews.into_iter().filter(|c| !self.ground_behind_land(c.0 as f32 + 0.5, c.1 as f32 + 0.5)).collect();
        if crews == self.tech_crews {
            return false;
        }
        self.tech_crews = crews;
        true
    }

    /// B49: the delivery drones, in tile space (empty when there are none).
    pub fn set_drones(&mut self, drones: Vec<(f32, f32)>) -> bool {
        let changed = drones.len() != self.drones.len()
            || drones
                .iter()
                .zip(self.drones.iter())
                .any(|(a, b)| (a.0 - b.0).abs() > 0.01 || (a.1 - b.1).abs() > 0.01);
        if !changed {
            return false;
        }
        // Their old and new spots, and the shadow on the ground below them.
        let mut boxes: Vec<Rect> = Vec::new();
        for (x, y) in self.drones.iter().chain(drones.iter()) {
            let z = crate::iso::level_px(self.map.surface_level_at(*x, *y));
            // The drone hovers 58 px up, bobbing 2.5 px, and its rotors, body and
            // parcel reach 4 px left/right, 1 px up and 5 px down of that point.
            let (zh, rect_pad) = if crate::b261_off("drones") { (44, (6, 6, 6, 10)) } else { (58, (7, 6, 8, 9)) };
            let p = self.cam.project(*x, *y, z + zh);
            let r = Rect::new(p.0 as i32 - rect_pad.0, p.1 as i32 - rect_pad.1, p.0 as i32 + rect_pad.2, p.1 as i32 + rect_pad.3);
            let g = self.cam.project(*x, *y, z + 1);
            let sg = Rect::new(g.0 as i32 - 3, g.1 as i32 - 3, g.0 as i32 + 4, g.1 as i32 + 4);
            // B261: the drone and its shadow are drawn in the composite pass
            // (above), not in the static layer, so their old and new boxes only
            // need the composite to redraw them. They used to go on the static
            // layer's dirty list, which re-rasterised the ground under ten
            // drones (~200 draws, 17-25 ms) several times a second.
            boxes.push(r);
            boxes.push(sg);
        }
        for r in boxes {
            if crate::b261_off("drones") {
                self.dirty.push(r);
            } else {
                self.mark_rect(r);
            }
        }
        self.drones = drones;
        true
    }

    /// B41: the crews at work, and the traffic lights, drawn per frame.
    pub fn set_street_crews(&mut self, crews: Vec<(i32, i32, u8)>) -> bool {
        let crews: Vec<(i32, i32, u8)> = crews.into_iter().filter(|c| !self.ground_behind_land(c.0 as f32 + 0.5, c.1 as f32 + 0.5)).collect();
        if self.street_crews != crews {
            self.street_crews = crews;
            return true;
        }
        false
    }

    /// B40: the trees going over right now (they animate, so they dirty the
    /// frame every time their angle changes by a visible amount).
    pub fn set_falling(&mut self, trees: Vec<(i32, i32, f32, i8, u8, u8)>) -> bool {
        let changed = trees.len() != self.falling.len()
            || trees
                .iter()
                .zip(self.falling.iter())
                .any(|(a, b)| a.0 != b.0 || a.1 != b.1 || (a.2 - b.2).abs() > 0.01);
        if !changed {
            return false;
        }
        self.falling = trees;
        true
    }

    pub fn set_camp(&mut self, camp: Option<(i32, i32, Vec<(i32, i32)>, Option<(i32, i32)>)>) -> bool {
        if self.camp != camp {
            self.camp = camp;
            return true;
        }
        false
    }

    pub fn set_logs(&mut self, logs: Vec<(i32, i32, u8)>) -> bool {
        if self.logs != logs {
            self.logs = logs;
            return true;
        }
        false
    }

    pub fn holiday(&self) -> crate::holiday::HolidayLook {
        self.holiday
    }

    /// B53: the gameday host on screen, as `(cx, cy, span, area)`: its centre,
    /// its width, and the box the win fireworks may paint into.
    pub fn gameday_host_screen(&self) -> Option<(f32, f32, f32, Rect)> {
        let o = &self.city[gameday_host(&self.city)?];
        let z = o.level as i32 * crate::iso::height_unit();
        let (cx, cy) = self
            .cam
            .project(o.x as f32 + o.w as f32 * 0.5, o.y as f32 + o.h as f32 * 0.5, z);
        let (x0, _) = self.cam.project(o.x as f32, o.y as f32, z);
        let (x1, _) = self.cam.project((o.x + o.w) as f32, o.y as f32, z);
        let span = (x1 - x0).abs().max(40.0);
        let area = Rect::new(
            (cx - 2.2 * span) as i32,
            (cy - 1.6 * span) as i32,
            (4.4 * span) as i32,
            (2.6 * span) as i32,
        );
        Some((cx, cy, span, area))
    }

    /// Advance the fireworks display (B36): at 8 fps, over the top third of the
    /// frame, so a holiday night costs a few small composites a second instead
    /// of a full frame at 30.
    pub fn animate_fireworks(&mut self, t: f32) -> bool {
        // B53: the win fireworks repaint only their own area over the host.
        if self.holiday.holiday == crate::holiday::Holiday::BillsWin {
            if self.glow < 0.45 || (t - self.holiday_t).abs() < 0.125 {
                return false;
            }
            self.holiday_t = t;
            return match self.gameday_show() {
                Some(show) => {
                    let cycle = t.rem_euclid(3600.0);
                    if cycle < 900.0 {
                        for r in crate::spectacle::show_rects(&show, cycle, 900.0, self.seed as u32 ^ 0xB11) {
                            self.mark_rect(r);
                        }
                    }
                    true
                }
                None => false,
            };
        }
        if !self.holiday.holiday.is_night_fireworks() || self.glow < 0.45 {
            return false;
        }
        if (t - self.holiday_t).abs() < 0.125 {
            return false;
        }
        self.holiday_t = t;
        let band = Rect::new(0, 0, self.width() as i32, (self.height() as i32 / 3).max(1));
        self.mark_rect(band);
        true
    }

    /// Mark the whole frame as changed: a light/season/sky update, a layout
    /// change, or the first frame (B30).
    #[track_caller]
    pub fn mark_full(&mut self) {
        // B67: with CITYLIVE_MOTION_TRACE set, say who asked (`FULL file:line`), so
        // a full-frame composite can be traced to its cause.
        static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *TRACE.get_or_init(|| std::env::var("CITYLIVE_MOTION_TRACE").is_ok()) {
            eprintln!("FULL {}", std::panic::Location::caller());
        }
        let at = std::panic::Location::caller();
        if self.full_from.len() < 6 && !self.full_from.iter().any(|l| std::ptr::eq(*l, at)) {
            self.full_from.push(at);
        }
        self.full_pending = true;
        self.pending.clear();
    }

    /// B261 (`--stats`): why the frame just taken was a full one: the `mark_full` callers
    /// (file:line), or the boxes covering too much of the frame. Clears the note.
    pub fn take_full_cause(&mut self) -> String {
        let mut v: Vec<String> = std::mem::take(&mut self.full_from).iter().map(|l| format!("{}:{}", l.file().rsplit('/').next().unwrap_or(""), l.line())).collect();
        if std::mem::take(&mut self.full_too_big) {
            v.push("boxes too big".into());
        }
        if v.is_empty() {
            v.push("other (ending / first frame)".into());
        }
        v.join(" + ")
    }

    /// Add a framebuffer-space rectangle to the next composite (B30).
    pub fn mark_rect(&mut self, r: Rect) {
        if !r.is_empty() {
            self.pending.push(r);
        }
    }

    /// Take the rectangles the next composite has to redraw. `None` means the
    /// whole frame; `Some(vec![])` means nothing changed at all.
    pub fn take_pending(&mut self) -> Option<Vec<Rect>> {
        self.traffic_light_tick();
        if self.full_pending {
            self.full_pending = false;
            self.pending.clear();
            self.tree_pending.clear();
            self.water_pending.clear();
            return None;
        }
        // B69b: the trees' small boxes go on a fine grid of their own.
        let tree_rects = std::mem::take(&mut self.tree_pending);
        // B87: the strokes that moved, on a grid sized so a box costs more than
        // the pixels it adds (a composite pays ~1.4 us per rectangle).
        let water_rects = std::mem::take(&mut self.water_pending);
        // B101: the water's moved strokes are tiny boxes (a few dozen pixels
        // each, hundreds of them). They used to be rounded out to a 64x32 grid,
        // which turned 30 kpx of change into 1.6 Mpx of composite; now they go
        // through the same cost-based merge as every other box (`merge_by_cost`).
        let water_spans = water_rects;
        let tree_spans = if tree_rects.is_empty() {
            Vec::new()
        } else {
            if tree_rects.len() <= 1500 {
                // A crown's moved rows are already a tight box: composite each
                // as it is (a fixed cost of well under a microsecond apiece).
                tree_rects
            } else {
                fine_spans(&tree_rects, Rect::from_size(self.width(), self.height()))
            }
        };
        let mut rects = std::mem::take(&mut self.pending);
        if rects.is_empty() {
            let mut v = tree_spans;
            v.extend(water_spans);
            return Some(merge_by_cost(v, self.rect_cost()));
        }
        // B31b: **no cascading merge**. `merge_rects` unions any two overlapping
        // boxes and iterates to a fixpoint, so a street of cars chains into one
        // long box, boxes at a junction chain again, and the damage ends up
        // covering the whole frame — which is why the full-frame fallback fired
        // every frame in H31. Instead: clip, drop duplicates, and merge only
        // *identical* boxes (a vehicle that did not move between two ticks).
        let frame = Rect::from_size(self.width(), self.height());
        let mut out: Vec<Rect> = Vec::with_capacity(rects.len());
        rects.sort_unstable_by_key(|r| (r.y0, r.x0, r.y1, r.x1));
        let mut last: Option<Rect> = None;
        for r in rects {
            let r = Rect::new(r.x0.max(0), r.y0.max(0), r.x1.min(frame.x1), r.y1.min(frame.y1));
            if r.is_empty() || Some(r) == last {
                continue;
            }
            last = Some(r);
            out.push(r);
        }
        if out.is_empty() {
            let mut v = tree_spans;
            v.extend(water_spans);
            return Some(merge_by_cost(v, self.rect_cost()));
        }
        // D71: hundreds of small boxes (a walking crowd, a street of cars) used
        // to blow the cap and send every frame down the full-frame path — which
        // is why smooth animation could not be afforded. Coalesce them onto a
        // coarse grid instead: each 64x32 cell that anything touched is
        // composited once, merged into row spans. Ten boxes' worth of extra
        // pixels buys one pass over the layers instead of four hundred.
        let (in_n, in_area) = (out.len(), out.iter().map(|r| r.area()).sum::<i64>());
        let (tree_n, tree_area) = (tree_spans.len(), tree_spans.iter().map(|r| r.area()).sum::<i64>());
        let (water_n, water_area) = (water_spans.len(), water_spans.iter().map(|r| r.area()).sum::<i64>());
        // The pending boxes (movers, lamps, signs, static repaints) go through the
        // grid, as they always have: its rounding is also the margin that the
        // producers' tight boxes rely on (a mover's lamps, a shadow's tip, a
        // sprite's overhang), and rectangles taken exactly leave a few thousand
        // stale pixels in a big city. The water's and the trees' boxes are exact
        // by construction (the strokes' own bounds) and numerous, so they are
        // merged by what a rectangle costs.
        //
        // B104g: the grid is a **bargain only while the damage is dense**. Each
        // cell is 64x60 = 3 840 px, so one pedestrian's 62x64 box becomes four
        // cells — 15 kpx of composite for 840 px of change. At noon that is
        // hidden by two thousand walkers sharing the cells; at half past ten, with
        // ten of them on an empty city, it turned 31 kpx of real change into
        // 434 kpx of work (measured, B104g), and one 10 kpx box into a 414 kpx
        // rectangle — which is the shape of the 1216x600 rects on the owner's desktop.
        // So both plans are built and the cheaper one is taken: the grid (few
        // large boxes, more pixels) or the exact boxes padded by four and merged
        // only where merging pays (more boxes, fewer pixels). Four, not two:
        // `damage_equiv`'s ignored mover/people cases leave 134 px of stale
        // debris with the grid and 623 with a two-pixel pad (a producer's box is
        // a pixel or two tighter than what it paints); at four it is 3 px and
        // 10 px — cleaner than the grid it replaces.
        let grid = coalesce(&out, frame);
        let padded: Vec<Rect> = out.iter().map(|r| r.expanded(4)).collect();
        let exact = merge_by_cost(padded, self.rect_cost());
        let estimate = |v: &[Rect]| -> i64 {
            v.iter().map(|r| ((r.x1 - r.x0).max(0) as i64) * ((r.y1 - r.y0).max(0) as i64)).sum::<i64>()
                + v.len() as i64 * self.rect_cost_here()
        };
        let (by_grid, by_exact) = (estimate(&grid), estimate(&exact));
        let forced = std::env::var("PP_FORCE").ok();
        let take_exact = match forced.as_deref() {
            Some("exact") => true,
            Some("grid") => false,
            _ => by_exact < by_grid,
        };
        if std::env::var("PP_PLAN").is_ok() {
            eprintln!(
                "pp plan: {} boxes -> grid {:.0} k ({} boxes) vs exact {:.0} k ({} boxes) -> {}",
                out.len(),
                by_grid as f64 / 1000.0,
                grid.len(),
                by_exact as f64 / 1000.0,
                exact.len(),
                if take_exact { "exact" } else { "grid" }
            );
        }
        let mut spans = if take_exact { exact } else { grid };
        let mut fine = tree_spans;
        fine.extend(water_spans);
        spans.extend(merge_by_cost(fine, self.rect_cost()));
        let area: i64 = spans
            .iter()
            .map(|r| (r.x1 - r.x0).max(0) as i64 * (r.y1 - r.y0).max(0) as i64)
            .sum();
        if std::env::var("PP_DEBUG").is_ok() {
            eprintln!(
                "pending: {} rects ({} px) + trees {} ({} px) + water {} ({} px) -> {} boxes, {:.1} % area",
                in_n,
                in_area,
                tree_n,
                tree_area,
                water_n,
                water_area,
                spans.len(),
                area as f32 * 100.0 / (frame.x1 as f32 * frame.y1 as f32)
            );
        }
        if areas_too_big(&spans, frame, self.rect_cost()) {
            if std::env::var("PP_DEBUG").is_ok() {
                eprintln!("pp: FULL because {} spans / {:.1} % area", spans.len(), area as f32 * 100.0 / (frame.x1 as f32 * frame.y1 as f32));
            }
            self.full_too_big = true;
            return None;
        }
        Some(spans)
    }

    /// B104g: what one more rectangle costs **this** frame. `rect_cost` was
    /// measured on a city with little on screen; every damaged rectangle also
    /// walks the bands of its rows in every actor index (residents, cars,
    /// movers, parked cars), so with a big crowd a rectangle is dearer. Measured
    /// on the 3141-person evening: thirty extra rectangles cost 5.0 ms, i.e.
    /// about 28 kpx each at that crowd — 2.6 kpx plus ~9 px a head.
    fn rect_cost_here(&self) -> i64 {
        self.rect_cost() + self.people.len() as i64 * 9
    }

    /// B101: what one more rectangle costs a composite, in pixels of area: the
    /// fixed work every `composite_rect` repeats (the per-layer culls, the band
    /// walks, the sprite lists) measured at about 2.6 kpx on the desktop save.
    fn rect_cost(&self) -> i64 {
        static C: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        *C.get_or_init(|| std::env::var("CITYLIVE_RECT_COST").ok().and_then(|v| v.parse().ok()).unwrap_or(RECT_COST_PX))
    }

    /// A point's screen position on the ground, for a cull test (B61d).
    fn screen_of(&self, x: f32, y: f32) -> (i32, i32) {
        let z = self.actor_map.ground_px(x, y);
        let (sx, sy) = self.cam.project(x, y, z);
        (sx as i32, sy as i32)
    }

    /// The screen rectangle a tile-space point occupies, padded for a sprite of
    /// `pad` pixels above and below (B30).
    pub fn screen_rect(&self, x: f32, y: f32, pad: i32) -> Rect {
        let z = self.actor_map.ground_px(x, y);
        let (sx, sy) = self.cam.project(x, y, z);
        Rect::new(
            sx as i32 - pad,
            sy as i32 - pad * 2,
            sx as i32 + pad,
            sy as i32 + pad,
        )
    }

    /// How lit the scene is, 0..1 (headlights come on below ~0.45).
    pub fn glow(&self) -> f32 {
        self.glow
    }

    /// B89: where the sun (or, at night, the moon) glitters on the sea and how
    /// strongly. The path lies under the body's screen column (the sky band's
    /// own mapping: azimuth over the full width), grows with its height, is
    /// warm and low at sunset, and is flattened by cloud.
    fn sync_water_glint(&mut self) {
        let w = self.width() as f32;
        let (sun, moon) = (self.light.sun, self.light.moon);
        let cloud = self.water.cloud;
        let (x, strength, col) = if sun.alt > -1.0 {
            // Orange near the horizon, near-white high up.
            let low = (1.0 - (sun.alt - 1.0) / 20.0).clamp(0.0, 1.0);
            let c = palette::mix(palette::rgb(0xff, 0xf8, 0xe4), palette::rgb(0xff, 0xa8, 0x50), low);
            let g = ((sun.alt + 1.0) / 3.0).clamp(0.0, 1.0) * (1.0 - cloud).powf(1.6);
            (sun.az.rem_euclid(360.0) / 360.0 * w, g, c)
        } else if moon.alt > 2.0 {
            let g = (1.0 * self.light.moon_illum.clamp(0.0, 1.0) * (1.0 - cloud).powf(1.6)).min(0.9);
            (moon.az.rem_euclid(360.0) / 360.0 * w, g, palette::rgb(0xd6, 0xe4, 0xff))
        } else {
            (0.0, 0.0, self.water.glint_c)
        };
        let alt = sun.alt;
        let dusk = if alt >= 0.0 { ((14.0 - alt) / 14.0).clamp(0.0, 1.0) } else { (1.0 + alt / 6.0).clamp(0.0, 1.0) };
        self.water.dusk = (dusk * 8.0).round() / 8.0;
        // B92: when the body's own column is under land (the island is the
        // middle of the frame), the path slides to the nearest column with
        // open sea in it, a little weaker, instead of vanishing.
        let (mut x, mut strength) = (x, strength);
        if strength > 0.0 && !self.sea_cols.is_empty() {
            let cols = self.sea_cols.len();
            let reach = |b: usize| -> u32 {
                (b.saturating_sub(3)..(b + 4).min(cols)).map(|i| self.sea_cols[i] as u32).sum()
            };
            let peak = (0..cols).map(reach).max().unwrap_or(0);
            let here = ((x / 64.0) as usize).min(cols - 1);
            if peak > 0 && reach(here) * 10 < peak * 4 {
                let mut best = here;
                for d in 1..cols {
                    let (lo, hi) = (here.saturating_sub(d), (here + d).min(cols - 1));
                    if reach(lo) * 10 >= peak * 6 {
                        best = lo;
                        break;
                    }
                    if reach(hi) * 10 >= peak * 6 {
                        best = hi;
                        break;
                    }
                }
                x = best as f32 * 64.0 + 32.0;
                strength *= 0.8;
            }
        }
        // Quantised: a slow sun must not change every stroke every tick.
        self.water.glint_x = (x / 32.0).round() * 32.0;
        self.water.glint = (strength * 6.0).round() / 6.0;
        self.water.glint_c = col;
    }

    /// B136: how strongly the sun or moon glitters on the water now, 0..=1.
    pub fn water_glint(&self) -> f32 {
        self.water.glint
    }

    /// How lit the scene is, for the water highlights (B21 item 4).
    pub fn set_water_brightness(&mut self, b: f32) {
        if self.water.brightness != b {
            self.water_prims.clear();
        }
        self.water.brightness = b;
        // B64: the night look of the water is baked into the tiles; call this
        // *before* `set_water_tint`, which re-rasterises when the step moved.
        self.water.night_q = terrain::WaterLook::night_steps(b);
    }

    /// Turn the water animation on or off (`--water-anim off`).
    pub fn set_water_anim(&mut self, on: bool) {
        self.water.anim = on;
        self.water_prims.clear();
    }

    /// Advance the water animation to `phase` (in old frames, 6 per second).
    /// Returns the number of on-screen water tiles that changed, so the caller
    /// only composites when there is something to show.
    pub fn animate_water(&mut self, phase: f32) -> usize {
        if !self.water.anim {
            return 0;
        }
        // Nothing to animate when the overlay would be invisible: deep night
        // (the highlights have faded to the water colour) or no water on screen
        // (H21 bug: the wallpaper was ticking for a frame that never changed).
        if (self.water.brightness < 0.08 && self.water.glint < 0.05) || self.visible_water() == 0 {
            return 0;
        }
        let phase = phase.rem_euclid(terrain::WATER_PHASE);
        // The highlight moves ~1 px per 0.1 of a phase unit; below that the
        // frame would be identical, so the dirty work is skipped.
        if (phase - self.water.phase).abs() < 0.05 {
            return 0;
        }
        self.water.phase = phase;
        let strong = (self.haze_depth() * 0.142) as i32;
        if self.water_prims.len() == self.water_px.len()
            && !self.water_px.is_empty()
            && self.water_haze == strong
        {
            return self.animate_water_strokes();
        }
        self.animate_water_all()
    }

    /// B87: the ripple strokes of tile `i` at the current look, or none where
    /// the compositor does not draw it (hazed rows, off the frame).
    fn water_strokes(&self, i: usize, haze_bottom: i32, strong: bool) -> terrain::TilePrims {
        let mut out = terrain::TilePrims::default();
        self.water_strokes_into(i, haze_bottom, strong, &mut out);
        out
    }

    /// [`Self::water_strokes`] into a buffer the caller reuses (B101: a tick
    /// asks for seventeen thousand tiles; a fresh 500-byte value each was a
    /// good part of its cost).
    fn water_strokes_into(&self, i: usize, haze_bottom: i32, strong: bool, out: &mut terrain::TilePrims) {
        out.clear();
        let (x, y, _xs, ys) = self.water_px[i];
        if strong && ys < haze_bottom {
            return;
        }
        terrain::water_overlay_c(out, &self.cam, &self.map, &self.water, x, y, self.water_coast.get(i).copied(), self.water_ground.get(i).copied());
    }

    /// B87: the water tick for a look the screen already shows: paint nothing,
    /// compare each tile's strokes with the ones last drawn, and damage the
    /// exact boxes of the strokes that moved, appeared or vanished. A lake's
    /// shimmer changes one frame in five, a sea's wave a few pixels at a time:
    /// the rest of the water is already right and is not recomposited.
    fn animate_water_strokes(&mut self) -> usize {
        let strong = (self.haze_depth() * 0.142) as i32;
        let haze_bottom = self.sky_h as i32 + strong;
        let mut boxes = std::mem::take(&mut self.water_pending);
        let mut prims = std::mem::take(&mut self.water_prims);
        let frame = Rect::from_size(self.width(), self.height());
        let land = self.land_clip();
        let mut changed = 0usize;
        let mut new = terrain::TilePrims::default();
        for i in 0..prims.len() {
            self.water_strokes_into(i, haze_bottom, strong > 0, &mut new);
            let old = &prims[i];
            if *old == new {
                continue;
            }
            changed += 1;
            // One box per tile: the old and new places of every stroke that
            // is not the same as before (they are a pixel or two apart).
            let mut u = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for p in old.iter().filter(|p| !new.contains(p)).chain(new.iter().filter(|p| !old.contains(p))) {
                let b = p.bounds();
                u = Rect::new(u.x0.min(b.x0), u.y0.min(b.y0), u.x1.max(b.x1), u.y1.max(b.y1));
            }
            let r = u.intersect(&frame).intersect(&land);
            if !r.is_empty() {
                boxes.push(r);
            }
            prims[i] = new;
        }
        self.water_prims = prims;
        self.water_pending = boxes;
        changed
    }

    /// The water tick before the strokes are known (the first one, or after the
    /// look moved): damage every visible tile's run, and remember the strokes.
    fn animate_water_all(&mut self) -> usize {
        // B30/B31b: the water tiles are dirty this frame. B61: one rectangle
        // per **run of adjacent water tiles in a row**, not per tile and not per
        // 4x4 block. A block's bounding box is a 256x152 screen box for 16 tiles
        // that are really 16 diamonds, so a lake's damage was 4-5x its own
        // pixels; a row run is a tight band, and a lake still costs a handful of
        // rectangles rather than a few hundred.
        // D71: walk the water list, not every item; B61: the scratch list is
        // reused, so a per-frame water tick allocates nothing.
        let mut tiles = std::mem::take(&mut self.water_scratch);
        tiles.clear();
        for &(x, y) in self.water_tiles.iter() {
            if self.is_visible(x, y) {
                tiles.push((x, y));
            }
        }
        let n = tiles.len();
        tiles.sort_unstable();
        tiles.dedup();
        let mut i = 0usize;
        while i < tiles.len() {
            let (x0, y) = tiles[i];
            let mut x1 = x0;
            let z = self.water_z(x0, y);
            while i + 1 < tiles.len() && tiles[i + 1].1 == y && tiles[i + 1].0 == x1 + 1 && self.water_z(x1 + 1, y) == z {
                i += 1;
                x1 = tiles[i].0;
            }
            // The run's screen box, from the four corners of the tile span with
            // a tile of slack for the bank lines and the ripple overshoot.
            let (mut ax, mut ay) = (i32::MAX, i32::MAX);
            let (mut bx2, mut by2) = (i32::MIN, i32::MIN);
            for (cx, cy) in [
                (x0 - 1, y - 1),
                (x1 + 2, y - 1),
                (x0 - 1, y + 2),
                (x1 + 2, y + 2),
            ] {
                let p = self.cam.project(cx as f32, cy as f32, z);
                ax = ax.min(p.0 as i32);
                ay = ay.min(p.1 as i32);
                bx2 = bx2.max(p.0 as i32);
                by2 = by2.max(p.1 as i32);
            }
            self.mark_rect(Rect::new(ax, ay - 12, bx2, by2 + 12));
            i += 1;
        }
        self.water_scratch = tiles;
        // Remember what the overlay now shows, tile by tile, for the next tick.
        let strong = (self.haze_depth() * 0.142) as i32;
        let haze_bottom = self.sky_h as i32 + strong;
        let mut prims = std::mem::take(&mut self.water_prims);
        prims.clear();
        for i in 0..self.water_px.len() {
            prims.push(self.water_strokes(i, haze_bottom, strong > 0));
        }
        self.water_prims = prims;
        self.water_haze = strong;
        n
    }

    /// How many on-screen tiles are water (for the animation cost report).
    /// B61: walks the water list (a few hundred tiles), not every item in the
    /// viewport with a `map.at` each (tens of thousands).
    pub fn visible_water(&self) -> usize {
        self.water_tiles
            .iter()
            .filter(|&&(x, y)| self.is_visible(x, y))
            .count()
    }

    /// Smallest level drawn at a pixel, for tests.
    pub fn level_px(&self, level: u8) -> i32 {
        level_px(level as f32)
    }
}

/// A re-rasterise of the static layer in progress (B76 r2): a diagonal (all x
/// bands) at a time, so no frame does more than a few milliseconds of it.
struct RebuildJob {
    /// Next painter diagonal, the last one in the frame, and the next x band
    /// inside it (a dense downtown diagonal is a few ms on its own, so the
    /// slice unit is one band of one diagonal).
    d: i32,
    last: i32,
    bx: i32,
    band_max: i32,
    kit_draws: usize,
    engine_draws: usize,
    drawn: usize,
    visited: usize,
    slices: u32,
    worst_ms: f64,
    /// B76 r2: the per-pass state, taken once when the pass starts. Cloning it
    /// every frame was a few milliseconds of the frame budget for nothing.
    fixtures: crate::rail::Fixtures,
    /// B83: the plot map (pavement vs verge), taken with the rest of the pass.
    city_key: Vec<u16>,
    /// B74: draw-time cleaning claims and derived trees, taken with the pass.
    claims: Vec<u8>,
    derived: Vec<Option<map::Prop>>,
    driveways: terrain::DrivewayLayer,
    street: StreetKey,
    tech: crate::tech::TechKey,
    civic: crate::civic::CivicStatic,
    dress: crate::spectacle::Dress,
    fest_host: Option<usize>,
    land_clip: Rect,
    /// B303: `None` until the pass tears down after its last diagonal; then the
    /// cursor of the end-of-pass window repaint, which the pass spreads over
    /// frames and will not publish (`retint_soft`) before its last slice.
    win: Option<WinSlice>,
}

/// B303: how far the end-of-pass window repaint has got — the object and the
/// pane inside it, engine panes first, then kit panes.
#[derive(Default, Clone, Copy)]
struct WinSlice {
    obj: usize,
    pane: usize,
    kit: usize,
}

/// A re-tint of the static layer in progress (B67).
/// B136: is a (pre-tint) static pixel water-coloured: bluer than it is green
/// or red. On a water tile's footprint this tells the water from the sand or
/// grass of a soft shore, which the ground grade must still darken.
#[inline]
/// B220: a white or grey-blue pixel on a water tile (a ripple, foam, ice),
/// not the warm sand or mud of a bank.
fn is_foamish(c: Color) -> bool {
    let (r, g, b) = (crate::palette::r(c) as i32, crate::palette::g(c) as i32, crate::palette::b(c) as i32);
    b + 10 >= r && b + 16 >= g && r + g + b > 330
}

fn is_waterish(c: Color) -> bool {
    crate::palette::b(c) > crate::palette::g(c) && crate::palette::b(c) > crate::palette::r(c)
}

/// B136: the night grade of unlit ground for a light state (see
/// [`Scene::ground_night`]).
pub fn ground_night_of(tint: &[f32; 3], light: &LightState) -> (f32, f32) {
    let lum = 0.2126 * tint[0] + 0.7152 * tint[1] + 0.0722 * tint[2];
    let night = ((0.50 - lum) / 0.28).clamp(0.0, 1.0);
    if night <= 0.0 {
        return (0.0, 0.0);
    }
    let moon = if light.moon.up(2.0) {
        (light.moon_illum.clamp(0.0, 1.0) * (1.0 - 0.85 * light.cloud.clamp(0.0, 1.0))).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Starlight alone: 0.65 of the old brightness (B136b: a notch lighter than
    // B136's 0.38 — a moonless, overcast night is dark, not black); a clear full
    // moon 0.80.
    let dim = night * (0.35 - 0.15 * moon);
    let grey = night * (0.52 - 0.18 * moon);
    (dim, grey)
}

/// B136b: how much of the ground's night grade a thing standing on the ground
/// takes: a tree's canopy, a hedge, a street prop, a roof or wall that is not
/// lit. The same grade the lawn under it takes — no more, no less — so a crown
/// or a roof sits in the same moonlight as the ground instead of glowing over
/// it; the lamps, the windows and the city glow are painted after it and still
/// lift what they light.
pub const SOLID_NIGHT: f32 = 1.0;

/// Darken and desaturate one ground pixel by a [`ground_night_of`] grade.
#[inline]
pub fn ground_grade(c: Color, dim: f32, grey: f32) -> Color {
    let (r, g, b) = (crate::palette::r(c) as f32, crate::palette::g(c) as f32, crate::palette::b(c) as f32);
    let l = 0.30 * r + 0.55 * g + 0.15 * b;
    let k = 1.0 - dim;
    let f = |v: f32| ((v + (l - v) * grey) * k).clamp(0.0, 255.0) as u8;
    crate::palette::with_alpha(crate::palette::rgb(f(r), f(g), f(b)), crate::palette::alpha(c))
}

/// B243 round 5: a building is hazed by the depth of its foot, not by each
/// pixel's own screen row. Its upper floors stand in the far rows of the
/// frame, so by row a back-row tower took the far veil from a certain height
/// up and stayed clear below it: one hard band across every tower at the
/// same screen row (the megacity's see-through towers at the land line).
/// `key` is the pixel's painter key: a building's is even and names its
/// diagonal, whose ground row is `oy + d * half_h`. Ground, lanes, trees and
/// props keep the haze of their own row.
#[inline]
fn foot_amount(amount: f32, src: Color, key: Option<u16>, haze: &[f32], oy: i32) -> f32 {
    if amount <= 0.0 {
        return amount;
    }
    let a = crate::palette::alpha(src);
    if a == 0xFF || src == TRANSPARENT {
        return amount;
    }
    let Some(k) = key else { return amount };
    if k == 0 || k & 1 == 1 {
        return amount;
    }
    let base = oy + crate::actors::key_diagonal(k) * half_h();
    match haze.get(base.max(0) as usize) {
        Some(&f) => amount.min(f),
        None => amount,
    }
}

/// B167/D156: the one per-pixel tint of the static layer, used by every path
/// that writes `tinted_static`: the whole-layer pass, the band-at-a-time job
/// (B67) and the dirty-rect flush (B13/B34). It carries the ambient LUT and
/// the holiday bulbs, the distance haze (`amount`, already shaped by the
/// caller; `air` is the column colour beyond the horizon), the evening land
/// cast (B104e: `cold` towards `night_blue`) and the night ground grade
/// (B136: `dim`/`grey`), with the water mask (`water`) keeping water and soft
/// shores out of the grade. Before this was shared, the flush's own reduced
/// tint wrote ground without the evening cast and the night grade, so every
/// street-lamp, sign or paint patch stood as a lighter, warmer rectangle
/// until the next full re-tint — the dark and light ground blocks at dusk.
#[inline]
fn retint_px(
    src: Color,
    depth: Option<u16>,
    lut: &crate::light::Lut,
    bulbs: &[Color],
    amount: f32,
    air: Option<Color>,
    solid_air: HazeAir,
    cold: f32,
    night_blue: Color,
    dim: f32,
    grey: f32,
    water: bool,
    sky: bool,
) -> Color {
    let lane = is_lane_px(src, depth.as_ref());
    let a0 = crate::palette::alpha(src);
    // B105: a lane is a work surface but still *ground* — it takes the full
    // haze and the ground grade like the land under it.
    // B250: a building's lit pane (0xFE) or a frame's steel stands up with its
    // walls: hazed like them (at most half way), never fully, or a back-row
    // tower's lit windows turned transparent in the sky band (the owner's tower with
    // its top missing). B243 round 5: its unlit night panes (alpha 0) and
    // night floor too (`stands_up`): fully hazed above the land line they
    // showed the sky (the ruins' blue tower tops).
    let solid = stands_up(src, depth);
    let building = a0 == crate::framebuffer::TAG_BUILT && depth.map_or(true, |d| d & 1 == 0);
    // B104e: emissive pixels (a lit pane, a lamp) make their own light — the
    // evening must not dim them.
    let emissive = a0 == 0xFE;
    // B162 (QA item 1): a wall or roof keeps its detail through the band: the haze may
    // soften it, never turn it into a flat air-coloured block (at most half way).
    let a = if solid { (amount * solid_haze(amount)).min(SOLID_HAZE_MAX) } else { amount };
    let mut c = night_pixel(src, lut, bulbs);
    if cold > 0.0 && c != TRANSPARENT && !emissive && !building {
        c = crate::palette::mix(c, night_blue, cold);
    }
    if dim > 0.0 && c != TRANSPARENT && !emissive && !lane && !(water && is_waterish(src)) {
        // B136b: the ground takes the full grade; what stands on it (a
        // canopy, a hedge, a street prop, an unlit roof or wall) takes the
        // same grade at [`SOLID_NIGHT`], so nothing out here is brighter than
        // the lawn it stands on. A lit pane, a lamp or the city glow is
        // `0xFE` and never reaches this branch.
        if a0 == 0xFF {
            c = ground_grade(c, dim, grey);
        } else if a0 == TAG_PROP {
            c = ground_grade(c, dim * SOLID_NIGHT, grey * SOLID_NIGHT);
        } else if a0 == TAG_BUILT && building {
            // B298: a look's walls take less of the ground's grade (they keep
            // their shape against the dark lawn); today's take all of it.
            let k = SOLID_NIGHT * crate::look::params().wall_grade;
            c = ground_grade(c, dim * k, grey * k);
        }
    }
    if a > 0.0 && c != TRANSPARENT {
        // B183: the ground fades into the far plain (`air`, the band's bottom
        // row, which is now the land's own colour); something that stands up
        // into the sky (a wall, a roof, a prop) takes the sky's air light
        // instead, or every back-row tower turned the colour of the grass.
        // B220: open water fades to the far water, which the band continues.
        let target = if solid {
            solid_air.solid.or(air)
        } else if water && !lane && (is_waterish(src) || is_foamish(src)) {
            // (Its white ripples and foam too: fading to the land's colour
            // they stood as sand-coloured specks in the far river.)
            // B302: a lane over a water tile is a bridge: a built surface, not
            // water, so it keeps the land's air (asphalt can pass `is_waterish`).
            solid_air.water.or(air)
        } else {
            air
        };
        if let Some(t) = target {
            c = crate::palette::mix(c, t, a);
        }
    }
    // B162: above the land line the air is the sea or sky the backdrop painted, not the
    // far-ground colour `air` holds. A fully hazed pixel up there (a belt tree, a tower whose
    // base is past the horizon) would be flat air colour on the sea: a ghost with a hard edge.
    // Fully hazed = nothing; the backdrop shows through.
    if sky && a >= 0.999 {
        c = TRANSPARENT;
    }
    c
}

/// B167 r2: one whole-layer re-tint, writing `dst` from the static layer's day
/// colours. `old` is the layer the frame is showing (the delta sample that
/// decides whether a step is big enough to ease), `None` when the pass is
/// writing in place and there is nothing to compare with. Returns the largest
/// per-channel change seen on a 16-px sample.
///
/// The same function bakes the whole-layer pass and (through the job below) is
/// the reference the band job and the flush are tested against, so no writer
/// can land a different colour for the same light.
#[allow(clippy::too_many_arguments)]
fn retint_layer(
    src: &[Color],
    dst: &mut [Color],
    old: Option<&[Color]>,
    depth: &[u16],
    w: usize,
    h: usize,
    row0: usize,
    haze: &[f32],
    elev: &HazeElev,
    air: &[Color],
    solid_air: HazeAir,
    lut: &crate::light::Lut,
    bulbs: &[Color],
    cold: f32,
    night_blue: Color,
    gdim: f32,
    ggrey: f32,
    wm: &[u64],
    sky_h: usize,
    oy: i32,
) -> u8 {
    let mut max_delta = 0u8;
    let mut i = row0 * w;
    for y in row0..h {
        let row_amount = haze.get(y).copied().unwrap_or(0.0);
        let air_full = air.len() == w;
        for x in 0..w {
            let amount = if row_amount > 0.0 { elev.amount(haze, x, y) } else { 0.0 };
            let s = src[i];
            let amount = foot_amount(amount, s, depth.get(i).copied(), haze, oy);
            let c = retint_px(
                s,
                depth.get(i).copied(),
                lut,
                bulbs,
                amount,
                air_full.then(|| air[x]),
                solid_air,
                cold,
                night_blue,
                gdim,
                ggrey,
                wm.get(i / 64).is_some_and(|b| b >> (i % 64) & 1 == 1),
                y < sky_h,
            );
            dst[i] = c;
            if x % 16 == 0 {
                if let Some(o) = old {
                    let o = o[i];
                    let d = (palette::r(c) as i32 - palette::r(o) as i32)
                        .abs()
                        .max((palette::g(c) as i32 - palette::g(o) as i32).abs())
                        .max((palette::b(c) as i32 - palette::b(o) as i32).abs());
                    if d as u8 > max_delta {
                        max_delta = d.min(255) as u8;
                    }
                }
            }
            i += 1;
        }
    }
    max_delta
}

/// B167: the largest per-channel step this light change makes to the layer that
/// is invisible as a one-frame change. Above it the new layer is crossfaded in.
const FADE_LEVELS: u8 = 5;

/// B167 r2/D157: how long the whole frame takes to ease from one published
/// light step to the next. Short enough that the picture is at the new light
/// well inside the 55 s light cadence, long enough that dusk falls like dusk
/// rather than switching (the owner, D157: the changes should look organic).
const TINT_FADE_S: f32 = 1.5;

/// B167 r2: the per-column colour the far ground fades into, sampled from a
/// band's bottom row (B42b/B42c). Shared by the band on screen and by one that
/// is being held for the ground's own publish, so a bake in flight fades into
/// the sky it will be published with.
/// B183: smooth 1-D value noise in 0..1 (the far plain's wandering edge).
fn smooth1(x: f32, seed: u64) -> f32 {
    let h = |i: i64| {
        let mut v = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        v ^= v >> 31;
        v = v.wrapping_mul(0x94D0_49BB_1331_11EB);
        v ^= v >> 29;
        (v >> 40) as f32 / (1u64 << 24) as f32
    };
    let i = x.floor();
    let f = x - i;
    let (a, b) = (h(i as i64), h(i as i64 + 1));
    a + (b - a) * f * f * (3.0 - 2.0 * f)
}

/// B220: the colour open water fades into at the land line: the water's own
/// lit colour with a share of the sky's air in it (distant water mirrors the
/// sky at a low angle), then the weather's murk, as the far plain takes it.
fn far_water_colour(lit: Color, air: Color, mist: f32) -> Color {
    if air == 0xFFFF_FFFF {
        return lit;
    }
    let c = palette::mix(lit, air, 0.36);
    if mist > 0.0 {
        palette::mix(c, air, mist.clamp(0.0, 1.0))
    } else {
        c
    }
}

/// B220: the rivers (and lakes) that leave the map at the back, carried on
/// across the band's far plain. Each starts on the band's bottom row exactly
/// as wide, as placed and as coloured as the map's water meets the line, then
/// narrows with distance, keeps its course for a while and winds, takes more
/// of the air the higher it goes and fades out in the hills' feet. A lake
/// (a wide span) closes off with a far shore part-way up instead.
fn paint_far_water(fw: &mut FarWater, sky: &mut Framebuffer, air: Color) {
    let (w, hy) = (sky.w, sky.h as i32);
    fw.cols = vec![false; w];
    if w == 0 || hy < 8 {
        return;
    }
    let fg = crate::horizon::far_ground_h(hy).min(hy - 1).max(1);
    let ext = (fg / 2).max(4);
    // From the line up to half-way into the strip's ragged top edge.
    let y_end = (hy - fg - ext / 2).max(0);
    let rows = (hy - y_end).max(1);
    let has_air = air != 0xFFFF_FFFF;
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let px = sky.px_mut();
    for sp in &fw.spans {
        let w0 = (sp.x1 - sp.x0) as f32;
        let c0 = (sp.x0 + sp.x1) as f32 / 2.0;
        let seed = 0xB220_0000u64 ^ (sp.x0 as u64).wrapping_mul(0x9E37);
        let hh = |k: u64| smooth1(0.0, seed ^ k.wrapping_mul(0x51ED));
        let lake = w0 > 260.0;
        // Where a lake's far shore closes it (share of the climb).
        let close = 0.35 + 0.35 * hh(1);
        let phase0 = hh(2) * std::f32::consts::TAU;
        let freq = 2.2 + 1.4 * hh(3);
        // The course on screen may not swing faster than this per row, or the
        // far end of a bend lies down flat as a hook along the hills.
        let mut last: Option<f32> = None;
        for v in 0..rows {
            let y = hy - 1 - v;
            let t = v as f32 / rows as f32;
            let persp = 1.0 - t;
            let mut half = 0.5 * w0 * persp.powf(1.5);
            if lake {
                let q = (t / close).min(1.0);
                half *= (1.0 - q * q).max(0.0).sqrt();
                if half < 0.3 {
                    continue;
                }
            } else {
                // A thread to the end: it fades out, it is not cut off.
                half = half.max(0.6);
            }
            // Distance along the river grows fast towards the hills: the
            // bends come closer together on screen.
            let z = t / (1.0 - 0.6 * t);
            let ramp = smooth(t / 0.2);
            let amp = (1.5 * half + 3.0 * persp) * ramp;
            let drift = -sp.slope * v as f32 * (1.0 - 0.45 * t);
            let mut cx = c0 + drift + amp * ((phase0 + z * freq).sin() - phase0.sin());
            if let Some(p) = last {
                let step = (0.9 * half).clamp(1.5, sp.slope.abs() + 2.0);
                cx = cx.clamp(p - step, p + step);
            }
            last = Some(cx);
            // Bottom row: exactly the colour the map's water hazes into.
            let k_air = if has_air { 0.55 * t.powf(0.9) } else { 0.0 };
            let base = if has_air { palette::mix(fw.colour, air, k_air) } else { fw.colour };
            let glint = if has_air { palette::mix(base, air, 0.45) } else { palette::shade(base, 1.10) };
            let fade = if lake { 1.0 } else { 1.0 - smooth((t - 0.70) / 0.30) };
            if fade <= 0.0 {
                continue;
            }
            let xa = (cx - half - 1.0).floor().max(0.0) as i32;
            let xb = ((cx + half + 1.0).ceil() as i32).min(w as i32 - 1);
            let row = y as usize * w;
            for x in xa..=xb {
                let d = (x as f32 + 0.5 - cx).abs();
                let cov = (half + 0.5 - d).clamp(0.0, 1.0) * fade;
                if cov <= 0.004 {
                    continue;
                }
                let mut col = base;
                // Sky glints on the far water, long and thin with distance;
                // none on the first rows, which must meet the map exactly.
                if v >= 3 {
                    let g = smooth1(x as f32 / (5.0 + 12.0 * persp) + v as f32 * 7.31, seed ^ 0x61);
                    if g > 0.72 {
                        col = palette::mix(col, glint, ((g - 0.72) / 0.28).min(1.0) * (1.0 - t));
                    }
                }
                let i = row + x as usize;
                let c = px[i];
                if c == TRANSPARENT {
                    continue;
                }
                px[i] = (c & 0xFF00_0000) | (palette::mix(c, col, cov) & 0x00FF_FFFF);
                if v == 0 && cov > 0.02 {
                    fw.cols[x as usize] = true;
                }
            }
        }
    }
}

/// B302: the bottom of a coast's sea band. The map's own sea hazes into
/// `fw.colour` (`HazeAir::water`), so the band's sea is painted with it, fading
/// up into the sky's own sea. Only water-coloured pixels take it: the far
/// islands and their skylines keep their colour.
fn paint_coast_sea(fw: &FarWater, sky: &mut Framebuffer) {
    let (w, hy) = (sky.w, sky.h as i32);
    if w == 0 || hy < 8 {
        return;
    }
    let rows = coast_sea_h(hy);
    let px = sky.px_mut();
    for v in 0..rows {
        let y = hy - 1 - v;
        if y < 0 {
            break;
        }
        // 1 on the bottom row, easing to nothing at the far edge of the sea.
        let t = 1.0 - v as f32 / rows as f32;
        let k = t * t;
        if k <= 0.002 {
            continue;
        }
        let row = y as usize * w;
        for x in 0..w {
            let c = px[row + x];
            if palette::alpha(c) == 0 || !is_waterish(c) {
                continue;
            }
            px[row + x] = (c & 0xFF00_0000) | (palette::mix(c, fw.colour, k) & 0x00FF_FFFF);
        }
    }
}

/// B302: how many rows a coast's sea band covers (`sea_to_horizon` paints the
/// lowest 42 % of the band).
fn coast_sea_h(hy: i32) -> i32 {
    (hy as f32 * 0.42) as i32
}

fn haze_row_of(sky: &Framebuffer) -> Vec<Color> {
    haze_row_skip(sky, &[])
}

/// B220: [`haze_row_of`] with the columns in `skip` (the far river's water on
/// the band's bottom row) left out of the blur and filled from the land on
/// either side, so the ground next to a river fades into ground, not water.
fn haze_row_skip(sky: &Framebuffer, skip: &[bool]) -> Vec<Color> {
    let w = sky.w;
    if sky.h == 0 || w == 0 {
        return Vec::new();
    }
    let row = (sky.h - 1) * w;
    let src = &sky.px()[row..row + w];
    if skip.len() == w && skip.iter().any(|&k| k) {
        let mut v: Vec<Color> = src.to_vec();
        // Fill each skipped run linearly between the land at its two ends.
        let mut x = 0;
        while x < w {
            if !skip[x] {
                x += 1;
                continue;
            }
            let a = x;
            while x < w && skip[x] {
                x += 1;
            }
            let l = if a > 0 { Some(src[a - 1]) } else { None };
            let r = if x < w { Some(src[x]) } else { None };
            let (l, r) = match (l, r) {
                (Some(l), Some(r)) => (l, r),
                (Some(l), None) => (l, l),
                (None, Some(r)) => (r, r),
                (None, None) => return haze_row_skip(sky, &[]),
            };
            let n = (x - a + 1) as f32;
            for (k, px) in v[a..x].iter_mut().enumerate() {
                *px = palette::mix(l, r, (k + 1) as f32 / n);
            }
        }
        let mut fb = Framebuffer::new(w, 1);
        fb.px_mut().copy_from_slice(&v);
        return haze_row_skip(&fb, &[]);
    }
    // Box-blur the sampled row over 96 px (B42c). Taken per column it made
    // the haze follow every 1-px mottle and 2-px trunk in the band, which
    // streaked the far ground with vertical smears.
    // B183: the window is [x - BLUR/2, x + BLUR/2), clamped at both edges. The
    // old running sum started on [0, BLUR) and then took off pixels wrapped
    // from the *right* edge that it had never added, so every column carried a
    // constant offset (the left edge's colour minus the right edge's): the land
    // faded into a colour that was not the band's, a seam of different hue.
    const BLUR: usize = 96;
    let half = (BLUR / 2) as isize;
    let at = |i: isize| src[i.clamp(0, w as isize - 1) as usize];
    let mut out = Vec::with_capacity(w);
    let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
    for i in -half..half {
        let c = at(i);
        r += palette::r(c) as u32;
        g += palette::g(c) as u32;
        b += palette::b(c) as u32;
    }
    for x in 0..w {
        if x > 0 {
            let c = at(x as isize + half - 1);
            r += palette::r(c) as u32;
            g += palette::g(c) as u32;
            b += palette::b(c) as u32;
            let o = at(x as isize - half - 1);
            r -= palette::r(o) as u32;
            g -= palette::g(o) as u32;
            b -= palette::b(o) as u32;
        }
        // B183: no desaturation any more (B42c took 10% off because the band's
        // bottom row followed the light's saturated hue). The far plain is now
        // recoloured from the land itself (`regrade_far_plain`), so the haze
        // must land on exactly that colour, or a greyer strip shows at the line.
        let half_b = BLUR as u32 / 2;
        out.push(palette::rgb(
            ((r + half_b) / BLUR as u32) as u8,
            ((g + half_b) / BLUR as u32) as u8,
            ((b + half_b) / BLUR as u32) as u8,
        ));
    }
    out
}

/// B183/B220: what the haze fades the things that are not ground to: a wall,
/// roof or prop to the sky's air light, open water to the far water's colour.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct HazeAir {
    solid: Option<Color>,
    water: Option<Color>,
}

/// B220: one river or lake where it crosses the land line.
#[derive(Clone, Debug, PartialEq)]
struct FarSpan {
    /// Its water's columns on the first rows under the line, `[x0, x1)`.
    x0: i32,
    x1: i32,
    /// How far its middle moves along x per row *down* the map just under the
    /// line: the band carries the same course on up.
    slope: f32,
}

/// B255: the un-regraded far-plain rows of a sky band, kept so subsequent
/// light, air or weather changes can re-grade from the original backdrop.
#[derive(Clone)]
struct SkyFarStrip {
    w: usize,
    h: usize,
    y_from: usize,
    y_end: usize,
    px: Vec<Color>,
}

impl SkyFarStrip {
    fn capture(sky: &Framebuffer) -> Option<Self> {
        Self::capture_from(sky, None)
    }

    /// B302: `y_from` overrides the top of the saved strip. A coast's sea band
    /// is regraded to the map's own water, and that band is taller than the far
    /// plain's strip: the saved raw has to cover all of what the regrade paints,
    /// or every later regrade would paint on the last one's result.
    fn capture_from(sky: &Framebuffer, y_from: Option<usize>) -> Option<Self> {
        if sky.w == 0 || sky.h < 8 {
            return None;
        }
        let hy = sky.h as i32;
        let fg = crate::horizon::far_ground_h(hy).min(hy - 1).max(1);
        let y_top = hy - fg;
        let ext = (fg / 2).max(4);
        let y_from = y_from.unwrap_or((y_top - ext).max(0) as usize).min(sky.h - 1);
        let y_end = sky.h;
        let px = sky.px()[y_from * sky.w..y_end * sky.w].to_vec();
        Some(Self { w: sky.w, h: sky.h, y_from, y_end, px })
    }

    fn restore(&self, sky: &mut Framebuffer) -> bool {
        if sky.w != self.w || sky.h != self.h || self.y_end > sky.h {
            return false;
        }
        sky.px_mut()[self.y_from * self.w..self.y_end * self.w].copy_from_slice(&self.px);
        true
    }
}

/// B220: the water that leaves the map at the back.
#[derive(Clone, Debug, PartialEq)]
struct FarWater {
    /// The colour open water fades into at the land line, in this light and
    /// weather: the river's own water, a little of the sky's air in it.
    colour: Color,
    /// The water's lit colour with no air or murk (re-read with the land).
    lit: Color,
    spans: Vec<FarSpan>,
    /// The band's columns whose bottom row is painted water: the haze row
    /// skips them, so the land beside a river does not fade towards blue.
    cols: Vec<bool>,
}

struct RetintJob {
    /// B167 r2: the light this job bakes. It becomes `tint_shown` at the
    /// publish — not `self.tint`, which may already have moved again.
    tint: [f32; 3],
    lut: Box<crate::light::Lut>,
    bulbs: Vec<Color>,
    haze: Vec<f32>,
    elev: HazeElev,
    air: Vec<Color>,
    /// B183: the sky's air light, what a wall or a roof in the haze fades to
    /// (B220: and the far water, what open water fades to).
    solid_air: HazeAir,
    /// Next row to do.
    y: usize,
    /// Total CPU spent on this job so far, ms (reported at publish, B167).
    ms: f64,
    /// B167: the largest per-channel change this light step makes to the layer
    /// on screen, sampled as the rows go. A step of a level or two is invisible
    /// and is published at once; a big one (a fast pace, a weather break) is
    /// crossfaded so the frame eases instead of jumping.
    max_delta: u8,
    /// B167: per row of the layer being built, is it fully opaque? (Filled as
    /// the job goes and handed to the composite when the layer is published —
    /// the table describes the layer on screen, which the job does not touch.)
    opaque: Vec<bool>,
}

/// A shadow bake in progress (B67).
/// B207 stage 2: a flash-shadow mask being baked in slices.
const FLASH_OWN: u8 = 3;
const FLASH_BUILT: u8 = 8;
const FLASH_BAND: u8 = 16;

/// B207 r3: the most lit relights one flash may cost (one per stroke peak).
pub const FLASH_RELIGHTS: u8 = 3;

#[derive(Clone, Copy, Debug, Default)]
struct FlashHold {
    /// In a flash at all (the strike's light is above zero).
    live: bool,
    /// The level the scene is lit with (0 = dark between strokes).
    held: f32,
    /// The brightest the strike has been this flash.
    peak: f32,
    /// Lit relights spent on this flash.
    relights: u8,
}

impl FlashHold {
    /// The level to light the scene with for a strike now at `f`: lit while
    /// the strike is above about half of this flash's peak (at the level it
    /// had when it came on, or a brighter stroke's), dark below it, and no
    /// more than [`FLASH_RELIGHTS`] lit relights a flash.
    fn follow(&mut self, f: f32) -> f32 {
        if f <= 0.004 {
            *self = Self::default();
            return 0.0;
        }
        // Below this a relight is not worth a whole-frame composite.
        const FLOOR: f32 = 0.06;
        if !self.live {
            let lit = f >= FLOOR;
            *self = Self { live: true, held: if lit { f } else { 0.0 }, peak: f, relights: lit as u8 };
            return self.held;
        }
        self.peak = self.peak.max(f);
        let on = f >= (0.55 * self.peak).max(FLOOR);
        if self.held > 0.0 {
            if !on {
                self.held = 0.0;
            } else if f > self.held * 1.3 + 0.02 && self.relights < FLASH_RELIGHTS {
                self.relights += 1;
                self.held = f;
            }
        } else if on && self.relights < FLASH_RELIGHTS {
            self.relights += 1;
            self.held = f;
        }
        self.held
    }
}

/// B207 r3: one column's flash light, per class (0 lit from the sky: roofs,
/// ground, canopies; 1 a wall facing the strike; 2 a wall facing away or
/// ground in the flash's shadow): `m` lifts the pixel by a share of itself
/// (8.8 fixed point; a surface brightens in proportion to how much light it
/// already reflects, so a wall's face shading and its windows' pattern keep
/// their contrast), and `add` is a little of the flash's own blue-white on
/// top (so a near-black surface takes some light too). `sky` is how far the
/// band (the far hills and the cloud deck) is lifted towards the flash's
/// colour, 0..=256.
///
/// Stored as the pass uses it: per class, `mc` is the own-colour share
/// (`0.7 m`, 8.8) and `ml[ch]` the cold-white share of the brightness
/// (`0.3 m wc[ch]`, 8.8), so a lit channel is `v + (v mc + l ml) >> 8 + add`.
#[derive(Clone, Copy, Debug, Default)]
struct FlashCol {
    mc: [u32; 3],
    ml: [[u32; 3]; 3],
    add: [[u32; 3]; 3],
    sky: u32,
}

struct FlashJob {
    side: usize,
    /// The face plane, when this job bakes it too (once per storm).
    faces: Option<Vec<u8>>,
    caster: crate::light::Caster,
    mask: Vec<u8>,
    ceil: crate::shadow::Ceil,
    facet: usize,
    plane: Vec<u8>,
    j: usize,
    y: usize,
    spent_ms: f64,
}

struct ShadowJob {
    /// None: too weak to read.
    caster: Option<crate::light::Caster>,
    /// B269: the height field's rebuild, while it is under way.
    prep: Option<crate::shadow::FieldBuild>,
    mask: Vec<u8>,
    /// B71: shadow ceilings for walls and roofs (made when the field is whole).
    ceil: Option<crate::shadow::Ceil>,
    /// Next pitched roof whose facets are still to be shaded.
    facet: usize,
    plane: Vec<u8>,
    /// Next mask row and next screen row to bake.
    j: usize,
    y: usize,
    strength: f32,
    mult: [f32; 3],
    spent_ms: f64,
    /// Slices run and the dearest one (CITYLIVE_MOTION_TRACE only).
    slices: u32,
    worst_ms: f64,
}

/// Damage cells (D71). Every rectangle that changed is rounded out to this
/// grid and the occupied cells are merged back into row spans, so a hundred
/// walking figures cost a handful of composites rather than a hundred — and
/// never the full frame.
/// The coalescer's cell, in pixels. B61d: the cell is scaled to the frame,
/// because the cost it trades is fixed-per-span (the per-layer culls) against
/// per-pixel: a tall band merges a crowd's or a downpour's damage vertically
/// into one rectangle, which is a big win at 7040x1440 and far too coarse on a
/// 520x320 test frame (where five bands cover the whole sky). 64x32 at the test
/// frame's size, 64x60 at the owner's union.
/// B69b: coalesce the sway layer's boxes onto a fine grid (16x8 px), merged
/// into row spans. Finer than `coalesce` because a crown's moved rows are a thin
/// band: a 64x60 cell per tree was ten times the pixels that changed.
/// B87: the grid the water's moved strokes are merged onto.
const WATER_CELL: (i32, i32) = (64, 32);

/// How far (px) a moving thing's shadow can reach from it (the shadow pass culls
/// with this, and the damage boxes grow by it).
const SHADOW_REACH: i32 = 56;

/// The work [`Scene::set_tiles`] does once for all its tiles.
struct TileBatch {
    /// Where each tile's item is.
    items: std::collections::HashMap<(i32, i32), usize>,
    soft: bool,
    places: bool,
}

/// B269: how far an item may paint past its bounds (a garden tree's fringe, a prop's shade: measured,
/// 48 px leaves no pixel of a repaint different on the desktop save, 24 leaves 230).
const ITEM_OVERHANG: i32 = 64;

/// B269: what one frame spends repainting the static layer (it always finishes the rectangle it is on).
const FLUSH_BUDGET_MS: f64 = 8.0;
/// A piece that takes longer than this is followed by half a piece.
const FLUSH_SLOW_MS: f64 = 18.0;

/// Cut the first piece of a spread flush in two, across its longer side.
fn halve_first(rects: &mut Vec<Rect>) {
    let Some(&r) = rects.first() else { return };
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    if w.max(h) < 128 {
        return;
    }
    let (a, b) = if w >= h {
        (Rect::new(r.x0, r.y0, r.x0 + w / 2, r.y1), Rect::new(r.x0 + w / 2, r.y0, r.x1, r.y1))
    } else {
        (Rect::new(r.x0, r.y0, r.x1, r.y0 + h / 2), Rect::new(r.x0, r.y0 + h / 2, r.x1, r.y1))
    };
    rects.splice(0..1, [a, b]);
}

/// B269: how far a turbine's mast stands above its tile, with its lamp.
const MAST_REACH: i32 = crate::tech::TURBINE_H + 24;

/// How far a pole's wires run sideways (they reach the next pole, up to six tiles on).
fn wire_reach() -> i32 {
    7 * map::iso_consts::half_w()
}

/// The box of the technology on a tile that stands out of it further than [`ITEM_OVERHANG`]: without it a
/// small repaint leaves out the top of a turbine or the far end of a wire.
fn tech_bounds(tech: &crate::tech::TechKey, x: i32, y: i32, b: &Rect) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    if tech.turbines.contains(&(x, y)) {
        out = Some(Rect::new(b.x0 - 8, b.y0 - MAST_REACH, b.x1 + 8, b.y1));
    }
    if tech.poles.contains(&(x, y)) {
        let w = Rect::new(b.x0 - wire_reach(), b.y0 - ITEM_OVERHANG, b.x1 + wire_reach(), b.y1 + wire_reach() / 2 + ITEM_OVERHANG);
        out = Some(out.map_or(w, |o| o.union(&w)));
    }
    out
}

/// Cut a rectangle of the static layer into pieces small enough to be one step of a flush.
fn flush_chunks_of(r: Rect) -> Vec<Rect> {
    const W: i32 = 256;
    const H: i32 = 160;
    if r.is_empty() || (r.width() as i32 <= W * 3 / 2 && r.height() as i32 <= H * 3 / 2) {
        return vec![r];
    }
    let mut out = Vec::new();
    let mut y = r.y0;
    while y < r.y1 {
        let mut x = r.x0;
        while x < r.x1 {
            out.push(Rect::new(x, y, (x + W).min(r.x1), (y + H).min(r.y1)));
            x += W;
        }
        y += H;
    }
    out
}

/// The height an actor's shadow is drawn from, so it is no longer than [`SHADOW_REACH`] px.
fn shadow_cap(sh: &crate::light::ActorShadow, h: f32) -> f32 {
    let kx = (sh.dx - sh.dy) * map::iso_consts::half_w() as f32;
    let ky = (sh.dx + sh.dy) * map::iso_consts::half_h() as f32;
    let per_px = (kx * kx + ky * ky).sqrt();
    if per_px > 1e-3 { h.min(SHADOW_REACH as f32 / per_px) } else { h }
}

/// A mover's shadow: half its footprint in tiles, and the height it is thrown from.
fn mover_foot(m: &crate::rail::Body) -> (f32, f32, f32) {
    if m.kind != crate::rail::Kind::Train {
        return (0.5, 0.16, 16.0);
    }
    // B182: a unit's footprint along its own heading.
    let (l, w) = (m.car.model.len() * 0.5, 0.17);
    // An axis box round a turned car: shrink it on the diagonal, where
    // the box is mostly empty corners.
    let diag = 1.0 - 0.7 * m.dir.0.abs().min(m.dir.1.abs());
    ((m.dir.0.abs() * l + m.dir.1.abs() * w) * diag, (m.dir.1.abs() * l + m.dir.0.abs() * w) * diag, 18.0)
}

/// B174: how far a mover's swept footprint reaches from its anchor, on top of
/// the shadow's offset (a tram's half-tile body: 1 tile x 32 px + 3).
const SHADOW_FOOT: i32 = 36;

fn fine_spans(rects: &[Rect], frame: Rect) -> Vec<Rect> {
    grid_spans(rects, frame, 16, 6)
}

/// `fine_spans` on a grid of `CW` x `CH` cells.
fn grid_spans(rects: &[Rect], frame: Rect, cw: i32, ch: i32) -> Vec<Rect> {
    let cols = ((frame.x1 - frame.x0) + cw - 1) / cw;
    let rows = ((frame.y1 - frame.y0) + ch - 1) / ch;
    if cols <= 0 || rows <= 0 {
        return Vec::new();
    }
    let mut bits = vec![false; (cols * rows) as usize];
    for r in rects {
        let r = r.intersect(&frame);
        if r.is_empty() {
            continue;
        }
        let (c0, c1) = ((r.x0 - frame.x0) / cw, (r.x1 - 1 - frame.x0) / cw);
        let (r0, r1) = ((r.y0 - frame.y0) / ch, (r.y1 - 1 - frame.y0) / ch);
        for y in r0..=r1 {
            let row = (y * cols) as usize;
            bits[row + c0 as usize..=row + c1 as usize].fill(true);
        }
    }
    let mut out = Vec::new();
    for y in 0..rows {
        let row = (y * cols) as usize;
        let mut x = 0;
        while x < cols {
            if !bits[row + x as usize] {
                x += 1;
                continue;
            }
            let start = x;
            while x < cols && bits[row + x as usize] {
                x += 1;
            }
            out.push(Rect::new(
                frame.x0 + start * cw,
                frame.y0 + y * ch,
                (frame.x0 + x * cw).min(frame.x1),
                (frame.y0 + (y + 1) * ch).min(frame.y1),
            ));
        }
    }
    out
}

fn cell_w(frame: Rect) -> i32 {
    ((frame.x1 - frame.x0) / 110).clamp(48, 128)
}

fn cell_h(frame: Rect) -> i32 {
    ((frame.y1 - frame.y0) / 24).clamp(32, 96)
}

fn coalesce(rects: &[Rect], frame: Rect) -> Vec<Rect> {
    let (cw, ch) = (cell_w(frame), cell_h(frame));
    let cols = (((frame.x1 - frame.x0) + cw - 1) / cw).max(1) as usize;
    let rows = (((frame.y1 - frame.y0) + ch - 1) / ch).max(1) as usize;
    let mut bits = vec![false; cols * rows];
    for r in rects {
        if r.is_empty() {
            continue;
        }
        let c0 = ((r.x0 - frame.x0) / cw).clamp(0, cols as i32 - 1) as usize;
        let c1 = ((r.x1 - 1 - frame.x0) / cw).clamp(0, cols as i32 - 1) as usize;
        let r0 = ((r.y0 - frame.y0) / ch).clamp(0, rows as i32 - 1) as usize;
        let r1 = ((r.y1 - 1 - frame.y0) / ch).clamp(0, rows as i32 - 1) as usize;
        for y in r0..=r1 {
            let row = y * cols;
            for c in bits[row + c0..=row + c1].iter_mut() {
                *c = true;
            }
        }
    }
    // B84 r2: a run of touched cells used to be one rectangle per row band —
    // a *full-width* span, because the run was taken to the frame's edge. A
    // scattered rush hour (a hundred figures and cars over the whole city)
    // therefore damaged 29 % of the frame for 3 % of its pixels. Instead each
    // run is extended downwards for as long as the same cells stay touched, so
    // a figure's box is one small rectangle and a street of them is one per
    // row band, not one across the width.
    let mut out = Vec::with_capacity(96);
    for y in 0..rows {
        let mut x = 0;
        while x < cols {
            if !bits[y * cols + x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < cols && bits[y * cols + x] {
                x += 1;
            }
            let (c0, c1) = (start, x);
            let mut y1 = y + 1;
            while y1 < rows {
                let row = y1 * cols;
                if (c0..c1).all(|c| bits[row + c]) {
                    y1 += 1;
                } else {
                    break;
                }
            }
            for yy in y..y1 {
                let row = yy * cols;
                for c in c0..c1 {
                    bits[row + c] = false;
                }
            }
            out.push(Rect::new(
                frame.x0 + c0 as i32 * cw,
                frame.y0 + y as i32 * ch,
                (frame.x0 + c1 as i32 * cw).min(frame.x1),
                (frame.y0 + y1 as i32 * ch).min(frame.y1),
            ));
        }
    }
    // Many scattered cells (a lake's animated tiles, a crowd) can give more
    // small boxes than the composite wants to pay the per-rectangle cost for.
    // Past the cap, take the row spans instead: fewer rectangles, more area,
    // and never the full-frame fallback.
    if out.len() > MAX_BOXES {
        return row_spans(&bits_reset(rects, frame, cols, rows, cw, ch), cols, rows, cw, ch, frame);
    }
    out
}

/// The box cap (B84 r2): beyond this the per-rectangle cost outweighs the area
/// the small boxes save.
const MAX_BOXES: usize = 192;

/// The same cell map the coalescer built, rebuilt from the rectangles (the
/// boxes pass consumes it).
fn bits_reset(rects: &[Rect], frame: Rect, cols: usize, rows: usize, cw: i32, ch: i32) -> Vec<bool> {
    let mut bits = vec![false; cols * rows];
    for r in rects {
        if r.is_empty() {
            continue;
        }
        let c0 = ((r.x0 - frame.x0) / cw).clamp(0, cols as i32 - 1) as usize;
        let c1 = ((r.x1 - 1 - frame.x0) / cw).clamp(0, cols as i32 - 1) as usize;
        let r0 = ((r.y0 - frame.y0) / ch).clamp(0, rows as i32 - 1) as usize;
        let r1 = ((r.y1 - 1 - frame.y0) / ch).clamp(0, rows as i32 - 1) as usize;
        for y in r0..=r1 {
            let row = y * cols;
            for c in bits[row + c0..=row + c1].iter_mut() {
                *c = true;
            }
        }
    }
    bits
}

/// One rectangle per touched run of cells, widened to the frame's edges — the
/// B61 behaviour, kept for the case where the boxes would be too many.
fn row_spans(bits: &[bool], cols: usize, rows: usize, cw: i32, ch: i32, frame: Rect) -> Vec<Rect> {
    let mut out = Vec::with_capacity(64);
    for y in 0..rows {
        let row = y * cols;
        let mut x = 0;
        while x < cols {
            if !bits[row + x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < cols && bits[row + x] {
                x += 1;
            }
            out.push(Rect::new(
                frame.x0 + start as i32 * cw,
                frame.y0 + y as i32 * ch,
                (frame.x0 + x as i32 * cw).min(frame.x1),
                (frame.y0 + (y as i32 + 1) * ch).min(frame.y1),
            ));
        }
    }
    out
}

/// Is one full-frame composite cheaper than this list? (D71: the answer is
/// "no" for the ordinary animated frame, which is the whole point.)
fn areas_too_big(spans: &[Rect], frame: Rect, cost: i64) -> bool {
    // B101: judged by what the composite would pay (area plus a fixed cost per
    // rectangle), against what the whole frame costs: past 80 % of it a full
    // composite is the cheaper and simpler frame.
    let area: i64 = spans
        .iter()
        .map(|r| (r.x1 - r.x0).max(0) as i64 * (r.y1 - r.y0).max(0) as i64)
        .sum();
    let all = frame.x1 as i64 * frame.y1 as i64;
    (area + spans.len() as i64 * cost) * 10 > all * 8
}

/// B101: the fixed cost of one damage rectangle, in pixels (see `rect_cost`).
pub const RECT_COST_PX: i64 = 1000;

/// B101: merge damage boxes by what the composite will pay for them. A box
/// costs `cost + area` pixels; two boxes become their union when that is no
/// dearer than the pair. Sparse boxes stay apart (a union of two far ones is
/// all empty space, so nothing chains into a frame-wide box), and a dense
/// cluster (hundreds of stroke boxes in a lake, a street of cars) collapses to
/// a few rectangles instead of paying the fixed cost hundreds of times.
///
/// Boxes are binned into 256 px columns by their centre and swept top to
/// bottom against the next few in the column, twice (a merged box can reach a
/// neighbour it could not before).
pub fn merge_by_cost(mut rects: Vec<Rect>, cost: i64) -> Vec<Rect> {
    if rects.len() < 2 {
        return rects;
    }
    const COL: i32 = 256;
    const WINDOW: usize = 24;
    let cols = rects.iter().map(|r| ((r.x0 + r.x1) / 2).max(0) / COL).max().unwrap_or(0) as usize + 1;
    let mut bins: Vec<Vec<Rect>> = vec![Vec::new(); cols];
    for r in rects.drain(..) {
        bins[(((r.x0 + r.x1) / 2).max(0) / COL) as usize].push(r);
    }
    let area = |r: &Rect| (r.x1 - r.x0).max(0) as i64 * (r.y1 - r.y0).max(0) as i64;
    let mut out = Vec::new();
    for mut bin in bins {
        for _pass in 0..2 {
            if bin.len() < 2 {
                break;
            }
            bin.sort_unstable_by_key(|r| (r.y0, r.x0));
            let mut merged_any = false;
            let mut i = 0;
            while i < bin.len() {
                let mut j = i + 1;
                while j < bin.len() && j <= i + WINDOW {
                    let (a, b) = (bin[i], bin[j]);
                    let u = a.union(&b);
                    if area(&u) <= area(&a) + area(&b) + cost {
                        bin[i] = u;
                        bin.swap_remove(j);
                        merged_any = true;
                        // `swap_remove` moved the last box into `j`: look at it
                        // again, the window is still in order enough.
                        continue;
                    }
                    j += 1;
                }
                i += 1;
            }
            if !merged_any {
                break;
            }
        }
        out.extend(bin);
    }
    out
}

/// The active caster's ground direction, for the "has the light moved enough to
/// re-bake?" test. `None` when nothing is casting.
fn caster_key(ls: &LightState) -> Option<(f32, f32, f32)> {
    ls.caster().map(|c| (c.toward.0, c.toward.1, c.alt))
}

/// One static-layer pixel through the ambient light (B45c). Solid features
/// (park lots, plazas, walls, roofs) are tinted like the ground: B42b only
/// meant them to skip the distance haze, but the old branch also skipped the
/// light, so parks and plazas stayed noon-bright at night. Alpha-0xFE kit
/// lights and lit windows stay emissive; the solid tag is dropped.
///
/// B58b item 7: a pure multiply drove every material to the *same* blue at
/// night, so a brick terrace, a concrete tower and a wooden barn came out as one
/// navy mass. A fifth of the material's own colour is kept on top of the
/// moonlight, which is how a real night keeps its materials: the sky tints
/// everything, but brick still reads red-brown and slate still reads grey.
/// B165: a lit window no longer stamps a 3-row warm bar on the wall below it
/// (read as dithered streaks on towers); street-level light is the lamps' and
/// the shop fronts' pools instead.
const WINDOW_SPILL: bool = false;

pub(crate) fn night_pixel(s: Color, lut: &crate::light::Lut, bulbs: &[Color]) -> Color {
    if s == TRANSPARENT {
        return TRANSPARENT;
    }
    let a = crate::palette::alpha(s);
    let opaque = crate::palette::with_alpha(s, 0xFF);
    // B109c item 4: a construction frame's steel is dark at night — a silhouette
    // with its work lights on — not the pale grey a lit concrete deck leaves and
    // not a lattice of ghosts hanging over the town. Day is untouched: this
    // branch is only read by the night grade.
    // Only at night: by day a tagged pixel must render exactly as it always did
    // (the same grade, the same haze, and the same cut at the horizon line).
    let night = lut[0][255] < 128;
    if night && a == crate::framebuffer::TAG_SITE_STEEL {
        return crate::palette::with_alpha(
            crate::palette::rgb(
                (crate::palette::r(opaque) as f32 * 0.16) as u8,
                (crate::palette::g(opaque) as f32 * 0.17) as u8,
                (crate::palette::b(opaque) as f32 * 0.22) as u8,
            ),
            a,
        );
    }
    if night && a == crate::framebuffer::TAG_WORK_LIGHT {
        return crate::palette::with_alpha(glow_bulb(), a);
    }
    if a == 0xFE || opaque == pal::WINDOW_LIT || opaque == pal::LAMP_GLOW || bulbs.contains(&opaque) {
        return opaque;
    }
    let lit = crate::light::apply(opaque, lut);
    // How much of the material survives the moonlight: a little, and less when
    // the night is very dark (so a moonless night still reads as night).
    let mut keep = 0.10 + 0.16 * (1.0 - crate::palette::r(lit) as f32 / 120.0).clamp(0.0, 1.0);
    // B298: a look may let a wall keep more of its own material at night (its
    // ambient floor), so it reads as brick, paint or glass, not a grey block.
    let look = crate::look::params();
    let wall = a == crate::framebuffer::TAG_BUILT;
    if night && wall {
        keep += look.wall_keep;
    }
    let mut out = crate::palette::mix(lit, opaque, keep);
    // B99d: a warm hour must not repaint the snow. A bright, nearly neutral
    // surface (snow, ice, white paint, concrete) is lit by this hour's light —
    // it dims with it — but it does not take its colour *cast*. The flat
    // multiply turned a tundra's snow peach at 16:30 and every white wall cream.
    // Such a surface is pulled back towards a neutral version of itself (its own
    // colour at the hour's luminance), in proportion to how warm the hour is: no
    // change at noon, a continuous fade through dusk, and coloured walls, brick
    // and grass keep their cast.
    let warm = (lut[0][255] as f32 - lut[2][255] as f32) / 255.0;
    if warm > 0.04 {
        let (r, g, b) = (
            crate::palette::r(opaque) as f32,
            crate::palette::g(opaque) as f32,
            crate::palette::b(opaque) as f32,
        );
        let sat = (r.max(g).max(b) - r.min(g).min(b)) / 255.0;
        let lum0 = (0.30 * r + 0.59 * g + 0.11 * b) / 255.0;
        if sat < 0.20 && lum0 > 0.62 {
            let lum_t = (0.2126 * lut[0][255] as f32
                + 0.7152 * lut[1][255] as f32
                + 0.0722 * lut[2][255] as f32)
                / 255.0;
            let neut = crate::palette::rgb(
                (r * lum_t).min(255.0) as u8,
                (g * lum_t).min(255.0) as u8,
                (b * lum_t).min(255.0) as u8,
            );
            let f = ((warm - 0.04) / 0.26).clamp(0.0, 1.0);
            out = crate::palette::mix(out, neut, f * 0.85);
        }
    }
    // B64: a pale surface (concrete lot, plaza paving, light wall) kept its
    // albedo advantage under the moon and glowed lavender next to the dark
    // ground. At night, bright materials give back up to half their
    // brightness; by day (`dark` = 0) nothing changes, and the ramp follows
    // the ambient continuously so dusk and dawn cannot pop.
    let dark = ((0.6 - lut[1][255] as f32 / 255.0) / 0.4).clamp(0.0, 1.0);
    if dark > 0.0 {
        let lum = (0.30 * crate::palette::r(opaque) as f32
            + 0.59 * crate::palette::g(opaque) as f32
            + 0.11 * crate::palette::b(opaque) as f32)
            / 255.0;
        let pale = ((lum - 0.39) / 0.39).clamp(0.0, 1.0);
        let give = if wall { look.pale_give } else { 0.5 };
        let mut f = 1.0 - give * dark * pale;
        // A painted fountain or park pond (saturated cyan-blue, drawn into the
        // ground like a pavement) is still water: it goes dark like the lakes,
        // not a lit cyan disc on a dark lawn.
        let (pr, pg, pb) = (
            crate::palette::r(opaque) as i32,
            crate::palette::g(opaque) as i32,
            crate::palette::b(opaque) as i32,
        );
        let water_like = pb - pr > 60 && pg - pr > 25 && pb > 120;
        if water_like {
            f *= 1.0 - 0.45 * dark;
        }
        out = crate::palette::shade(out, f);
        if water_like && dark > 0.0 {
            // B99d: and it stays *water*. The flat darkening left a park pond or
            // a fountain basin a black hole in the lawn; the sea keeps its dark
            // blue at night (see `water_px`), so a painted basin does too.
            let night_water = crate::palette::rgb(0x1a, 0x28, 0x48);
            out = crate::palette::mix(out, night_water, 0.62 * dark);
        }
    }
    crate::palette::with_alpha(out, 0xFF)
}

#[cfg(test)]
mod tests {
    /// B162: the one shared per-pixel tint: a fully hazed pixel above the land line is nothing
    /// (the sea/sky shows), a wall is never hazed past half way, ground below the line is.
    #[test]
    fn retint_px_clears_fully_hazed_sky_rows_and_caps_walls() {
        let lut = crate::light::lut([1.0, 1.0, 1.0]);
        let air = palette::rgb(90, 130, 190);
        let wall = crate::palette::with_alpha(palette::rgb(200, 60, 40), crate::framebuffer::TAG_BUILT);
        let grass = crate::palette::with_alpha(palette::rgb(60, 160, 60), 0xFF);
        let go = |s: Color, amount: f32, sky: bool| {
            retint_px(s, Some(0), &lut, &[], amount, Some(air), HazeAir::default(), 0.0, 0, 0.0, 0.0, false, sky)
        };
        assert_eq!(go(grass, 1.0, true), TRANSPARENT, "fully hazed ground above the line is the backdrop");
        assert_ne!(go(grass, 1.0, false), TRANSPARENT);
        let w = go(wall, 1.0, true);
        assert_ne!(w, TRANSPARENT, "a wall above the line is never erased");
        assert_ne!(w & 0xFFFFFF, air & 0xFFFFFF, "a wall is never a flat air-coloured block");
    }

    /// B250: a back-row tower's lit pane (0xFE) and a frame's steel are part of
    /// the wall: fully hazed above the land line they stay (capped like the
    /// wall), where they used to be erased and left the tower see-through. A
    /// lit patch of ground (a lamp pool, odd key) still goes with the ground.
    #[test]
    fn retint_px_keeps_a_towers_lit_panes_above_the_line() {
        let lut = crate::light::lut([1.0, 1.0, 1.0]);
        let air = palette::rgb(90, 130, 190);
        let go = |s: Color, key: u16| {
            retint_px(s, Some(key), &lut, &[], 1.0, Some(air), HazeAir::default(), 0.0, 0, 0.0, 0.0, false, true)
        };
        let pane = crate::palette::with_alpha(palette::rgb(240, 170, 80), 0xFE);
        let steel = crate::palette::with_alpha(palette::rgb(90, 96, 104), crate::framebuffer::TAG_SITE_STEEL);
        for (name, px) in [("lit pane", pane), ("frame steel", steel)] {
            let c = go(px, 208);
            assert_ne!(c, TRANSPARENT, "a tower's {name} above the line is never erased");
            assert_ne!(c & 0xFFFFFF, air & 0xFFFFFF, "a tower's {name} is never flat air");
        }
        assert_eq!(go(pane, 209), TRANSPARENT, "a lit patch of ground above the line is the backdrop");
    }

    use super::*;

    /// B42d: the far-floor fill must never come out as 1-px vertical stripes.
    ///
    /// the owner's 1080-tall output came up as "one flat colour per column" from the
    /// horizon down. The fill used to lay the sky band's *raw* bottom row under
    /// every land row, so any uncovered patch became columns of the `Fields`
    /// treatment (wheat/plough/pasture). It now uses the 96-px blurred horizon
    /// colour: a striped sky row must come out smooth.
    #[test]
    fn far_floor_fill_cannot_stripe() {
        let (w, h) = (640usize, 360usize);
        let mut scene = Scene::new_with_sky(
            SceneConfig {
                width: w,
                height: h,
                seed: 7,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            },
            0.30,
        );
        // A sky whose bottom row alternates four saturated colours: the worst
        // case a `Fields` horizon can hand us.
        let stripe = [
            palette::rgb(214, 186, 96),
            palette::rgb(150, 108, 62),
            palette::rgb(96, 134, 74),
            palette::rgb(196, 122, 58),
        ];
        let sky_h = scene.sky_height();
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                sky.px_mut()[y * w + x] = stripe[x % 4];
            }
        }
        scene.set_sky(sky);
        // No ground at all: the far floor is what the whole land area shows
        // (B69: and no swaying trees over it either).
        scene.set_tree_sway(false);
        scene.static_layer.clear(TRANSPARENT);
        scene.tinted_static.clear(TRANSPARENT);
        let mut fb = Framebuffer::new(w, h);
        scene.composite(&mut fb);

        // The land rows are now the blurred horizon colour: neighbouring columns
        // differ by at most a few units, instead of jumping between the stripes.
        let mut worst = 0i32;
        for y in (sky_h + 8)..h {
            for x in 1..w {
                let a = fb.px()[y * w + x];
                let b = fb.px()[y * w + x - 1];
                for shift in [16, 8, 0] {
                    let d = ((a >> shift) & 0xff) as i32 - ((b >> shift) & 0xff) as i32;
                    worst = worst.max(d.abs());
                }
            }
        }
        if worst > 8 {
            for x in 0..12 {
                eprintln!(
                    "x {x}: haze {:06x} fb {:06x} sky {:06x}",
                    scene.haze_row[x],
                    fb.px()[(sky_h + 8) * w + x],
                    scene.sky.px()[(sky_h - 1) * w + x]
                );
            }
        }
        assert!(
            worst <= 8,
            "uncovered land stripes by {worst} per column step (the raw sky row is back)"
        );
        // And the raw row really would have failed this: it alternates by >100.
        let mut raw = 0i32;
        for x in 1..w {
            let a = stripe[x % 4];
            let b = stripe[(x - 1) % 4];
            for shift in [16, 8, 0] {
                raw = raw.max((((a >> shift) & 0xff) as i32 - ((b >> shift) & 0xff) as i32).abs());
            }
        }
        assert!(raw >= 90, "the test's own stripes must be harsh ({raw})");
    }

    /// B26d item 1: a villager outside the framebuffer cannot change a pixel, so
    /// it must not be counted as "walkers live" (that count decided the 6 fps
    /// wake, and waking for invisible figures is what cost the owner 3 % of a core).
    #[test]
    fn offscreen_walkers_are_dropped() {
        let mut s = Scene::new(SceneConfig {
            width: 480,
            height: 270,
            seed: 7,
            mode: SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        });
        // A tile inside the frame and one far outside it.
        let (mut inside, mut outside) = ((0, 0), (-50, -50));
        for y in 0..s.map.h {
            for x in 0..s.map.w {
                if s.is_visible(x, y) {
                    inside = (x, y);
                } else {
                    outside = (x, y);
                }
            }
        }
        s.set_walkers(vec![
            (inside.0 as f32 + 0.5, inside.1 as f32 + 0.5, 0),
            (outside.0 as f32 + 0.5, outside.1 as f32 + 0.5, 1),
        ]);
        assert_eq!(s.walker_count(), 1, "only the visible villager counts");
        assert_eq!(s.walkers_snapshot().len(), 1);
    }

    /// B87: a daylight scene with as much water on screen as 40 seeds offer.
    fn water_heavy_scene() -> Scene {
        let mut best: Option<(usize, u64)> = None;
        for seed in 1..=40u64 {
            let mut scene = Scene::new(SceneConfig {
                width: 960,
                height: 540,
                seed,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            });
            scene.set_light([1.0, 0.99, 0.98], 0.0);
            scene.set_water_brightness(1.0);
            scene.set_water_anim(true);
            if scene.has_dirty() {
                scene.flush_dirty();
            }
            let n = scene.visible_water();
            if n < 30 {
                continue;
            }
            // B302: a seed whose water the frame shows but the water layer does
            // not animate (frozen, or all of it in the haze rows, where the
            // compositor skips the strokes) cannot test a tick's damage: the
            // land mix moved which seed that is.
            let mut fb = Framebuffer::new(960, 540);
            scene.composite(&mut fb);
            let _ = scene.take_pending();
            scene.animate_water(0.2);
            if scene.take_pending().is_none() {
                continue;
            }
            if best.map_or(true, |(m, _)| n > m) {
                best = Some((n, seed));
            }
        }
        // The probe ticked the scenes it looked at, so the winner is built again
        // fresh: the test's first tick is the first tick.
        let seed = best.expect("a seed with water on screen that animates").1;
        let mut scene = Scene::new(SceneConfig {
            width: 960,
            height: 540,
            seed,
            mode: SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        });
        scene.set_light([1.0, 0.99, 0.98], 0.0);
        scene.set_water_brightness(1.0);
        scene.set_water_anim(true);
        if scene.has_dirty() {
            scene.flush_dirty();
        }
        scene
    }

    /// B87: the water tick damages the strokes that moved, not the water. On
    /// the most watery of 40 seeds, a 30 fps tick (0.2 of a phase) must damage
    /// well under half the frame (40 % worst, 30 % mean at this test's small size, where the 64x32 cells are coarse) (before B87 it was every water tile's whole
    /// row run).
    #[test]
    fn a_water_tick_damage_stays_under_a_pixel_budget() {
        let mut scene = water_heavy_scene();
        assert!(scene.visible_water() >= 30, "no watery seed");
        let mut fb = Framebuffer::new(960, 540);
        scene.composite(&mut fb);
        let _ = scene.take_pending();
        // The first tick after a look change damages every water tile (it
        // learns the strokes); the budget is for the ticks that follow.
        scene.animate_water(0.2);
        for r in scene.take_pending().expect("first tick") {
            scene.composite_rect(&mut fb, r);
        }
        let frame = 960i64 * 540;
        let mut worst = 0i64;
        let mut total = 0i64;
        let ticks = 60;
        for i in 1..=ticks {
            scene.animate_water(0.2 + i as f32 * 0.2);
            let rects = scene.take_pending().expect("water damage, never the full-frame fallback");
            let area: i64 = rects.iter().map(|r| r.area()).sum();
            worst = worst.max(area);
            total += area;
            for r in &rects {
                scene.composite_rect(&mut fb, *r);
            }
        }
        let mean = total as f64 / ticks as f64;
        assert!(
            worst * 100 / frame <= 40,
            "a water tick damaged {} % of the frame at worst",
            worst * 100 / frame
        );
        assert!(mean * 100.0 / (frame as f64) < 30.0, "mean damage {:.1} %", mean * 100.0 / frame as f64);
    }

    /// B87: the animated frame is the full recomposite of the same phase, pixel
    /// for pixel: no stale ripple, no trail. Four seeds, three seconds of 30 fps
    /// ticks across the wrap of the phase, plus a dusk step that moves the
    /// ripples' colour.
    #[test]
    fn an_animated_water_frame_equals_a_full_recomposite() {
        for seed in [3u64, 7, 12, 21] {
            let mut scene = Scene::new(SceneConfig {
                width: 960,
                height: 540,
                seed,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            });
            scene.set_light([1.0, 0.99, 0.98], 0.0);
            scene.set_water_brightness(1.0);
            scene.set_water_anim(true);
            if scene.has_dirty() {
                scene.flush_dirty();
            }
            let mut inc = Framebuffer::new(960, 540);
            let mut full = Framebuffer::new(960, 540);
            scene.composite(&mut inc);
            let _ = scene.take_pending();
            for i in 1..=90 {
                if i == 60 {
                    scene.set_water_brightness(0.7);
                }
                scene.animate_water(i as f32 * 0.2);
                match scene.take_pending() {
                    None => scene.composite(&mut inc),
                    Some(rects) => {
                        for r in rects {
                            scene.composite_rect(&mut inc, r);
                        }
                    }
                }
                scene.composite(&mut full);
                let bad = inc.px().iter().zip(full.px()).filter(|(a, b)| a != b).count();
                assert_eq!(bad, 0, "seed {seed}, tick {i}: {bad} pixels differ from a full recomposite");
            }
        }
    }

    /// B171: a dirty-rect repaint of any box over water (rivers with their
    /// curved streaks and eddies, lakes, sea) is the full repaint's pixels:
    /// 40 random rectangles on the most watery scene, mid-animation.
    #[test]
    fn a_partial_redraw_over_water_equals_the_full_redraw() {
        let mut scene = water_heavy_scene();
        let (w, h) = (960usize, 540usize);
        scene.animate_water(37.3);
        let _ = scene.take_pending();
        // `part` shows phase 37.3; the scene then moves on to phase 52.0.
        let mut part = Framebuffer::new(w, h);
        scene.composite(&mut part);
        scene.animate_water(52.0);
        let _ = scene.take_pending();
        let mut full = Framebuffer::new(w, h);
        scene.composite(&mut full);
        let mut rng = 0x9E37_79B9u32;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng
        };
        let water: Vec<(i32, i32)> = scene.water_px().iter().map(|&(_, _, sx, sy)| (sx, sy)).collect();
        assert!(!water.is_empty());
        for _ in 0..40 {
            let (cx, cy) = water[(next() as usize) % water.len()];
            let (bw, bh) = (8 + (next() % 150) as i32, 8 + (next() % 90) as i32);
            let r = Rect::new(
                (cx - bw / 2).clamp(0, w as i32 - 1),
                (cy - bh / 2).clamp(0, h as i32 - 1),
                (cx + bw / 2).clamp(1, w as i32),
                (cy + bh / 2).clamp(1, h as i32),
            );
            if r.is_empty() {
                continue;
            }
            scene.composite_rect(&mut part, r);
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    assert_eq!(
                        part.px()[y as usize * w + x as usize],
                        full.px()[y as usize * w + x as usize],
                        "pixel ({x},{y}) of {r:?} differs between the partial and the full repaint"
                    );
                }
            }
        }
    }

    /// The wallpaper's idle rule (H23/B26): at night, with no villagers and with
    /// the water highlight faded out, 60 s of ticks must queue **no** composite.
    #[test]
    fn idle_night_scene_never_composites() {
        let mut scene = Scene::new(SceneConfig {
            width: 480,
            height: 270,
            seed: 7,
            mode: SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        });
        // Night light, and the water animation at its night brightness.
        scene.set_light([0.18, 0.24, 0.62], 1.0);
        scene.set_water_brightness(0.05);
        scene.set_water_anim(true);
        scene.set_walkers(Vec::new());
        if scene.has_dirty() {
            scene.flush_dirty();
        }
        let mut fb = Framebuffer::new(480, 270);
        scene.composite(&mut fb);
        let mut composites = 0;
        // 60 s at the 6 fps tick.
        for i in 0..360u32 {
            let mut tick = false;
            if scene.has_dirty() {
                scene.flush_dirty();
                tick = true;
            }
            let ws = Vec::new();
            if ws != scene.walkers_snapshot() {
                scene.set_walkers(ws);
                tick = true;
            }
            if scene.visible_water() > 0 && scene.animate_water(i as f32) > 0 {
                tick = true;
            }
            if tick {
                composites += 1;
                scene.composite(&mut fb);
            }
        }
        assert_eq!(composites, 0, "{composites} needless composites over 60 s");
    }

    /// B61: a daylight water tick must queue a composite of the water it just
    /// animated. The 4x4 damage blocks were built from the block's `(x0,y0)` and
    /// `(x0+4,y0+4)` corners, which land on the same screen x in this
    /// projection, so every rectangle was zero pixels wide, `mark_rect` dropped
    /// it, and the water overlay was never recomposited at all.
    #[test]
    fn a_daylight_water_tick_damages_the_water_it_animates() {
        let mut found = None;
        for seed in 1..=40u64 {
            let mut scene = Scene::new(SceneConfig {
                width: 960,
                height: 540,
                seed,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            });
            scene.set_light([1.0, 0.99, 0.98], 0.0);
            scene.set_water_brightness(1.0);
            scene.set_water_anim(true);
            if scene.has_dirty() {
                scene.flush_dirty();
            }
            let mut fb = Framebuffer::new(960, 540);
            scene.composite(&mut fb);
            let _ = scene.take_pending();
            if scene.visible_water() >= 4 {
                found = Some(scene);
                break;
            }
        }
        let mut scene = found.expect("no seed with water on screen in 40 tries");
        let blocks = scene.animate_water(1.0);
        assert!(blocks > 0, "the tick reported no water blocks");
        let rects = scene
            .take_pending()
            .expect("water damage, not the full-frame fallback");
        assert!(!rects.is_empty(), "the water tick queued no composite at all");
        for r in &rects {
            assert!(
                (r.x1 - r.x0) > 0 && (r.y1 - r.y0) > 0,
                "a water damage rectangle has no area: {r:?}"
            );
        }
        let area: i64 = rects.iter().map(|r| r.area()).sum();
        assert!(area > 0);
    }

    fn small(mode: SceneMode) -> Scene {
        Scene::new(SceneConfig {
            width: 960,
            height: 540,
            seed: 3,
            mode,
            cars: 40,
            peds: 60,
            buildings: 40,
            rain: false,
        })
    }

    #[test]
    fn empty_scene_has_no_actors_or_buildings() {
        let s = small(SceneMode::Empty);
        assert!(s.buildings.is_empty());
        assert!(s.life.is_empty());
        assert!(s.map.count_trees() > 0);
    }

    /// B105 item 1: the highway may not be painted above the land line.
    ///
    /// The road that leaves the map is drawn on the back rows of the map, whose
    /// ground reaches into the sky band. A lane is [`TAG_BUILT`] like a wall (it
    /// keeps its colour instead of taking the land's haze), so the horizon mask
    /// used to keep it as an "upstand": the highway ran on over the far ridges
    /// and into the sky. Only a wall or a roof (an *even* painter key) stands up
    /// past the land line now; a lane goes with the ground under it.
    #[test]
    fn no_lane_pixels_above_the_land_line() {
        let (w, h) = (320usize, 240usize);
        let mut scene = Scene::new_with_sky(
            SceneConfig {
                width: w,
                height: h,
                seed: 7,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            },
            0.30,
        );
        let sky_h = scene.sky_height();
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                sky.px_mut()[y * w + x] = palette::rgb(40, 60, 110);
            }
        }
        scene.set_sky(sky);
        scene.set_tree_sway(false);
        // Three coloured pixels in the sky band, each the thing that decides
        // what may be painted there:
        let y = (sky_h - 20) as usize;
        let asphalt = palette::rgb(70, 70, 76);
        let wall = palette::rgb(200, 90, 90);
        let canopy = palette::rgb(40, 160, 60);
        let lane_x = 100usize;
        let wall_x = 101usize;
        let canopy_x = 102usize;
        {
            let px = scene.static_layer.px_mut();
            px[y * w + lane_x] = palette::with_alpha(asphalt, TAG_BUILT);
            px[y * w + wall_x] = palette::with_alpha(wall, TAG_BUILT);
            px[y * w + canopy_x] = palette::with_alpha(canopy, TAG_PROP);
        }
        if let Some(d) = scene.static_layer.depth_mut() {
            // A lane sits on an odd painter key (a tile item), a wall on an even
            // one: the same test the shadow pass makes.
            d[y * w + lane_x] = 209;
            d[y * w + wall_x] = 208;
            d[y * w + canopy_x] = 207;
        }
        scene.tinted_static.px_mut().copy_from_slice(scene.static_layer.px());
        let mut fb = Framebuffer::new(w, h);
        scene.composite(&mut fb);
        let sky_px = scene.sky.px()[y * w + lane_x];
        assert_eq!(
            fb.px()[y * w + lane_x], sky_px,
            "a lane above the land line must be hidden by the horizon mask"
        );
        assert_eq!(
            fb.px()[y * w + wall_x],
            palette::with_alpha(wall, TAG_BUILT),
            "a wall above the land line must be kept whole (a back-row tower)"
        );
        assert_eq!(
            fb.px()[y * w + canopy_x],
            palette::with_alpha(canopy, TAG_PROP),
            "a canopy above the land line must be kept (a back-row tree)"
        );
    }

    /// B250 (T152, the owner 2026-11-20: "the top of this building is missing"): a
    /// back-row tower that rises past the land line kept only its `TAG_BUILT`
    /// pixels. Its lit and open panes (emissive, alpha 0xFE), and a frame's
    /// steel and work lights (`TAG_SITE_STEEL`, `TAG_WORK_LIGHT`), were taken
    /// for bare ground and replaced by the sky band, so the upper floors read
    /// as an open frame with the far land showing through. Every pixel on a
    /// building's (even) painter key stands up; ground (odd key) still goes,
    /// whatever its alpha.
    #[test]
    fn a_towers_lit_panes_and_steel_stand_above_the_land_line() {
        use crate::framebuffer::{TAG_SITE_STEEL, TAG_WORK_LIGHT};
        let (w, h) = (320usize, 240usize);
        let mut scene = Scene::new_with_sky(
            SceneConfig { width: w, height: h, seed: 7, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.30,
        );
        let sky_h = scene.sky_height();
        let mut sky = Framebuffer::new(w, sky_h);
        for p in sky.px_mut().iter_mut() {
            *p = palette::rgb(40, 60, 110);
        }
        scene.set_sky(sky);
        scene.set_tree_sway(false);
        let y = sky_h - 20;
        // (x, colour, alpha, painter key, kept?)
        let cases: [(usize, Color, u8, u16, bool); 6] = [
            (100, palette::rgb(240, 170, 80), 0xFE, 208, true),   // a lit pane
            (101, palette::rgb(90, 96, 104), TAG_SITE_STEEL, 208, true), // frame steel
            (102, palette::rgb(90, 96, 104), TAG_WORK_LIGHT, 208, true), // work light
            (103, palette::rgb(120, 150, 170), TAG_BUILT, 208, true), // the glass
            (104, palette::rgb(240, 200, 120), 0xFE, 209, false), // a lit patch of ground
            (105, palette::rgb(150, 130, 90), 0xFF, 209, false),  // bare ground
        ];
        {
            let px = scene.static_layer.px_mut();
            for &(x, c, a, _, _) in &cases {
                px[y * w + x] = palette::with_alpha(c, a);
            }
        }
        if let Some(d) = scene.static_layer.depth_mut() {
            for &(x, _, _, k, _) in &cases {
                d[y * w + x] = k;
            }
        }
        scene.tinted_static.px_mut().copy_from_slice(scene.static_layer.px());
        let mut fb = Framebuffer::new(w, h);
        scene.composite(&mut fb);
        for &(x, c, a, k, kept) in &cases {
            let got = fb.px()[y * w + x];
            if kept {
                assert_eq!(got, palette::with_alpha(c, a), "x {x}: alpha {a:#x} on key {k} must stand above the land line");
            } else {
                assert_eq!(got, scene.sky.px()[y * w + x], "x {x}: alpha {a:#x} on key {k} is ground and must go");
            }
        }
    }

    /// B105 item 1: a lane dissolves into the far air like the land under it.
    ///
    /// The road used to keep its full colour to the very back of the map while
    /// the ground beside it faded out, which is what drew the highway as a crisp
    /// dark band over the hazy far ground. A lane now takes the distance haze at
    /// the back (and nothing of it far down the map, which is what B42b wanted).
    #[test]
    fn a_far_lane_dissolves_into_the_air() {
        let (w, h) = (320usize, 240usize);
        let mut scene = Scene::new_with_sky(
            SceneConfig {
                width: w,
                height: h,
                seed: 7,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            },
            0.30,
        );
        let sky_h = scene.sky_height() as usize;
        scene.set_tree_sway(false);
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                sky.px_mut()[y * w + x] = palette::rgb(210, 130, 110);
            }
        }
        scene.set_sky(sky);
        let asphalt = palette::rgb(70, 70, 76);
        let back = sky_h; // the first land row: where the haze is at full strength
        let near = h - 2;
        {
            let px = scene.static_layer.px_mut();
            px[back * w + 10] = palette::with_alpha(asphalt, TAG_BUILT);
            px[near * w + 10] = palette::with_alpha(asphalt, TAG_BUILT);
            px[back * w + 11] = palette::with_alpha(asphalt, TAG_BUILT);
        }
        if let Some(d) = scene.static_layer.depth_mut() {
            d[back * w + 10] = 209;
            d[near * w + 10] = 209;
            d[back * w + 11] = 208; // a wall, for the control
        }
        scene.retint_static();
        let t = scene.tinted_static.px();
        let air = scene.haze_row[10];
        // The re-tint hands out plain colours (the tags live in the static
        // layer, not in the composite's source), so compare the colours.
        let rgb = |c: u32| c & 0x00FF_FFFF;
        assert_eq!(
            rgb(t[back * w + 10]), rgb(air),
            "the first land row of lane must be the air colour: {:08x} vs {:08x}",
            t[back * w + 10], air
        );
        assert_eq!(
            rgb(t[near * w + 10]), rgb(asphalt),
            "a lane down the map keeps its own colour (B42b)"
        );
        // B109c item 3: the world's last rows dissolve into the far ground and
        // treeline, and a wall there goes with the land under it. Below the band a
        // solid keeps its colour (B42b).
        // B162: but only half way: a wall keeps its detail in the band (towers
        // were flat air-coloured slabs), so it is neither the air nor untouched.
        let wall = rgb(t[back * w + 11]);
        assert_ne!(wall, rgb(air), "a wall at the back must keep some of its own colour");
        let ch = |c: u32, sh: u32| ((c >> sh) & 0xFF) as i32;
        for sh in [0u32, 8, 16] {
            let (a, b, v) = (ch(rgb(asphalt), sh), ch(rgb(air), sh), ch(wall, sh));
            assert!(v >= a.min(b) - 2 && v <= a.max(b) + 2, "wall channel {v} outside {a}..{b}");
        }
    }

    #[test]
    fn flat_map_has_no_seams() {
        let vp = map::world_for_viewport(960, 540);
        let mut m = map::generate(7, vp.w, vp.h);
        for t in m.tiles.iter_mut() {
            t.corner = [5; 4];
            t.kind = map::Kind::Grass;
            t.prop = map::Prop::None;
        }
        let s = Scene::from_map(
            m,
            SceneConfig {
                width: 960,
                height: 540,
                seed: 7,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            },
        );
        let gaps = s.depth().iter().filter(|k| **k == 0).count();
        assert_eq!(gaps, 0, "flat map: {gaps} uncovered pixels");
    }

    /// B34 item 2: the layers must fit the budget at the owner's union. D61 asked for
    /// ≤ 200 MB, the B34 review for ≤ 170 MB after the wallpaper measured 216 MB
    /// of RSS.
    #[test]
    fn layer_budget_at_the_triple_union() {
        let lb = layer_bytes(7040, 1440, 0.30);
        let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
        // static (colour + depth) + the tinted copy + the band sky + the frame.
        let tinted = 7040 * 1440 * 4;
        let total = lb.total() + tinted;
        assert!(
            total <= 170 * 1024 * 1024,
            "layers at 7040x1440: {:.1} MB (static {:.1} + sky {:.1} + frame {:.1} + shadow {:.1})",
            mb(total),
            mb(lb.static_b),
            mb(lb.sky_b),
            mb(lb.frame_b),
            mb(lb.shadow_b)
        );
        // The sky is only the band, not the whole frame.
        assert!(lb.sky_b < lb.frame_b / 2, "sky layer is not band-sized");
    }

    #[test]
    fn terrain_covers_every_pixel() {
        for (w, h) in [(960, 540), (853, 480), (683, 384), (1720, 720)] {
            let s = Scene::new(SceneConfig {
                width: w,
                height: h,
                seed: 5,
                mode: SceneMode::Empty,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            });
            let sky = pal::SKY_TOP;
            let horizon = pal::SKY_HORIZON;
            let mut uncovered = 0;
            // Every pixel's painter key must have been written by something.
            for &k in s.depth() {
                if k == 0 {
                    uncovered += 1;
                }
            }
            assert_eq!(
                uncovered, 0,
                "{w}x{h}: {uncovered} pixels not covered by terrain (sky {sky:#x} {horizon:#x})"
            );
        }
    }

    /// A tile whose centre is comfortably on screen and which has no building
    /// standing on it.
    fn visible_free_tile(s: &Scene) -> (i32, i32) {
        for ty in 0..s.map.h {
            for tx in 0..s.map.w {
                let (sx, sy) = s.cam.project(tx as f32 + 0.5, ty as f32 + 0.5, 0);
                // 64-px tiles: keep a tile's worth of margin from the edge.
                if sx < 64.0
                    || sy < 64.0
                    || sx > s.width() as f32 - 64.0
                    || sy > s.height() as f32 - 64.0
                {
                    continue;
                }
                let covered = s
                    .buildings
                    .iter()
                    .any(|b| tx >= b.tx && tx < b.tx + b.fw && ty >= b.ty && ty < b.ty + b.fh);
                if !covered {
                    return (tx, ty);
                }
            }
        }
        panic!("no free visible tile");
    }

    fn mismatches(a: &[u32], b: &[u32]) -> usize {
        a.iter().zip(b.iter()).filter(|(x, y)| x != y).count()
    }

    fn depth_mismatches(a: &[u16], b: &[u16]) -> usize {
        a.iter().zip(b.iter()).filter(|(x, y)| x != y).count()
    }

    #[test]
    fn dirty_flush_matches_full_rebuild() {
        let mut s = small(SceneMode::Test);
        let before = s.static_layer().px().to_vec();
        let before_depth = s.depth().to_vec();
        let (tx, ty) = visible_free_tile(&s);
        let r1 = s.dirty_tile(tx, ty);
        let r2 = s.dirty_tile(tx + 2, ty - 1);
        assert!(
            !r1.is_empty() && !r2.is_empty(),
            "dirty rects must land on screen"
        );
        s.flush_dirty();
        assert_eq!(
            mismatches(&before, s.static_layer().px()),
            0,
            "colour differs after a clipped repaint"
        );
        assert_eq!(
            depth_mismatches(&before_depth, s.depth()),
            0,
            "depth differs after a clipped repaint"
        );
    }

    /// B169: a street tile one painter diagonal nearer than a building, whose
    /// sprite leans past its lot, must not be painted over the wall: the ground
    /// pixel sits at the same screen place as a wall pixel, but a wall stands
    /// on the ground. Painter order: the wall (even key, `TAG_BUILT`) is drawn
    /// first, then the nearer ground tile with its pixels put back.
    #[test]
    fn ground_painted_later_never_covers_a_wall() {
        let mut fb = Framebuffer::with_depth(64, 64);
        let wall = crate::palette::rgb(0xb0, 0x60, 0x40);
        let road = crate::palette::rgb(0x40, 0x40, 0x44);
        // The wall: a block drawn with an even painter key.
        fb.set_depth_key(static_key(10, true));
        fb.solid = TAG_BUILT;
        fb.fill_rect(10, 10, 30, 30, wall);
        fb.solid = 0;
        // The tile after it (odd key, one diagonal nearer), overlapping the wall's
        // lower half and reaching past it.
        let saved = fb.save_built(&Rect::new(0, 0, 64, 64));
        assert!(!saved.is_empty(), "the wall's pixels are found");
        fb.set_depth_key(static_key(11, false));
        fb.solid = TAG_BUILT;
        fb.fill_rect(5, 30, 50, 30, road);
        fb.solid = 0;
        fb.restore_built(&saved);
        let i = |x: usize, y: usize| y * 64 + x;
        // Inside the wall: still the wall, still its key.
        assert_eq!(fb.px()[i(20, 35)] & 0x00FF_FFFF, wall & 0x00FF_FFFF, "the wall is covered by ground");
        assert_eq!(fb.depth().unwrap()[i(20, 35)], static_key(10, true));
        // Outside the wall: the ground was painted.
        assert_eq!(fb.px()[i(8, 50)] & 0x00FF_FFFF, road & 0x00FF_FFFF);
        assert_eq!(fb.depth().unwrap()[i(8, 50)], static_key(11, false));
    }

    /// B169: through the scene itself. Lay a street on the tiles around every
    /// building of a test city and flush: no wall or roof pixel (a `TAG_BUILT`
    /// colour on an even key) may change.
    #[test]
    #[test]
    fn a_street_laid_beside_buildings_leaves_their_pixels_alone() {
        let mut s = small(SceneMode::Test);
        let walls = |s: &Scene| -> Vec<(usize, u32)> {
            let d = s.depth();
            s.static_layer()
                .px()
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    d[*i] != 0 && d[*i] & 1 == 0 && crate::palette::alpha(**c) == TAG_BUILT
                })
                .map(|(i, c)| (i, *c))
                .collect()
        };
        let before = walls(&s);
        assert!(!before.is_empty(), "the test city has buildings");
        let ring: Vec<(i32, i32)> = s
            .buildings
            .iter()
            .flat_map(|b| {
                (b.tx - 1..=b.tx + b.fw)
                    .flat_map(move |x| [(x, b.ty - 1), (x, b.ty + b.fh)])
                    .chain((b.ty..b.ty + b.fh).flat_map(move |y| [(b.tx - 1, y), (b.tx + b.fw, y)]))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (x, y) in ring {
            if !s.map.in_bounds(x, y)
                || s.buildings.iter().any(|b| x >= b.tx && x < b.tx + b.fw && y >= b.ty && y < b.ty + b.fh)
            {
                continue;
            }
            let mut t = s.map.at(x, y);
            if t.is_water() {
                continue;
            }
            t.kind = map::Kind::Road;
            // The sim grades every street flat: take tiles that already are, so the
            // terrain (and the risers hills show) stays as it was.
            if t.corner.iter().any(|&c| c != t.corner[0]) {
                continue;
            }
            s.set_tile(x, y, t);
        }
        s.flush_dirty();
        let after = s.static_layer().px().to_vec();
        let changed = before.iter().filter(|(i, c)| after[*i] != *c).count();
        let w = s.width();
        let ex: Vec<_> = before.iter().filter(|(i, c)| after[*i] != *c).take(6).map(|(i, c)| ((i % w, i / w), format!("{c:08x}->{:08x}", after[*i]), s.depth()[*i])).collect();
        assert_eq!(changed, 0, "a street covered {changed} wall pixels, e.g. {ex:?}");
    }

    /// B269: with nothing casting (twilight, dead overcast, no moon) a mover's box is its own, not one
    /// back to the frame's corner (20 Mpx a frame, every frame).
    #[test]
    fn a_mover_without_a_shadow_has_a_small_box() {
        let mut s = small(SceneMode::Test);
        s.set_light_state(LightState::default());
        assert!(s.light.actor().is_none());
        for kind in [crate::rail::Kind::Train, crate::rail::Kind::Tram, crate::rail::Kind::Bus] {
            let (x, y) = (s.map.w as f32 * 0.5, s.map.h as f32 * 0.5);
            let b = crate::rail::Body {
                x,
                y,
                dir: (1.0, 0.0),
                kind,
                cars: 0,
                trail: [(x, y); 8],
                lift: 0,
                night: false,
                age: 0.0,
                set: 0,
                phase: 0.0,
                hidden: 0,
                car: crate::trains::CarLook { model: crate::trains::Model::from_code(0), livery: 0, flags: 0 },
                air: Default::default(),
            };
            let r = s.mover_rect(&b);
            assert!(r.area() < 60_000, "{kind:?}: {r:?}");
        }
    }

    /// B269: the wallpaper's flush, a budget a frame, ends, and leaves what one whole flush leaves.
    #[test]
    fn a_budgeted_flush_ends_and_is_the_whole_one() {
        let (mut a, mut b) = (small(SceneMode::Test), small(SceneMode::Test));
        let mut tiles = Vec::new();
        for k in 0..200i32 {
            let (x, y) = ((k * 37 + 5) % a.map.w, (k * 53 + 11) % a.map.h);
            let mut t = a.map.at(x, y);
            t.kind = if k % 2 == 0 { map::Kind::Sand } else { map::Kind::Road };
            tiles.push((x, y, t));
        }
        a.set_tiles(&tiles);
        a.flush_dirty();
        b.async_shadow = true;
        b.set_tiles(&tiles);
        let mut n = 0;
        while b.has_dirty() {
            b.flush_dirty();
            n += 1;
            assert!(n < 500, "the flush never ends");
        }
        assert_eq!(mismatches(a.static_layer().px(), b.static_layer().px()), 0);
        assert_eq!(depth_mismatches(a.depth(), b.depth()), 0);
    }

    /// B269: a batch of tiles is the same tiles one by one.
    #[test]
    fn set_tiles_is_set_tile_after_set_tile() {
        let (mut a, mut b) = (small(SceneMode::Test), small(SceneMode::Test));
        let mut tiles = Vec::new();
        for k in 0..160i32 {
            let (x, y) = ((k * 37 + 5) % a.map.w, (k * 53 + 11) % a.map.h);
            let mut t = a.map.at(x, y);
            match k % 4 {
                0 => t.kind = map::Kind::Sand,
                1 => t.kind = map::Kind::Road,
                2 => t.kind = map::Kind::Water,
                _ => t.corner = t.corner.map(|c| c + 1),
            }
            tiles.push((x, y, t));
        }
        for &(x, y, t) in &tiles {
            a.set_tile(x, y, t);
        }
        b.set_tiles(&tiles);
        a.flush_dirty();
        b.flush_dirty();
        assert_eq!(mismatches(a.static_layer().px(), b.static_layer().px()), 0);
        assert_eq!(depth_mismatches(a.depth(), b.depth()), 0);
        assert_eq!(a.water_px, b.water_px);
        let (mut fa, mut fb) = (Framebuffer::new(a.width(), a.height()), Framebuffer::new(a.width(), a.height()));
        a.composite(&mut fa);
        b.composite(&mut fb);
        assert_eq!(mismatches(fa.px(), fb.px()), 0);
    }

    #[test]
    fn dirty_building_flush_matches_full_rebuild() {
        let mut s = small(SceneMode::Test);
        let before = s.static_layer().px().to_vec();
        let before_depth = s.depth().to_vec();
        s.dirty_building(0);
        s.dirty_building(s.buildings.len() - 1);
        s.flush_dirty();
        assert_eq!(mismatches(&before, s.static_layer().px()), 0);
        assert_eq!(depth_mismatches(&before_depth, s.depth()), 0);
    }

    #[test]
    fn set_tile_repaints_only_its_region() {
        let mut s = small(SceneMode::Test);
        let (tx, ty) = visible_free_tile(&s);
        let before = s.static_layer().px().to_vec();
        let mut t = s.map.at(tx, ty);
        t.corner = t.corner.map(|c| c.saturating_add(1).min(map::MAX_LEVEL));
        let r = s.set_tile(tx, ty, t);
        s.flush_dirty();
        let after = s.static_layer().px().to_vec();

        let (w, h) = (s.width(), s.height());
        let (mut inside, mut outside) = (0usize, 0usize);
        for y in 0..h {
            for x in 0..w {
                if before[y * w + x] != after[y * w + x] {
                    let in_rect = x as i32 >= r.x0
                        && (x as i32) < r.x1
                        && y as i32 >= r.y0
                        && (y as i32) < r.y1;
                    if in_rect {
                        inside += 1;
                    } else {
                        outside += 1;
                    }
                }
            }
        }
        assert!(inside > 0, "the raised tile did not repaint");
        assert_eq!(outside, 0, "nothing outside the dirty rect may change");
    }

    #[test]
    fn composite_is_deterministic_for_same_steps() {
        let mut a = small(SceneMode::Test);
        let mut b = small(SceneMode::Test);
        for _ in 0..10 {
            a.step(1.0 / 30.0);
            b.step(1.0 / 30.0);
        }
        let mut fa = Framebuffer::new(a.width(), a.height());
        let mut fb = Framebuffer::new(b.width(), b.height());
        a.composite(&mut fa);
        b.composite(&mut fb);
        assert_eq!(fa.px(), fb.px());
    }

    #[test]
    fn merge_collapses_overlapping_rects() {
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(5, 5, 20, 20);
        let c = Rect::new(100, 100, 110, 110);
        let merged = merge_rects(vec![a, b, c], 0);
        assert_eq!(merged.len(), 2);
        assert!(merged.contains(&Rect::new(0, 0, 20, 20)));

        // Touching rects merge with 1 px of slack; a gap needs more.
        let d = Rect::new(0, 0, 10, 10);
        let e = Rect::new(10, 0, 20, 10);
        assert_eq!(merge_rects(vec![d, e], 0).len(), 2);
        assert_eq!(merge_rects(vec![d, e], 1).len(), 1);
        let f = Rect::new(14, 0, 20, 10);
        assert_eq!(merge_rects(vec![d, f], 0).len(), 2);
        assert_eq!(merge_rects(vec![d, f], 5).len(), 1);
        assert!(merge_rects(vec![], 0).is_empty());
    }

    #[test]
    fn merged_flush_matches_full_rebuild() {
        let mut s = small(SceneMode::Test);
        let before = s.static_layer().px().to_vec();
        let before_depth = s.depth().to_vec();
        let (w, h) = (s.viewport.w, s.viewport.h);
        let mut rng = map::rng::Rng::new(9);
        for _ in 0..50 {
            s.dirty_tile(rng.range(2, w - 3), rng.range(2, h - 3));
        }
        let raw = s.dirty_count();
        s.flush_dirty();
        assert_eq!(mismatches(&before, s.static_layer().px()), 0);
        assert_eq!(depth_mismatches(&before_depth, s.depth()), 0);
        assert!(s.stats.last_flush_rects <= raw);
        assert!(s.stats.last_flush_rects_raw == raw);
    }

    #[test]
    fn visible_mask_matches_the_frame() {
        let s = small(SceneMode::Test);
        let visible = s.visible_tiles();
        assert!(visible > 0);
        assert!(
            visible < (s.map.w * s.map.h) as usize,
            "the world is a rectangle around a diamond"
        );
        // Tiles near the world's corners are off-screen.
        assert!(!s.is_visible(0, 0));
    }

    fn house(x: i32, y: i32, stage: crate::city::Stage) -> CityObj {
        CityObj {
            x,
            y,
            w: 1,
            h: 1,
            level: 3,
            kind: crate::city::ObjKind::House,
            storeys: 2,
            style: 0,
            stage,
            seed: 7,
            front: 0,
            t: 0.0,
            kit: 0, wear: Default::default(),
            driveway: 0,
            arch: 0,
        }
    }

    /// B250 r2 (the owner's "random thing in the sky"): a lot rooted behind the
    /// land line is skipped whole by the static pass, so nothing drawn on it per
    /// frame may be drawn either: its roof venue is not indexed (no residents
    /// on its roof, no venue lights), and a figure standing on ground behind
    /// the line is not drawn. A lot and a figure in front of the line are.
    #[test]
    fn a_port_behind_the_land_line_hangs_no_containers_or_cranes_in_the_sky() {
        // B260 (the owner 11-20 "a random thing in the sky", still there 11-23): the
        // port's container stacks and cranes on the far bank were drawn over the
        // sky band, coloured tiles and a crane with no ground under them.
        let (w, h, frac) = (960usize, 540usize, 0.30f32);
        let vp = map::world_for_viewport(w as i32, h as i32);
        let map = map::generate_with(5, vp.w, vp.h, Some(map::Biome::Desert)).unwrap();
        let mut s = Scene::from_map_with_sky(
            map,
            SceneConfig { width: w, height: h, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            frac,
        );
        let sky_h = s.sky_height() as i32;
        // A 3x3 patch whose front corner's ground is `up` px above the land line.
        let find = |s: &Scene, up: f32| -> (i32, i32) {
            let mut best = (f32::MAX, 0, 0);
            for y in 0..s.map.h - 3 {
                for x in 0..s.map.w - 3 {
                    let lv = s.map.at(x, y).max_level();
                    let (sx, sy) = s.cam.project((x + 3) as f32, (y + 3) as f32, lv as i32 * crate::iso::height_unit());
                    if sx < 120.0 || sx > w as f32 - 120.0 {
                        continue;
                    }
                    let d = ((sky_h as f32 - sy) - up).abs();
                    if d < best.0 {
                        best = (d, x, y);
                    }
                }
            }
            assert!(best.0 < 12.0, "no tile {up} px from the land line");
            (best.1, best.2)
        };
        let (bx, by) = find(&s, 90.0);
        let (fx, fy) = find(&s, -140.0);
        let yard = |x: i32, y: i32| (0..3).flat_map(move |dx| (0..3).map(move |dy| (x + dx, y + dy, ((dx * 3 + dy) % 4) as u8)));
        let bare = s.static_px().to_vec();
        let mut f = crate::rail::Fixtures::default();
        f.port = Some((bx, by, 3, 3));
        f.containers = yard(bx, by).chain(yard(fx, fy)).collect();
        s.set_fixtures(f);
        // What the yard added to the static layer round each spot (above the
        // land line only, for the back one: that is the sky band).
        let added = |s: &Scene, x: i32, y: i32, above_land: bool| -> usize {
            let (cx, cy) = s.cam.project(x as f32 + 1.5, y as f32 + 1.5, 0);
            let px = s.static_px();
            let mut n = 0;
            for yy in (cy as i32 - 160).max(0)..(cy as i32 + 60).min(h as i32) {
                if above_land && yy >= sky_h - 4 {
                    continue;
                }
                for xx in (cx as i32 - 100).max(0)..(cx as i32 + 100).min(w as i32) {
                    let i = yy as usize * w + xx as usize;
                    if px[i] != bare[i] {
                        n += 1;
                    }
                }
            }
            n
        };
        assert!(added(&s, fx, fy, false) > 50, "the front yard's containers are drawn (the test sees them)");
        assert_eq!(added(&s, bx, by, true), 0, "containers or a crane behind the land line hang in the sky");
    }

    #[test]
    fn nothing_on_a_lot_behind_the_land_line_hangs_in_the_sky() {
        let (w, h, frac) = (960usize, 540usize, 0.30f32);
        let vp = map::world_for_viewport(w as i32, h as i32);
        let map = map::generate_with(5, vp.w, vp.h, Some(map::Biome::Desert)).unwrap();
        let mut s = Scene::from_map_with_sky(
            map,
            SceneConfig { width: w, height: h, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            frac,
        );
        let sky_h = s.sky_height() as f32;
        // A 2x2 lot whose front corner's ground is `up` px above the land line.
        let find = |s: &Scene, up: f32| -> (i32, i32) {
            let mut best = (f32::MAX, 0, 0);
            for y in 0..s.map.h - 2 {
                for x in 0..s.map.w - 2 {
                    // Flat 2x2 ground, so the lot's level is the figures' ground.
                    let lv = s.map.at(x, y).max_level();
                    let flat = (0..2).all(|dy| (0..2).all(|dx| {
                        let t = s.map.at(x + dx, y + dy);
                        t.is_flat() && t.max_level() == lv
                    }));
                    if !flat {
                        continue;
                    }
                    let (sx, sy) = s.cam.project(x as f32, (y + 2) as f32, lv as i32 * crate::iso::height_unit());
                    if sx < 80.0 || sx > w as f32 - 80.0 || !s.is_visible(x, y) {
                        continue;
                    }
                    let d = ((sky_h - sy) - up).abs();
                    if d < best.0 {
                        best = (d, x, y);
                    }
                }
            }
            assert!(best.0 < 12.0, "no tile {up} px from the land line");
            (best.1, best.2)
        };
        let office = |s: &Scene, (x, y): (i32, i32)| -> CityObj {
            (0..400u32)
                .map(|seed| CityObj {
                    x,
                    y,
                    w: 2,
                    h: 2,
                    level: s.map.at(x, y).max_level(),
                    kind: crate::city::ObjKind::Office,
                    storeys: 6,
                    style: 1,
                    stage: crate::city::Stage::Finished,
                    seed,
                    front: 0,
                    t: 0.0,
                    kit: 0,
                    wear: Default::default(),
                    driveway: 0,
                    arch: 0,
                })
                .find(|o| o.roof_venue().is_some())
                .expect("an office with a roof venue")
        };
        let back = office(&s, find(&s, 80.0));
        let front = office(&s, find(&s, -120.0));
        assert!(behind_horizon(&s.cam, &back, sky_h as i32, h));
        assert!(!behind_horizon(&s.cam, &front, sky_h as i32, h));
        s.set_city(vec![back, front]);
        assert!(
            s.roof_lots.get(&(back.x, back.y)).is_none(),
            "a roof the static pass does not draw carries no residents and no lights"
        );
        assert_eq!(s.roof_lots.get(&(front.x, front.y)), Some(&1));
        let fig = |x: i32, y: i32| crate::people::Figure {
            x: x as f32 + 0.5,
            y: y as f32 + 0.5,
            pose: 0,
            tone: 0,
            child: false,
            prop: crate::people::PROP_HOOP,
            dir: 0,
            open: false,
            lift: 0,
            frame: 0,
            gait: crate::people::Gait::NONE,
        };
        // (The scene may add figures of its own: count against an empty list.)
        s.set_people(&[], 0.0);
        let base = s.people_count();
        s.set_people(&[fig(back.x, back.y)], 0.0);
        assert_eq!(s.people_count(), base, "a hoop on ground behind the land line hangs in the sky");
        s.set_people(&[fig(front.x, front.y)], 0.0);
        assert_eq!(s.people_count(), base + 1, "a hoop in front of the land line is drawn");
    }

    fn city_scene() -> Scene {
        Scene::new(SceneConfig {
            width: 960,
            height: 540,
            seed: 3,
            mode: SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        })
    }

    #[test]
    fn city_objects_reach_the_frame() {
        // B7 item 1: the H6 bug was that set_city dirtied tiles but never
        // repainted them, so no building ever reached a PNG.
        let mut s = city_scene();
        let mut without = Framebuffer::new(s.width(), s.height());
        s.composite(&mut without);

        // Spread out so the houses do not hide each other.
        // Sixteen cottages, spread out: the B7/B9 check is that the city layer
        // really reaches the framebuffer.
        // Around the middle of the frame, spread over ~9 tiles.
        let (cx, cy) = (s.viewport.w / 2, s.viewport.h / 2);
        let lots: Vec<CityObj> = (0..16)
            .map(|i| {
                let (x, y) = (cx - 6 + (i % 4) * 4, cy - 6 + (i / 4) * 4);
                let mut o = house(x, y, crate::city::Stage::Finished);
                o.level = s.map.at(x, y).max_level();
                o
            })
            .collect();
        s.set_city(lots.clone());
        let mut with = Framebuffer::new(s.width(), s.height());
        s.composite(&mut with);

        let diff: usize = (0..s.width() * s.height())
            .filter(|i| without.px()[*i] != with.px()[*i])
            .count();
        assert!(diff >= 2000, "only {diff} pixels changed when the city was added");

        // Every lot must be visible: its screen rect has to contain changes.
        for l in &lots {
            let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for (x, y) in [
                (l.x as f32, l.y as f32),
                ((l.x + 1) as f32, (l.y + 1) as f32),
                ((l.x + 1) as f32, l.y as f32),
                (l.x as f32, (l.y + 1) as f32),
            ] {
                for z in [
                    l.level as i32 * crate::iso::height_unit(),
                    l.level as i32 * crate::iso::height_unit() + 48,
                ] {
                    let p = s.cam.project(x, y, z);
                    r.x0 = r.x0.min(p.0 as i32);
                    r.y0 = r.y0.min(p.1 as i32);
                    r.x1 = r.x1.max(p.0 as i32);
                    r.y1 = r.y1.max(p.1 as i32);
                }
            }
            let hit = (r.y0.max(0)..r.y1.min(s.height() as i32))
                .any(|y| {
                    (r.x0.max(0)..r.x1.min(s.width() as i32)).any(|x| {
                        let i = y as usize * s.width() + x as usize;
                        without.px()[i] != with.px()[i]
                    })
                });
            assert!(hit, "lot at {},{} is not drawn", l.x, l.y);
        }
    }

    #[test]
    fn every_stage_looks_different() {
        use crate::city::Stage;
        let mut s = city_scene();
        let (ccx, ccy) = (s.viewport.w / 2, s.viewport.h / 2);
        let mut frames: Vec<Vec<u32>> = Vec::new();
        for stage in Stage::ALL {
            let mut o = house(ccx, ccy, stage);
            o.level = s.map.at(ccx, ccy).max_level();
            s.set_city(vec![o]);
            let mut fb = Framebuffer::new(s.width(), s.height());
            s.composite(&mut fb);
            frames.push(fb.px().to_vec());
        }
        for i in 0..frames.len() {
            for j in i + 1..frames.len() {
                let diff = frames[i]
                    .iter()
                    .zip(frames[j].iter())
                    .filter(|(a, b)| a != b)
                    .count();
                assert!(diff > 20, "stages {i} and {j} render the same ({diff} px)");
            }
        }
    }

    #[test]
    fn actors_are_hidden_behind_buildings() {
        let mut s = small(SceneMode::Test);
        // B69: swaying trees are drawn over the static layer, so what an
        // occluded pixel shows is a tree there; this test is about buildings.
        s.set_tree_sway(false);
        // Let the traffic get among the buildings.
        for _ in 0..300 {
            s.step(1.0 / 30.0);
        }
        let (w, h) = (s.width(), s.height());
        let mut off = Framebuffer::new(w, h);
        let mut on = Framebuffer::new(w, h);
        s.depth_mode = DepthMode::Off;
        s.composite(&mut off);
        s.depth_mode = DepthMode::PerPixel;
        s.composite(&mut on);

        let static_px = s.static_layer().px();
        let sky = s.sky().px();
        // The static layer carries the "solid feature" tag in its alpha byte
        // (B42b); the composited frame does not.
        let plain = |c: palette::Color| palette::with_alpha(c, 0xFF);
        let mut hidden = 0;
        for i in 0..w * h {
            if off.px()[i] != on.px()[i] {
                hidden += 1;
                // Whatever the actor painted over must be what was underneath:
                // the static layer, or the sky it does not cover.
                let from_ground = plain(on.px()[i]) == plain(static_px[i]);
                let from_sky = i < sky.len() && on.px()[i] == sky[i];
                assert!(
                    from_ground || from_sky,
                    "occluded pixel {i} shows neither static layer nor sky"
                );
            }
        }
        assert!(
            hidden > 20,
            "expected actors to be hidden behind buildings, only {hidden} pixels differed"
        );
    }

    /// B61e: the row-band index must not change a single pixel. The same frame
    /// composed with the index and with it emptied (which falls back to the list
    /// order the index replaced) has to be identical — that is the proof the
    /// brief asks for, on a frame that has people, cars, walkers and water.
    #[test]
    fn the_band_index_draws_the_same_frame_as_the_list() {
        let mut s = small(SceneMode::Test);
        // A crowd and a queue of traffic spread over the whole frame, so the
        // bands are all in use and plenty of items share a band.
        let (w, h) = (s.width() as f32, s.height() as f32);
        let mut figures = Vec::new();
        for i in 0..240 {
            let x = s.map.w as f32 * ((i % 17) as f32 + 0.5) / 17.0;
            let y = s.map.h as f32 * ((i / 17) as f32 + 0.5) / 15.0;
            figures.push(crate::people::Figure {
                x,
                y,
                pose: crate::people::POSE_WALK,
                tone: (i % 6) as u8,
                child: i % 5 == 0,
                prop: crate::people::PROP_NONE,
                dir: (i % 4) as u8,
                open: false,
                lift: 0,
                frame: 0,
                gait: crate::people::Gait::NONE,
            });
        }
        s.set_people(&figures, 0.0);
        let mut bodies = Vec::new();
        for i in 0..120 {
            let x = s.map.w as f32 * ((i % 12) as f32 + 0.5) / 12.0;
            let y = s.map.h as f32 * ((i / 12) as f32 + 0.5) / 10.0;
            bodies.push(crate::traffic::Body {
                x,
                y,
                dir: if i % 2 == 0 { (1.0, 0.0) } else { (0.0, 1.0) },
                kind: crate::traffic::Kind::Car,
                style: crate::traffic::Style::Saloon,
                variant: (i % 4) as u8,
                lift: 0.0,
                lights: i % 3 == 0,
                brake: i % 7 == 0,
                blink: 0.0,
                signal: 0,
                wreck: 0,
                motion: crate::traffic::Motion::default(),
            });
        }
        s.set_traffic(bodies);
        s.set_water_anim(true);
        s.animate_water(0.37);
        let _ = (w, h);

        assert!(!s.people_bands.is_empty() && !s.traffic_bands.is_empty());
        let mut with_index = Framebuffer::new(s.width(), s.height());
        s.composite(&mut with_index);

        // Empty indices: every layer falls back to walking its list in full.
        s.people_bands.clear();
        s.traffic_bands.clear();
        s.parked_bands.clear();
        s.mover_bands.clear();
        s.water_bands.clear();
        s.lamp_bands.clear();
        let mut by_list = Framebuffer::new(s.width(), s.height());
        s.composite(&mut by_list);

        let a = with_index.px();
        let b = by_list.px();
        let mut diff = 0usize;
        let mut first = None;
        for i in 0..a.len() {
            if a[i] != b[i] {
                diff += 1;
                if first.is_none() {
                    first = Some((i % a.len() / s.width(), i % s.width()));
                }
            }
        }
        assert!(
            diff == 0,
            "the band index changed {diff} pixels (first at {:?})",
            first
        );
    }

    /// B61e: the band order must not be visible even when figures overlap *across*
    /// a band edge. A crowd packed into a small area (so sprites overlap, and
    /// with more than 1400 of them they are drawn as 2-px dots, which is a plain
    /// `put` and therefore order-sensitive) is the worst case.
    #[test]
    fn a_packed_crowd_is_band_order_independent() {
        let mut s = small(SceneMode::Test);
        let mut figures = Vec::new();
        for i in 0..1700 {
            // A tight block around the middle of the map: neighbouring figures
            // overlap on screen, and the block straddles many band edges.
            let x = s.map.w as f32 * 0.5 + ((i % 41) as f32 - 20.0) * 0.06;
            let y = s.map.h as f32 * 0.5 + ((i / 41) as f32 - 20.0) * 0.06;
            figures.push(crate::people::Figure {
                x,
                y,
                pose: crate::people::POSE_WALK,
                tone: (i % 6) as u8,
                child: false,
                prop: crate::people::PROP_NONE,
                dir: (i % 4) as u8,
                open: false,
                lift: 0,
                frame: 0,
                gait: crate::people::Gait::NONE,
            });
        }
        // The list order must not be the band order, or the test proves nothing:
        // a deterministic shuffle (an LCG walk) scrambles y against index.
        let n = figures.len();
        let mut seed = 12345u64;
        for i in (1..n).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let j = (seed >> 33) as usize % (i + 1);
            figures.swap(i, j);
        }
        s.set_people(&figures, 0.0);
        s.animate_water(0.2);
        let mut with_index = Framebuffer::new(s.width(), s.height());
        s.composite(&mut with_index);
        // Not a vacuous pass: the frame really has the crowd on it.
        let painted = with_index.px().iter().filter(|p| **p != 0).count();
        assert!(painted > 5_000, "the frame is nearly empty ({painted} px)");
        s.people_bands.clear();
        let mut by_list = Framebuffer::new(s.width(), s.height());
        s.composite(&mut by_list);
        assert!(
            with_index.px() == by_list.px(),
            "a packed crowd differs between band order and list order"
        );
    }

    #[test]
    fn rain_toggle_keeps_layers_consistent() {
        let mut s = small(SceneMode::Test);
        assert!(!s.rain_on());
        s.toggle_rain();
        assert!(s.rain_on());
        s.step(1.0 / 30.0);
        s.toggle_rain();
        assert!(!s.rain_on());
    }

    /// B43: an empty people layer must mark nothing. That is the whole 3 am
    /// contract — the wallpaper wakes, asks the sim for the street, gets nobody,
    /// and goes back to sleep instead of compositing the frame at 6 fps.
    #[test]
    fn an_empty_street_costs_no_composites() {
        let mut s = small(SceneMode::Sim);
        // The visible tile nearest the middle of the frame, so the figure is
        // comfortably inside it.
        let (mut tx, mut ty) = (s.map.w / 2, s.map.h / 2);
        let mut best = i32::MAX;
        for y in 0..s.map.h {
            for x in 0..s.map.w {
                if !s.is_visible(x, y) {
                    continue;
                }
                let d = (x - s.map.w / 2).abs() + (y - s.map.h / 2).abs();
                if d < best {
                    best = d;
                    tx = x;
                    ty = y;
                }
            }
        }
        let figure = crate::people::Figure {
            x: tx as f32 + 0.5,
            y: ty as f32 + 0.5,
            pose: crate::people::POSE_WALK,
            tone: 1,
            child: false,
            prop: crate::people::PROP_NONE,
            dir: 0,
            open: false,
            lift: 0,
            frame: 0,
            gait: crate::people::Gait::NONE,
        };
        // The scene starts with the whole frame pending; drain that first, so
        // the assertions below see only what the people layer marks.
        let _ = s.take_pending();
        s.set_people(&[figure], 0.0);
        assert_eq!(s.people_count(), 1, "the visible figure is kept");
        assert!(
            matches!(s.take_pending(), Some(v) if !v.is_empty()),
            "a figure entering the frame dirties its square"
        );
        // Same people again, same clock: nothing changed a pixel, so nothing
        // is repainted (D71: a standing crowd costs no composite work).
        s.set_people(&[figure], 0.0);
        assert!(
            matches!(s.take_pending(), Some(v) if v.is_empty()),
            "a figure that did not move must not repaint itself"
        );
        // A walker moved one pixel: that square is repainted.
        let mut moved = figure;
        moved.x += 1.0 / 16.0; // B81: a step of several pixels (a sub-pixel step paints nothing new)
        s.set_people(&[moved], 0.0);
        assert!(
            matches!(s.take_pending(), Some(v) if !v.is_empty()),
            "a walking figure repaints its square"
        );
        // Night falls: the street empties. The spot is repainted once...
        s.set_people(&[], 0.0);
        assert_eq!(s.people_count(), 0);
        assert!(
            matches!(s.take_pending(), Some(v) if !v.is_empty()),
            "a leaver's square is repainted"
        );
        // ...and then there is nothing at all to do.
        s.set_people(&[], 0.0);
        assert!(
            matches!(s.take_pending(), Some(v) if v.is_empty()),
            "an empty street must not wake the compositor"
        );
    }

    /// A figure behind a building is hidden by it (per-pixel painter keys), and
    /// a figure in the open is drawn.
    #[test]
    fn people_are_occluded_by_buildings() {
        let mut s = small(SceneMode::Test);
        let mut fb = Framebuffer::new(s.width(), s.height());
        let base = {
            s.composite(&mut fb);
            fb.px().to_vec()
        };
        // Stand a figure on every visible tile in the near corner: at least one
        // must change the frame.
        let mut figs = Vec::new();
        for y in 0..s.map.h {
            for x in 0..s.map.w {
                if s.is_visible(x, y) {
                    figs.push(crate::people::Figure {
                        x: x as f32 + 0.5,
                        y: y as f32 + 0.5,
                        pose: crate::people::POSE_STAND,
                        tone: 3,
                        child: false,
                        prop: crate::people::PROP_NONE,
                        dir: 1,
                        open: false,
                        lift: 0,
                        frame: 0,
                        gait: crate::people::Gait::NONE,
                    });
                }
            }
        }
        s.set_people(&figs, 0.0);
        s.flush_dirty();
        s.composite(&mut fb);
        let changed = fb.px().iter().zip(base.iter()).filter(|(a, b)| a != b).count();
        assert!(changed > 0, "a crowd of residents changed no pixel");
    }

    #[test]
    fn solid_features_take_the_night_tint() {
        // B45c: solid (tagged) pixels once skipped the ambient light, so park
        // lots and plazas stayed noon-bright at night.
        let lut = crate::light::lut([0.2, 0.25, 0.6]);
        let s = palette::with_alpha(palette::rgb(120, 200, 80), TAG_BUILT);
        let out = night_pixel(s, &lut, &[]);
        assert_eq!(palette::alpha(out), 0xFF);
        // Dark, but not black: it is the *night* version of the colour.
        assert!(palette::g(out) < 110 && palette::r(out) < 70, "{:x}", out);
        // B58b item 7: the material still shows through the moonlight, so a
        // green park stays green-dominant instead of turning navy like the ground
        // it stands on.
        assert!(
            palette::g(out) > palette::r(out) + 20,
            "green lost at night: {:x}",
            out
        );
        // Emissive kit lights keep their colour.
        let e = palette::with_alpha(palette::rgb(255, 214, 138), 0xFE);
        assert_eq!(palette::r(night_pixel(e, &lut, &[])), 255);
    }

    /// B136b: what stands on the ground takes the same night grade as the
    /// ground — a canopy, a hedge, a street prop, an unlit roof or wall — so
    /// nothing out in the moonlight is brighter than the lawn it stands on.
    /// A lit pane or a lamp makes its own light and keeps its colour.
    #[test]
    fn props_and_unlit_roofs_take_the_ground_night_grade() {
        let lut = crate::light::lut([0.9, 0.9, 0.9]);
        let daylight = palette::rgb(200, 150, 60);
        let f = |c: Color, depth: Option<u16>| {
            retint_px(c, depth, &lut, &[], 0.0, None, HazeAir::default(), 0.0, TRANSPARENT, 0.25, 0.40, false, false)
        };
        let l = |c: Color| 0.30 * palette::r(c) as f32 + 0.55 * palette::g(c) as f32 + 0.15 * palette::b(c) as f32;
        let ground = f(palette::with_alpha(daylight, 0xFF), None);
        // A tree's canopy (TAG_PROP) and an unlit roof (TAG_BUILT on an even key).
        let canopy = f(palette::with_alpha(daylight, TAG_PROP), Some(7));
        let roof = f(palette::with_alpha(daylight, TAG_BUILT), Some(6));
        assert!(l(canopy) < l(daylight) * 0.85, "a canopy is graded at night");
        assert!(l(roof) < l(daylight) * 0.85, "an unlit roof is graded at night");
        // The ground's own grade: nothing out here is brighter than the lawn.
        assert!(l(canopy) <= l(ground) + 1.0, "the canopy is not brighter than the lawn");
        assert!(l(roof) <= l(ground) + 1.0, "the roof is not brighter than the lawn");
        // A lit pane makes its own light and keeps its colour.
        let lit = palette::with_alpha(palette::rgb(255, 214, 138), 0xFE);
        let out = f(lit, Some(6));
        assert!(l(out) > l(lit) - 3.0, "a lit pane keeps its light");
        // A lane (TAG_BUILT on an odd key) is not a roof: it keeps the road pass's colour.
        let lane = f(palette::with_alpha(daylight, TAG_BUILT), Some(7));
        assert!(l(lane) > l(roof), "the lane is not graded as a building");
    }

    /// B298 r2: under the final look a wall keeps its shape at night: an unlit
    /// wall comes out brighter than under today's look (which graded it like the
    /// lawn), and the look leaves the ground's own night alone.
    #[test]
    fn the_final_look_keeps_walls_readable_at_night() {
        use crate::look::{testing, Look};
        let lum = |c: Color| 0.30 * palette::r(c) as f32 + 0.59 * palette::g(c) as f32 + 0.11 * palette::b(c) as f32;
        let tint = [0.16, 0.22, 0.57];
        let wall = palette::with_alpha(palette::rgb(150, 120, 100), TAG_BUILT);
        let grass = palette::with_alpha(palette::rgb(66, 135, 56), 0xFF);
        let today = testing::with(Look::Today, || {
            let lut = crate::light::lut(tint);
            (night_pixel(wall, &lut, &[]), night_pixel(grass, &lut, &[]))
        });
        let fin = testing::with(Look::Final, || {
            let lut = crate::light::lut(tint);
            (night_pixel(wall, &lut, &[]), night_pixel(grass, &lut, &[]))
        });
        assert!(lum(fin.0) > lum(today.0) + 4.0, "wall {:x} vs today {:x}", fin.0, today.0);
        assert!(lum(fin.0) > lum(fin.1), "the wall stands out from the lawn: {:x} vs {:x}", fin.0, fin.1);
        // Black outlines stay black under the grade.
        let ink = palette::with_alpha(palette::rgb(0, 0, 0), TAG_BUILT);
        testing::with(Look::Final, || {
            let lut = crate::light::lut(tint);
            assert_eq!(lut[0][0], 0);
            let _ = night_pixel(ink, &lut, &[]);
        });
    }

    /// B64: a pale surface (a concrete lot, plaza paving) must not glow next to
    /// the ground at night, must be untouched by day, and must not pop while
    /// the light moves through dusk.
    #[test]
    fn pale_ground_takes_the_night_like_the_rest() {
        let lum = |c: Color| {
            0.30 * palette::r(c) as f32 + 0.59 * palette::g(c) as f32 + 0.11 * palette::b(c) as f32
        };
        let night = crate::light::lut([0.16, 0.22, 0.57]);
        let grass = night_pixel(palette::with_alpha(palette::rgb(66, 135, 56), 0xFF), &night, &[]);
        for c in [
            palette::rgb(189, 188, 173),
            palette::rgb(215, 215, 220),
            palette::rgb(170, 175, 190),
            palette::rgb(240, 238, 230),
        ] {
            let out = night_pixel(palette::with_alpha(c, 0xFF), &night, &[]);
            assert!(
                lum(out) < lum(grass) * 1.35 + 6.0,
                "pale {:x} glows at night: {:x} vs ground {:x}",
                c,
                out,
                grass
            );
        }
        // A painted fountain's water goes dark with the lakes.
        let basin = night_pixel(palette::with_alpha(palette::rgb(60, 150, 200), TAG_BUILT), &night, &[]);
        assert!(lum(basin) < 40.0, "fountain water glows at night: {:x}", basin);
        // Noon: the identity ambient leaves every colour as it was.
        let noon = crate::light::lut([1.0, 1.0, 1.0]);
        let c = palette::with_alpha(palette::rgb(189, 188, 173), 0xFF);
        assert_eq!(night_pixel(c, &noon, &[]), c);
        // Dusk: a smooth ramp, no pops.
        let mut last: Option<Color> = None;
        for i in 0..=40 {
            let k = 1.0 - i as f32 * 0.02;
            let l = crate::light::lut([k * 0.8 + 0.2 * 0.16, k * 0.8 + 0.2 * 0.22, k * 0.8 + 0.2 * 0.57]);
            let out = night_pixel(c, &l, &[]);
            if let Some(p) = last {
                for ch in [palette::r, palette::g, palette::b] {
                    assert!((ch(out) as i32 - ch(p) as i32).abs() <= 8, "dusk pop at step {i}");
                }
            }
            last = Some(out);
        }
    }

    /// B104e: the dusk tint must not turn a smooth surface into speckle. A
    /// sweep of neighbouring greys has to come out as a smooth ramp — any local
    /// inversion or step bigger than a few levels is a hard threshold that a
    /// roof's own +/-4 grain would amplify into static.
    #[test]
    fn dusk_tint_keeps_a_smooth_surface_smooth() {
        let tint = [0.64f32, 0.51, 0.60];
        let lut = crate::light::lut(tint);
        let mut worst = (0i32, 0u8);
        let mut prev: Option<i32> = None;
        for v in 100u8..=220 {
            let c = palette::with_alpha(palette::rgb(v, v.saturating_sub(3), v.saturating_sub(7)), TAG_BUILT);
            let o = night_pixel(c, &lut, &[]);
            let r = palette::r(o) as i32;
            if let Some(p) = prev {
                let d = (r - p).abs();
                if d > worst.0 {
                    worst = (d, v);
                }
            }
            prev = Some(r);
        }
        assert!(
            worst.0 <= 8,
            "the dusk tint steps {} levels between v={} and its neighbour (roofs read as static)",
            worst.0,
            worst.1
        );
    }

    /// Two materials of the same brightness must not come out one colour at
    /// night (B58b item 7: "all buildings uniformly blue").
    #[test]
    fn night_keeps_materials_apart() {
        let lut = crate::light::lut([0.16, 0.22, 0.57]);
        let brick = night_pixel(palette::with_alpha(palette::rgb(150, 95, 80), TAG_BUILT), &lut, &[]);
        let slate = night_pixel(palette::with_alpha(palette::rgb(95, 100, 130), TAG_BUILT), &lut, &[]);
        assert!(
            palette::r(brick) > palette::r(slate) + 15,
            "brick {:x} and slate {:x} read the same at night",
            brick,
            slate
        );
        assert!(
            palette::b(slate) > palette::r(slate) + 6,
            "slate must stay cool: {:x}",
            slate
        );
    }

    /// B104b / D102: in alpine biome, no trees may float in the sky above the land line.
    #[test]
    fn alpine_biome_has_no_trees_above_the_land_line() {
        let (w, h) = (960usize, 540usize);
        let sky_frac = 0.30f32;
        let sky_h = crate::scene::sky_pixels(h, sky_frac);
        for seed in [3u64, 7, 11, 42] {
            let vp = map::world_for_viewport(w as i32, h as i32);
            let map = map::generate_with(seed, vp.w, vp.h, Some(map::Biome::Alpine)).unwrap();
            let scene = Scene::from_map_with_sky(
                map,
                SceneConfig {
                    width: w,
                    height: h,
                    seed,
                    mode: SceneMode::Sim,
                    cars: 0,
                    peds: 0,
                    buildings: 0,
                    rain: false,
                },
                sky_frac,
            );
            // 1. Any swaying trees captured for the scene must not reach high into the sky band
            if let Some(top) = scene.trees.top_row() {
                assert!(
                    top >= sky_h as i32 - 70,
                    "seed {seed}: tree reaches row {top}, which floats in sky band well above land line {sky_h}"
                );
            }
            // 2. In the composited frame, no tree pixels should overwrite the upper sky band
            let mut fb = Framebuffer::new(w, h);
            scene.composite(&mut fb);
            let px = scene.static_layer.px();
            for y in 0..(sky_h as i32 - 30).max(0) as usize {
                for x in 0..w {
                    let c = px[y * w + x];
                    if c != TRANSPARENT {
                        let a = palette::alpha(c);
                        assert_ne!(
                            a, TAG_PROP,
                            "seed {seed}: floating tree pixel at ({x},{y}) in upper sky band above land line {sky_h}"
                        );
                    }
                }
            }
        }
    }
}

/// B53: the gameday host: the stadium, or the biggest park when the city has no
/// stadium. Returns its index in `city`.
pub fn gameday_host(city: &[CityObj]) -> Option<usize> {
    use crate::city::{LandmarkKind, ObjKind};
    if let Some(i) = city
        .iter()
        .position(|o| matches!(o.kind, ObjKind::Landmark(LandmarkKind::Stadium)))
    {
        return Some(i);
    }
    city.iter()
        .enumerate()
        .filter(|(_, o)| matches!(o.kind, ObjKind::Park))
        .max_by_key(|(_, o)| o.w as i64 * o.h as i64)
        .map(|(i, _)| i)
}

/// B62: where a festival goes: the civic square, else the biggest park.
pub fn festival_host(city: &[CityObj]) -> Option<usize> {
    use crate::city::{LandmarkKind, ObjKind};
    if let Some(i) = city
        .iter()
        .position(|o| matches!(o.kind, ObjKind::Landmark(LandmarkKind::Plaza)))
    {
        return Some(i);
    }
    city.iter()
        .enumerate()
        .filter(|(_, o)| matches!(o.kind, ObjKind::Park) && o.w >= 3 && o.h >= 3)
        .max_by_key(|(_, o)| o.w as i64 * o.h as i64)
        .map(|(i, _)| i)
}

/// B87: where the composite's time goes, pass by pass, for the benches.
///
/// Set `CITYLIVE_PASS_TIME=1` and call [`report_pass_times`] (the spike's
/// `--water-bench` does) and every `composite_rect` adds its own per-pass
/// nanoseconds to a thread-local table. Off by default: one relaxed load and
/// one branch per pass.
pub mod pass_time {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    /// The passes, in the order `composite_rect` runs them.
    pub const NAMES: [&str; 24] = [
        "sky",
        "static blit",
        "cast shadows",
        "mask above land",
        "trees",
        "ending ground",
        "water overlay",
        "nightlife",
        "cloud shadows",
        "street/tech/camp",
        "(unused)",
        "spec/civic over",
        "cloud band",
        "rain",
        "ambient wash",
        "spec under",
        "move shadows",
        "actors",
        "traffic",
        "parked",
        "sites+rigs",
        "people",
        "boat haze",
        "mover draw",
    ];

    pub static ON: AtomicBool = AtomicBool::new(false);

    /// B269: one clock for every composite thread (so the passes add up to CPU time).
    static T: [AtomicU64; 24] = [const { AtomicU64::new(0) }; 24];

    /// Turn the clock on from the environment, once.
    pub fn enable_from_env() -> bool {
        let on = std::env::var_os("CITYLIVE_PASS_TIME").is_some();
        ON.store(on, Ordering::Relaxed);
        on
    }

    #[inline]
    pub fn on() -> bool {
        ON.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn add(i: usize, ns: u64) {
        T[i].fetch_add(ns, Ordering::Relaxed);
    }

    /// A stopwatch that only runs when the clock is on.
    pub struct Lap {
        on: bool,
        t: std::time::Instant,
    }

    impl Lap {
        pub fn new() -> Self {
            let on = on();
            Self { on, t: std::time::Instant::now() }
        }

        /// Charge the time since the last lap to pass `i`, and start again.
        pub fn mark(&mut self, i: usize) {
            if self.on {
                add(i, self.t.elapsed().as_nanos() as u64);
                self.t = std::time::Instant::now();
            }
        }
    }

    impl Default for Lap {
        fn default() -> Self {
            Self::new()
        }
    }

    pub fn take() -> [u64; 24] {
        std::array::from_fn(|i| T[i].swap(0, Ordering::Relaxed))
    }
}

/// B87: print the per-pass composite cost collected since the last call, over
/// `frames` frames, and reset it.
pub fn report_pass_times(frames: usize) {
    if !pass_time::on() {
        eprintln!("pass time: off (CITYLIVE_PASS_TIME={:?})", std::env::var("CITYLIVE_PASS_TIME"));
        return;
    }
    let t = pass_time::take();
    let n = frames.max(1) as f64;
    let total: u64 = t.iter().sum();
    println!("  composite passes, ms/frame over {frames} frames:");
    for (i, name) in pass_time::NAMES.iter().enumerate() {
        if t[i] == 0 {
            continue;
        }
        println!(
            "    {name:<18} {:>7.3} ms  ({:>4.1} %)",
            t[i] as f64 / 1e6 / n,
            t[i] as f64 * 100.0 / total.max(1) as f64
        );
    }
    println!("    {:<18} {:>7.3} ms", "sum", total as f64 / 1e6 / n);
}

/// B53: tailgaters along the front of a gameday host (a stadium lot or a park).
fn tailgate_row(fb: &mut Framebuffer, cam: &Camera, o: &CityObj, holiday: &crate::holiday::HolidayLook) {
    for i in 0..3u32 {
        let gx = o.x as f32 + 1.0 + i as f32 * (o.w as f32 / 3.0);
        let gy = (o.y + o.h) as f32 + 1.0;
        crate::holiday::tailgate(
            fb,
            cam,
            gx,
            gy,
            o.level,
            holiday,
            (o.x as u32).wrapping_mul(31) ^ (o.y as u32) ^ i,
        );
    }
}

#[cfg(test)]
mod b183_tests {
    use super::*;

    /// B298 r2: the final look grades the band with the land's grade for the
    /// light it was painted for; today's leaves it as painted.
    #[test]
    fn the_final_look_grades_the_sky_with_the_land() {
        use crate::look::{testing, Look};
        let run = |look: Look| {
            testing::with(look, || {
                let mut scene = Scene::new_with_sky(
                    SceneConfig { width: 320, height: 200, seed: 3, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
                    0.30,
                );
                scene.set_light_quiet([0.16, 0.22, 0.57], 0.0);
                let (w, h) = (scene.width(), scene.sky_height());
                let mut sky = Framebuffer::new(w, h);
                sky.px_mut().iter_mut().for_each(|p| *p = palette::rgb(20, 30, 60));
                crate::look::grade_band(sky.px_mut(), [0.16, 0.22, 0.57]);
                scene.set_sky(sky);
                scene.sky.px()[0]
            })
        };
        assert_eq!(run(Look::Today), palette::rgb(20, 30, 60));
        let f = run(Look::Final);
        assert!(palette::b(f) > 60 && palette::g(f) > 30, "the night band is lifted blue like the land: {f:x}");
    }

    /// B183: the haze row of a uniform band bottom is that colour at every
    /// column, edges included. The old running sum carried a constant offset
    /// (left edge minus right edge) into every column.
    #[test]
    fn the_haze_row_is_the_band_bottom_with_no_offset() {
        let (w, h) = (700usize, 6usize);
        let a = palette::rgb(120, 160, 90);
        let b = palette::rgb(60, 90, 200);
        let mut sky = Framebuffer::new(w, h);
        for x in 0..w {
            sky.px_mut()[(h - 1) * w + x] = a;
        }
        let row = haze_row_of(&sky);
        assert!(row.iter().all(|&c| c & 0xFFFFFF == a & 0xFFFFFF), "a flat row must stay that colour");
        // Left half a, right half b: the far ends are their own colour exactly.
        for x in w / 2..w {
            sky.px_mut()[(h - 1) * w + x] = b;
        }
        let row = haze_row_of(&sky);
        assert_eq!(row[0] & 0xFFFFFF, a & 0xFFFFFF);
        assert_eq!(row[w - 1] & 0xFFFFFF, b & 0xFFFFFF);
        assert_eq!(row[100] & 0xFFFFFF, a & 0xFFFFFF);
        assert_eq!(row[600] & 0xFFFFFF, b & 0xFFFFFF);
    }

    /// B183: the band's far plain takes the colour of the land drawn at the
    /// back of the map: a pink world gets a pink far plain at the land line,
    /// the band above the strip's ragged edge is untouched, and the land fades
    /// into exactly that colour.
    #[test]
    fn the_far_plain_takes_the_back_lands_colour() {
        let (w, h) = (640usize, 360usize);
        let mut scene = Scene::new_with_sky(
            SceneConfig {
                width: w,
                height: h,
                seed: 7,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            },
            0.30,
        );
        let sky_h = scene.sky_height();
        assert!(sky_h > 40);
        if scene.horizon() == Horizon::Coast {
            scene.horizon = Horizon::Fields;
        }
        let ground = palette::rgb(200, 110, 150);
        for y in sky_h..h {
            for x in 0..w {
                scene.static_layer.px_mut()[y * w + x] = ground;
            }
        }
        scene.water_mask.iter_mut().for_each(|b| *b = 0);
        let land = scene.back_land_colour().expect("land at the back");
        let plain = palette::rgb(70, 140, 80);
        let blue = palette::rgb(110, 160, 230);
        let fg = crate::horizon::far_ground_h(sky_h as i32) as usize;
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                sky.px_mut()[y * w + x] = if y + fg >= sky_h { plain } else { blue };
            }
        }
        scene.set_sky(sky);
        let ch = |c: Color, s: u32| ((c >> s) & 0xFF) as i32;
        for x in [0usize, 200, 639] {
            let got = scene.sky.px()[(sky_h - 1) * w + x];
            let want = land[x];
            for s in [16, 8, 0] {
                assert!((ch(got, s) - ch(want, s)).abs() <= 6, "x {x}: plain {got:06x} vs land {want:06x}");
            }
            // The haze the land fades into is that same colour.
            let hz = scene.haze_row[x];
            for s in [16, 8, 0] {
                assert!((ch(hz, s) - ch(got, s)).abs() <= 6, "x {x}: haze {hz:06x} vs plain {got:06x}");
            }
        }
        assert_eq!(scene.sky.px()[0], blue, "the sky above the plain is untouched");
        // The edge above the strip is not a straight line: the first row it
        // changes wanders by column.
        let first = |x: usize| (0..sky_h).find(|&y| scene.sky.px()[y * w + x] != blue).unwrap_or(sky_h);
        let rows: Vec<usize> = (0..w).step_by(16).map(first).collect();
        let (lo, hi) = (rows.iter().min().unwrap(), rows.iter().max().unwrap());
        assert!(hi - lo >= 3, "the strip's top edge is a straight line ({lo}..{hi})");
    }
}

#[cfg(test)]
mod b220_tests {
    use super::*;

    fn pink_world_with_a_river(w: usize, h: usize, river: std::ops::Range<usize>, slope: f32) -> (Scene, usize) {
        let mut scene = Scene::new_with_sky(
            SceneConfig { width: w, height: h, seed: 7, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.30,
        );
        let sky_h = scene.sky_height();
        if scene.horizon() == Horizon::Coast {
            scene.horizon = Horizon::Fields;
        }
        let ground = palette::rgb(200, 110, 150);
        let water = palette::rgb(40, 110, 170);
        scene.water_mask.iter_mut().for_each(|b| *b = 0);
        for y in sky_h..h {
            // The river runs down-right at `slope` px per row under the line.
            let off = ((y - sky_h) as f32 * slope) as usize;
            for x in 0..w {
                let i = y * w + x;
                let wet = x >= river.start + off && x < river.end + off;
                scene.static_layer.px_mut()[i] = if wet { water } else { ground };
                if wet {
                    scene.water_mask[i / 64] |= 1 << (i % 64);
                }
            }
        }
        (scene, sky_h)
    }

    fn band(w: usize, sky_h: usize) -> Framebuffer {
        let fg = crate::horizon::far_ground_h(sky_h as i32) as usize;
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                sky.px_mut()[y * w + x] =
                    if y + fg >= sky_h { palette::rgb(70, 140, 80) } else { palette::rgb(110, 160, 230) };
            }
        }
        sky
    }

    /// B220: a river that crosses the land line runs on into the band's far
    /// plain: the band's bottom row is its water, exactly where the map's
    /// water meets the line and in the colour that water fades into; higher up
    /// it is narrower and it keeps the course it had in the map; the land next
    /// to it still fades into land (the haze row leaves the river out).
    #[test]
    fn a_river_at_the_line_runs_on_into_the_far_plain() {
        let (w, h) = (900usize, 1440usize);
        let (mut scene, sky_h) = pink_world_with_a_river(w, h, 400..460, 1.5);
        scene.set_horizon_air(palette::rgb(150, 180, 220));
        scene.set_sky(band(w, sky_h));
        let fw = scene.far_water.as_ref().expect("the river reaches the line");
        assert_eq!(fw.spans.len(), 1, "one river: {:?}", fw.spans);
        let sp = &fw.spans[0];
        assert!((sp.x0 - 401).abs() <= 2 && (sp.x1 - 461).abs() <= 2, "span {:?}", sp);
        assert!((sp.slope - 1.5).abs() < 0.15, "course {}", sp.slope);
        let colour = fw.colour;
        let bluish = |c: Color| palette::b(c) as i32 > palette::r(c) as i32 + 20;
        // The bottom row: water across the river, exactly the fade colour mid-river.
        let bottom = &scene.sky.px()[(sky_h - 1) * w..sky_h * w];
        assert_eq!(bottom[431] & 0xFF_FFFF, colour & 0xFF_FFFF, "mid-river on the line");
        assert!(!bluish(bottom[300]) && !bluish(bottom[560]), "the land beside it stays land");
        // Water in the map fades to the same colour; the land haze stays land.
        assert_eq!(scene.solid_air().water, Some(colour));
        assert!(!bluish(scene.haze_row[431]), "haze row on the river column {:06x}", scene.haze_row[431]);
        // Higher up: still there, narrower, and further left (the course runs on).
        let fg = crate::horizon::far_ground_h(sky_h as i32) as usize;
        let row_span = |y: usize| {
            let r = &scene.sky.px()[y * w..(y + 1) * w];
            let xs: Vec<usize> = (0..w).filter(|&x| bluish(r[x]) && palette::b(r[x]) < 225).collect();
            let mid = xs.iter().sum::<usize>() as f32 / xs.len().max(1) as f32;
            (mid, xs.len())
        };
        let (_, n0) = row_span(sky_h - 1);
        let (_, n1) = row_span(sky_h - fg / 2);
        assert!(n1 > 0 && n1 < n0, "narrower with distance: {n0} -> {n1}");
        // Just above the line it carries on up-left, as it ran down-right in the map.
        let (c0, _) = row_span(sky_h - 1);
        let (c4, _) = row_span(sky_h - 5);
        assert!(c4 < c0 - 2.0, "keeps its course up the band: {c0} -> {c4}");
    }

    /// B220: no water at the line, nothing changes: no far water, and water
    /// in the haze still fades into the far plain as before.
    #[test]
    fn no_river_at_the_line_no_far_water() {
        let (w, h) = (900usize, 400usize);
        let (mut scene, sky_h) = pink_world_with_a_river(w, h, 0..0, 0.0);
        scene.set_sky(band(w, sky_h));
        assert!(scene.far_water.is_none());
        assert_eq!(scene.solid_air().water, None);
    }

    /// B220: the haze row with columns skipped is the blur of the row with
    /// those columns filled from the land at their two ends.
    #[test]
    fn the_haze_row_leaves_the_river_out() {
        let (w, h) = (600usize, 3usize);
        let land = palette::rgb(120, 160, 90);
        let water = palette::rgb(30, 90, 220);
        let mut sky = Framebuffer::new(w, h);
        let mut skip = vec![false; w];
        for x in 0..w {
            let wet = (280..330).contains(&x);
            sky.px_mut()[(h - 1) * w + x] = if wet { water } else { land };
            skip[x] = wet;
        }
        let row = haze_row_skip(&sky, &skip);
        assert!(row.iter().all(|&c| c & 0xFF_FFFF == land & 0xFF_FFFF), "the river leaks into the haze");
        let plain = haze_row_of(&sky);
        assert_ne!(plain[300] & 0xFF_FFFF, land & 0xFF_FFFF, "without the skip it would");
    }
}

/// B309 r2: a pane recorded anew whose old copy was never painted keeps only
/// which glass is hidden from the old one: its pixels and, per pixel, the window
/// and the room each is in. The batch-6 merge carried `px` and `seg_of` but left
/// the new pane's full-length `room_of` (B249 came after B269 wrote this), so a
/// lit window read its room at a column outside it: index out of bounds at
/// `scene.rs` "let c = (px - sg.x0) as usize" and the wallpaper died 53 s into
/// the owner's desktop save (the gate's light-change on v040: the loop published 3
/// frames in 15 minutes).
pub(crate) fn carry_hidden_glass(old: crate::windows::KitPane, new: crate::windows::KitPane) -> crate::windows::KitPane {
    crate::windows::KitPane { px: old.px, seg_of: old.seg_of, room_of: old.room_of, ..new }
}

/// B240 r2: keep only the glass each kit pane still owns once everything is
/// drawn: the pixels whose depth still holds the key its building was drawn
/// with (`KitPane::zkey`). A pane a nearer building hides entirely is dropped; a
/// half-hidden one is judged (sliver rule, bounds, tone) by what is seen.
pub fn prune_kit_panes(
    kit: Vec<(u32, crate::windows::KitPane)>,
    depth: Option<&[u16]>,
    w: usize,
) -> Vec<(u32, crate::windows::KitPane)> {
    let Some(depth) = depth else { return kit };
    let mut out = Vec::with_capacity(kit.len());
    for (key, mut p) in kit {
        if p.zcols.is_empty() {
            out.push((key, p));
            continue;
        }
        let keep: Vec<bool> =
            p.px.iter().map(|&(x, y)| p.owns(Some(depth), w, p.ox as i32 + x as i32, p.oy as i32 + y as i32)).collect();
        if keep.iter().all(|&k| k) {
            out.push((key, p));
            continue;
        }
        if !keep.iter().any(|&k| k) {
            continue;
        }
        let has_seg = p.seg_of.len() == p.px.len();
        // B6-panic: `room_of` is per glass pixel too. It was left at the full
        // length, so after a half-hidden pane was pruned `room_of[pidx]` named
        // another pixel's room and `rooms[k]` was read at a column outside it
        // (index out of bounds in the lit-window interiors at night).
        let has_room = p.room_of.len() == p.px.len();
        let mut px = Vec::with_capacity(p.px.len());
        let mut seg_of = Vec::new();
        let mut room_of = Vec::new();
        for (j, &q) in p.px.iter().enumerate() {
            if keep[j] {
                px.push(q);
                if has_seg {
                    seg_of.push(p.seg_of[j]);
                }
                if has_room {
                    room_of.push(p.room_of[j]);
                }
            }
        }
        p.px = px;
        if has_seg {
            p.seg_of = seg_of;
        }
        if has_room {
            p.room_of = room_of;
        }
        out.push((key, p));
    }
    out
}

#[cfg(test)]
mod b269_flush_tests {
    use super::*;

    /// A repaint of only the top of a turbine must draw it: its tile is far below (it was culled).
    #[test]
    fn a_small_repaint_keeps_the_top_of_a_turbine() {
        let mut scene = Scene::new_with_sky(
            SceneConfig { width: 1280, height: 720, seed: 9, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.0,
        );
        let (w, h) = (scene.map.w, scene.map.h);
        let (x, y) = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .find(|&(x, y)| {
                let (hx, hy, _) = crate::tech::turbine_hub(&scene.cam, &scene.map, x, y);
                (300.0..900.0).contains(&hx) && (330.0..450.0).contains(&hy)
            })
            .expect("a tile on screen");
        scene.set_tech(&crate::tech::TechLook { turbines: vec![(x, y)], ..Default::default() });
        scene.set_turbines(vec![(x, y)]);
        scene.flush_dirty();
        let (hx, hy, _) = crate::tech::turbine_hub(&scene.cam, &scene.map, x, y);
        let whole = [Rect::from_size(scene.width(), scene.height())];
        scene.reflush_check(&whole, false, false);
        let top = [Rect::new(hx as i32 - 8, hy as i32 - 14, hx as i32 + 8, hy as i32 + 4)];
        let red = palette::rgb(0xd8, 0x3a, 0x30);
        let lit = |s: &Scene| (top[0].y0..top[0].y1).any(|y| (top[0].x0..top[0].x1).any(|x| s.static_layer.px()[y as usize * s.width() + x as usize] & 0xff_ffff == red & 0xff_ffff));
        assert!(lit(&scene), "the turbine's lamp is in the layer");
        assert_eq!(scene.reflush_check(&top, false, false), (0, 0, 0));
        assert!(lit(&scene));
    }
}

#[cfg(test)]
mod b207_r3_tests {
    use super::*;

    fn bare(w: usize, h: usize) -> Scene {
        let mut scene = Scene::new_with_sky(
            SceneConfig { width: w, height: h, seed: 7, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.30,
        );
        if scene.horizon() == Horizon::Coast {
            scene.horizon = Horizon::Fields;
        }
        scene
    }

    /// The far plain is regraded from the land in the light it is shown in,
    /// even when the band arrives before that light (most shot tools hand the
    /// sky over first): no daylight-green strip along a night horizon.
    #[test]
    fn a_band_handed_over_before_its_light_is_regraded_in_that_light() {
        let (w, h) = (640usize, 360usize);
        let mut scene = bare(w, h);
        let sky_h = scene.sky_height();
        let ground = palette::rgb(90, 170, 70);
        for y in sky_h..h {
            for x in 0..w {
                scene.static_layer.px_mut()[y * w + x] = ground;
            }
        }
        scene.water_mask.iter_mut().for_each(|b| *b = 0);
        let fg = crate::horizon::far_ground_h(sky_h as i32) as usize;
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                sky.px_mut()[y * w + x] = if y + fg >= sky_h { palette::rgb(70, 140, 80) } else { palette::rgb(20, 30, 60) };
            }
        }
        // Day light on the scene, then the night band, then the night light.
        scene.set_light_state(LightState { ambient: [1.0, 1.0, 1.0], ..scene.light });
        scene.set_sky(sky);
        let day_plain = scene.sky.px()[(sky_h - 1) * w + 200];
        let night = [0.10f32, 0.13, 0.30];
        scene.set_light_state(LightState { ambient: night, glow: 0.8, ..scene.light });
        let got = scene.sky.px()[(sky_h - 1) * w + 200];
        let want = scene.back_land_colour().expect("land")[200];
        let ch = |c: Color, s: u32| ((c >> s) & 0xFF) as i32;
        for s in [16, 8, 0] {
            assert!((ch(got, s) - ch(want, s)).abs() <= 6, "night plain {got:06x} vs night land {want:06x} (day plain {day_plain:06x})");
        }
        assert!(ch(got, 8) + 40 < ch(day_plain, 8), "the night plain {got:06x} must be far darker than the day one {day_plain:06x}");
        // The land fades into the same colour.
        let hz = scene.haze_row()[200];
        for s in [16, 8, 0] {
            assert!((ch(hz, s) - ch(got, s)).abs() <= 6, "haze {hz:06x} vs plain {got:06x}");
        }
    }

    /// A strike sampled at the wallpaper's frame rate: the scene is lit at the
    /// stroke peaks, dark between them, never more than `FLASH_RELIGHTS` lit
    /// relights a flash, and the hold is clear again when the flash is over.
    #[test]
    fn the_scene_relights_at_most_three_times_a_flash_and_goes_dark_between_strokes() {
        let strokes = [0.0f32, 0.047, 0.093, 0.147];
        let flash = |t: f32| -> f32 {
            strokes.iter().filter(|&&s| t >= s).map(|&s| (-(t - s) / 0.03).exp()).fold(0.0, f32::max) * 0.45
        };
        for fps in [10.0f32, 30.0, 60.0, 240.0] {
            let mut hold = FlashHold::default();
            let (mut changes, mut last, mut dark_between) = (0u32, 0.0f32, false);
            let mut lit_before = false;
            let mut t = 0.002;
            while t < 0.4 {
                let h = hold.follow(flash(t));
                assert!(h == 0.0 || h >= 0.06, "{fps} fps: held {h} below the floor");
                if h > 0.0 && h != last {
                    changes += 1;
                }
                if h == 0.0 && lit_before && t < 0.15 {
                    dark_between = true;
                }
                lit_before |= h > 0.0;
                last = h;
                t += 1.0 / fps;
            }
            assert!(hold.relights <= FLASH_RELIGHTS && changes <= FLASH_RELIGHTS as u32, "{fps} fps: {} relights, {changes} lit changes", hold.relights);
            assert!(lit_before, "{fps} fps: the flash never lit the scene");
            if fps >= 30.0 {
                assert!(dark_between, "{fps} fps: the scene never went dark between strokes");
            }
            assert_eq!(hold.follow(0.0), 0.0);
            assert_eq!(hold.relights, 0);
        }
    }

    /// The flash lights a sky-facing surface most, a wall facing the strike
    /// less, a wall facing away hardly at all, leaves a lit pane alone and
    /// lifts the band towards the flash's blue-white: solid, not milky.
    #[test]
    fn the_flash_lights_roofs_and_facing_walls_and_keeps_windows_and_far_walls() {
        let (w, h) = (320usize, 180usize);
        let mut scene = bare(w, h);
        let sky_h = scene.sky_height();
        let n = w * h;
        let wall = palette::with_alpha(palette::rgb(60, 64, 80), TAG_BUILT);
        let pane = palette::with_alpha(palette::rgb(230, 170, 90), 0xFE);
        scene.static_layer.clear(TRANSPARENT);
        for y in sky_h..h {
            for x in 0..w {
                scene.static_layer.px_mut()[y * w + x] = wall;
            }
        }
        let row = sky_h + 20;
        let (roof_x, lit_x, away_x, pane_x) = (40usize, 41usize, 42usize, 43usize);
        scene.static_layer.px_mut()[row * w + pane_x] = pane;
        let mut faces = vec![0u8; n.div_ceil(4)];
        let mut set = |i: usize, f: u8| faces[i >> 2] |= f << ((i & 3) * 2);
        set(row * w + roof_x, crate::shadow::FACE_ROOF);
        // A strike on the left lights the +y faces (they look left).
        set(row * w + lit_x, crate::shadow::FACE_Y);
        set(row * w + away_x, crate::shadow::FACE_X);
        scene.flash_faces = Some(faces);
        scene.ambient.flash = 0.4;
        scene.ambient.flash_kind = 1;
        scene.ambient.flash_x = 100; // left of the frame
        scene.rebuild_flash_cols();
        assert_eq!(scene.flash_side, Some(0));
        let night = palette::rgb(40, 44, 70);
        let mut fb = Framebuffer::new(w, h);
        fb.px_mut().iter_mut().for_each(|p| *p = night);
        fb.px_mut()[row * w + pane_x] = palette::rgb(230, 170, 90);
        scene.draw_flash_light(&mut fb, Rect::from_size(w, h));
        let lum = |c: Color| palette::r(c) as u32 * 3 + palette::g(c) as u32 * 6 + palette::b(c) as u32;
        let at = |x: usize, y: usize| fb.px()[y * w + x];
        let (roof, lit, away) = (lum(at(roof_x, row)), lum(at(lit_x, row)), lum(at(away_x, row)));
        let base = lum(night);
        assert!(roof > lit + 40 && lit > away + 40, "roof {roof} > lit wall {lit} > far wall {away}");
        assert!(away < base + base / 8, "a wall facing away stays dark ({away} vs {base})");
        assert!(roof > base * 2, "a roof takes the flash ({roof} vs {base})");
        assert_eq!(at(pane_x, row) & 0xFFFFFF, palette::rgb(230, 170, 90) & 0xFFFFFF, "a lit pane keeps its glow");
        // The flash is a cold light: a lit roof is bluer than it is red.
        let r = at(roof_x, row);
        assert!(palette::b(r) > palette::r(r));
        // The band near the top is lifted towards the flash's white.
        let sky_px = at(100, 2);
        assert!(lum(sky_px) > base + 30, "the cloud deck is lit ({sky_px:06x})");
    }
}

/// B249: a kit window's own hash, from where it is on screen (stable across
/// redraws of the same building).
fn kit_window_hash(p: &crate::windows::KitPane, k: usize) -> u32 {
    let (x, y) = p
        .rooms
        .get(k)
        .map(|sg| (p.ox as i32 + sg.x0 as i32, p.oy as i32 + sg.top.first().copied().unwrap_or(0) as i32))
        .unwrap_or((p.ox as i32, p.oy as i32));
    crate::interiors::mix32((x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA6B) ^ p.spr.wrapping_mul(0xC2B2_AE35))
}

/// B249: what a building's windows show, from its kind. The horizon belt (no
/// lot) is homes and offices.
fn window_use(kind: Option<(ObjKind, u32)>, key: u32) -> crate::interiors::Use {
    use crate::interiors::Use;
    match kind {
        Some((k, seed)) => match k {
            ObjKind::House | ObjKind::Townhouse | ObjKind::Apartment | ObjKind::LogCabin | ObjKind::Motel | ObjKind::Barn => Use::Home,
            ObjKind::Store | ObjKind::Shop | ObjKind::Dealership | ObjKind::GasStation | ObjKind::DriveThrough | ObjKind::CarWash => {
                // Some of the high street is cafés and restaurants.
                if crate::interiors::mix32(seed ^ 0xEA7) % 3 == 0 { Use::Eat } else { Use::Shop }
            }
            ObjKind::Tower => Use::Office,
            _ => Use::Office,
        },
        None => {
            if crate::interiors::mix32(key) % 3 == 0 {
                Use::Office
            } else {
                Use::Home
            }
        }
    }
}

/// B249: a tower is offices on most floors and flats on some; everything else
/// is what its kind says.
fn mixed_use(use_: crate::interiors::Use, flat: u32) -> crate::interiors::Use {
    if use_ == crate::interiors::Use::Office && crate::interiors::mix32(flat ^ 0x70E) % 10 < 3 {
        crate::interiors::Use::Home
    } else {
        use_
    }
}

#[cfg(test)]
mod b261_tests {
    use super::*;

    /// B261: `set_fixtures` runs every frame with the fixtures it already has; it
    /// must not rescan the map then, and a tile set in between must still reach
    /// the claims and the derived trees by the next call (what it did while it
    /// rebuilt them every frame).
    #[test]
    fn same_fixtures_each_frame_keep_the_planting_current() {
        let mut scene = Scene::new_with_sky(
            SceneConfig { width: 640, height: 480, seed: 9, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.0,
        );
        scene.set_fixtures(crate::rail::Fixtures::default());
        // Open a road through the first tile that holds a prop.
        let (w, h) = (scene.map.w, scene.map.h);
        let (tx, ty) = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .find(|&(x, y)| scene.map.at(x, y).prop != map::Prop::None)
            .expect("a prop somewhere");
        let mut t = scene.map.at(tx, ty);
        t.prop = map::Prop::None;
        scene.set_tile(tx, ty, t);
        assert!(scene.planting_stale);
        scene.set_fixtures(crate::rail::Fixtures::default());
        assert!(!scene.planting_stale);
        let (claims, derived) = (scene.claims.clone(), scene.derived.clone());
        scene.rebuild_planting();
        assert!(claims == scene.claims && derived == scene.derived, "kept planting equals a fresh rebuild");
        // And with nothing set since, a further call leaves it alone.
        scene.set_fixtures(crate::rail::Fixtures::default());
        assert!(!scene.planting_stale);
    }
}

#[cfg(test)]
mod b268_tests {
    use super::*;

    fn sun_light(alt: f64, az: f64) -> LightState {
        let mut ls = LightState::default();
        ls.sun = crate::light::Orb::new(alt, az);
        ls.dir_strength = 0.85;
        ls.ambient = [0.95, 0.94, 0.90];
        ls.hour = 14.0;
        ls
    }

    #[test]
    fn cloud_shadows_cross_horizon_onto_far_ground_water_and_towers() {
        let (w, h) = (900usize, 1440usize);
        let mut scene = Scene::new_with_sky(
            SceneConfig { width: w, height: h, seed: 7, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.30,
        );
        let sky_h = scene.sky_height();
        if scene.horizon() == Horizon::Coast {
            scene.horizon = Horizon::Fields;
        }
        let ground = palette::rgb(190, 155, 115);
        let water = palette::rgb(50, 120, 175);
        scene.water_mask.iter_mut().for_each(|b| *b = 0);
        for y in sky_h..h {
            for x in 0..w {
                let i = y * w + x;
                let wet = (300..560).contains(&x);
                scene.static_layer.px_mut()[i] = if wet { water } else { ground };
                if let Some(d) = scene.static_layer.depth_mut() {
                    d[i] = 101;
                }
                if wet {
                    scene.water_mask[i / 64] |= 1 << (i % 64);
                }
            }
        }
        // Place tall tower blocks rising well above the land line (`sky_h`) without blocking `far_ground` or the river.
        let wall = palette::with_alpha(palette::rgb(205, 165, 120), crate::framebuffer::TAG_BUILT);
        for y in (sky_h - 90)..(sky_h + 60) {
            for x in (100..240).chain(640..780) {
                let i = y * w + x;
                scene.static_layer.px_mut()[i] = wall;
                if let Some(d) = scene.static_layer.depth_mut() {
                    d[i] = 200; // even key => building
                }
            }
        }
        scene.above_top = scene.above_top.min((sky_h as i32 - 110).max(0));
        let fg = crate::horizon::far_ground_h(sky_h as i32) as usize;
        let sky_c = palette::rgb(110, 160, 230);
        let plain_c = palette::rgb(160, 135, 100);
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                sky.px_mut()[y * w + x] = if y + fg >= sky_h { plain_c } else { sky_c };
            }
        }
        scene.set_sky(sky);
        scene.retint_static();
        scene.set_horizon_air(palette::rgb(150, 180, 220));
        scene.set_clouds(0.65, 0.0);
        scene.set_cloud_wind(270.0, 60.0);
        scene.set_light_state(sun_light(78.0, 195.0));
        while scene.shadow_tick(1.0) {}

        // Advance cloud drift until shadows cross tower, far ground and far river.
        let mut far_ground_dark = 0usize;
        let mut far_water_dark = 0usize;
        let mut tower_dark = 0usize;
        let mut shaded = Framebuffer::new(w, h);
        let mut clear = Framebuffer::new(w, h);
        let is_tower_x = |x: usize| (100..240).contains(&x) || (640..780).contains(&x);
        let diff = |clear: &Framebuffer, shaded: &Framebuffer, x: usize, y: usize| -> i32 {
            let a = clear.px()[y * w + x];
            let b = shaded.px()[y * w + x];
            (palette::r(a) as i32 - palette::r(b) as i32)
                .max(palette::g(a) as i32 - palette::g(b) as i32)
                .max(palette::b(a) as i32 - palette::b(b) as i32)
                .max(0)
        };
        for step in 0..20 {
            if step > 0 {
                scene.cloud_tick(1.5);
            }
            scene.set_cloud_shadows(false);
            scene.composite(&mut clear);
            scene.set_cloud_shadows(true);
            scene.composite(&mut shaded);
            let mut td = 0usize;
            for y in (sky_h - 85)..(sky_h - 15) {
                for x in 0..w {
                    if is_tower_x(x) && diff(&clear, &shaded, x, y) > 4 {
                        td += 1;
                    }
                }
            }
            let mut fg_d = 0usize;
            let mut fw_d = 0usize;
            for y in (sky_h - 10)..sky_h {
                for x in 0..w {
                    if is_tower_x(x) {
                        continue;
                    }
                    if diff(&clear, &shaded, x, y) > 3 {
                        if (315..545).contains(&x) {
                            fw_d += 1;
                        } else {
                            fg_d += 1;
                        }
                    }
                }
            }
            tower_dark = td;
            far_ground_dark = fg_d;
            far_water_dark = fw_d;
            if tower_dark > 50 && far_ground_dark > 20 && far_water_dark > 10 {
                break;
            }
        }
        assert!(tower_dark > 50, "tower above land line received too little cloud shadow ({tower_dark} px)");
        assert!(far_ground_dark > 20, "far ground above land line received no cloud shadow ({far_ground_dark} px)");
        assert!(far_water_dark > 10, "far river above land line received no cloud shadow ({far_water_dark} px)");

        // Upper open sky must never take a dark shadow slab.
        let mut sky_dark = 0usize;
        for y in 0..(sky_h / 3) {
            for x in 0..w {
                if is_tower_x(x) {
                    continue;
                }
                if diff(&clear, &shaded, x, y) > 2 {
                    sky_dark += 1;
                }
            }
        }
        assert_eq!(sky_dark, 0, "upper sky took {sky_dark} shadow pixels");

        // Partial strip composite straddling `sky_h` must match full `composite` bit-for-bit.
        let mut partial = clear.clone();
        scene.composite(&mut partial);
        // Re-composite in two rectangles split across `sky_h - 40` and `sky_h`.
        let mut strip = Framebuffer::new(w, h);
        strip.clear(0);
        for r in [
            Rect::new(0, 0, w as i32, sky_h as i32 - 30),
            Rect::new(0, sky_h as i32 - 30, w as i32, sky_h as i32 + 40),
            Rect::new(0, sky_h as i32 + 40, w as i32, h as i32),
        ] {
            scene.composite_rect(&mut strip, r);
        }
        let mut mismatches = 0usize;
        for i in 0..(w * h) {
            if strip.px()[i] != shaded.px()[i] {
                mismatches += 1;
            }
        }
        assert_eq!(mismatches, 0, "{mismatches} px differ between partial and full composite across horizon");
    }

    #[test]
    fn depot_cut_by_horizon_leaves_no_orphan_gravel_slab() {
        let (w, h) = (960usize, 720usize);
        let vp = map::world_for_viewport(w as i32, h as i32);
        let map = TileMap::fill(vp.w, vp.h, map::Tile::new(4, map::Kind::Grass), 5);
        let mut scene = Scene::from_map_with_sky(
            map,
            SceneConfig { width: w, height: h, seed: 5, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.30,
        );
        let land_y = scene.sky_height() as i32;
        // Find a tile near the middle whose top projects right onto `land_y`.
        let (dx, dy) = (3..scene.map.h - 6)
            .flat_map(|ty| (3..scene.map.w - 6).map(move |tx| (tx, ty)))
            .min_by_key(|&(tx, ty)| {
                let z = crate::iso::level_px(scene.map.at(tx, ty).min_level() as f32);
                let py = scene.cam.project(tx as f32 + 0.5, ty as f32 + 0.5, z).1 as i32;
                let center_bias = (tx - scene.map.w / 2).abs();
                (py - land_y).abs() * 16 + center_bias
            })
            .expect("a tile near land_y");
        let mut fixtures = crate::rail::Fixtures::default();
        fixtures.transit.depot = Some((dx.max(3), dy, 4, 4));
        scene.set_fixtures(fixtures);
        scene.flush_dirty();

        // Check tiles on the front rows (`ty + 2..ty + 4`) below the land line: no orphan gravel slab.
        let gravel_rgb = palette::rgb(0x7a, 0x74, 0x6a) & 0x00FF_FFFF;
        let mut gravel_px = 0usize;
        for y in (land_y as usize)..h {
            for x in 0..w {
                let c = scene.static_layer.px()[y * w + x] & 0x00FF_FFFF;
                if c == gravel_rgb {
                    gravel_px += 1;
                }
            }
        }
        assert_eq!(gravel_px, 0, "horizon-cut depot left {gravel_px} raw gravel slab pixels below land_y");
    }

    #[test]
    fn horizon_40_row_step_stays_within_two_levels() {
        let (w, h) = (900usize, 1440usize);
        let mut scene = Scene::new_with_sky(
            SceneConfig { width: w, height: h, seed: 23, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false },
            0.30,
        );
        let sky_h = scene.sky_height();
        scene.horizon = Horizon::Dunes;
        // Distinct near-horizon sand vs deeper-map green/brown ground (mirrors a real city map),
        // plus a river and towers crossing `sky_h`.
        let near_sand = palette::rgb(200, 180, 138);
        let deep_ground = palette::rgb(138, 126, 98);
        let water = palette::rgb(45, 115, 175);
        let tower = palette::with_alpha(palette::rgb(90, 120, 150), crate::framebuffer::TAG_BUILT);
        scene.water_mask.iter_mut().for_each(|b| *b = 0);
        for y in (sky_h - 60).max(0)..h {
            for x in 0..w {
                let i = y * w + x;
                if (700..770).contains(&x) && y >= sky_h - 60 {
                    scene.static_layer.px_mut()[i] = tower;
                    if let Some(d) = scene.static_layer.depth_mut() {
                        d[i] = crate::actors::static_key(100, false);
                    }
                    continue;
                }
                if y < sky_h {
                    continue;
                }
                let wet = (400..460).contains(&x);
                if wet {
                    scene.static_layer.px_mut()[i] = water;
                    scene.water_mask[i / 64] |= 1 << (i % 64);
                } else {
                    scene.static_layer.px_mut()[i] = if y < sky_h + 44 { near_sand } else { deep_ground };
                }
            }
        }
        let fg = crate::horizon::far_ground_h(sky_h as i32) as usize;
        let make_sky = |air_c: Color, hill_c: Color, plain_c: Color| {
            let mut sky = Framebuffer::new(w, sky_h);
            for y in 0..sky_h {
                for x in 0..w {
                    let c = if y + fg >= sky_h {
                        // Textured dunes above the line.
                        let jit = if (x + y * 3) % 5 == 0 { 1.15 } else { 0.88 };
                        palette::shade(plain_c, jit)
                    } else {
                        hill_c
                    };
                    sky.px_mut()[y * w + x] = c;
                }
            }
            let _ = air_c;
            sky
        };

        for (name, tint, air, hill, plain, cover) in [
            ("0830_clear", [1.0, 0.96, 0.86], palette::rgb(165, 195, 230), palette::rgb(175, 185, 210), palette::rgb(190, 170, 130), 0.0f32),
            ("1200_c55", [1.0, 1.0, 1.0], palette::rgb(160, 195, 235), palette::rgb(170, 185, 215), palette::rgb(190, 175, 135), 0.55),
            ("1630_clear", [1.0, 0.72, 0.56], palette::rgb(225, 165, 125), palette::rgb(180, 140, 125), palette::rgb(155, 120, 95), 0.0),
            ("dusk_c55", [0.42, 0.44, 0.58], palette::rgb(55, 62, 95), palette::rgb(48, 52, 78), palette::rgb(65, 60, 62), 0.55),
        ] {
            let mut ls = LightState::from_sky(30.0, 180.0, -20.0, 0.0, 0.0);
            ls.ambient = tint;
            ls.cloud = cover;
            scene.set_light_state(ls);
            scene.set_horizon_air(air);
            scene.set_sky(make_sky(air, hill, plain));
            scene.set_clouds(cover, 0.0);
            scene.set_cloud_shadows(false);
            scene.flush_dirty();

            let mut fb = Framebuffer::new(w, h);
            scene.composite(&mut fb);

            // Sample 40 rows above vs 40 rows below `sky_h` over open sand (x=50..350).
            let mut sum_a = [0f64; 3];
            let mut sum_b = [0f64; 3];
            let n = (40 * 300) as f64;
            for y in (sky_h - 40)..sky_h {
                for x in 50..350 {
                    let c = fb.px()[y * w + x];
                    sum_a[0] += palette::r(c) as f64;
                    sum_a[1] += palette::g(c) as f64;
                    sum_a[2] += palette::b(c) as f64;
                }
            }
            for y in sky_h..(sky_h + 40) {
                for x in 50..350 {
                    let c = fb.px()[y * w + x];
                    sum_b[0] += palette::r(c) as f64;
                    sum_b[1] += palette::g(c) as f64;
                    sum_b[2] += palette::b(c) as f64;
                }
            }
            let max_step = (0..3)
                .map(|ch| ((sum_b[ch] - sum_a[ch]) / n).abs())
                .fold(0.0f64, f64::max);
            assert!(
                max_step <= 2.0,
                "{name}: 40-row mean step across horizon is {max_step:.2} (> 2.0)"
            );
        }
    }
}

#[cfg(test)]
mod b6_panic_tests {
    use super::*;

    /// A half-hidden pane keeps, for each glass pixel it still owns, the room
    /// and window of that pixel (a pixel's room must contain its column).
    #[test]
    fn pruning_a_half_hidden_pane_keeps_room_of_aligned_with_px() {
        // Two windows side by side, 5 wide and 8 tall, a gap of 4 between.
        let mut px = Vec::new();
        for x in (0..5i16).chain(9..14) {
            for y in 0..8i16 {
                px.push((x, y));
            }
        }
        let (rooms, room_of) = crate::windows::rooms_of(&px);
        assert_eq!(rooms.len(), 2);
        let pane = crate::windows::KitPane {
            px: px.clone(),
            rooms,
            room_of,
            zcols: std::sync::Arc::from(vec![(0, 20, 10u16)]),
            ..Default::default()
        };
        // Depth: the first window's columns still hold the pane's key, the
        // second's were painted over by a nearer building.
        let w = 20usize;
        let mut depth = vec![10u16; w * 8];
        for y in 0..8 {
            for x in 9..14 {
                depth[y * w + x] = 12;
            }
        }
        let out = prune_kit_panes(vec![(1, pane)], Some(&depth), w);
        let p = &out[0].1;
        assert_eq!(p.px.len(), 40);
        assert_eq!(p.room_of.len(), p.px.len(), "room_of left at the old length");
        for (j, &(x, _)) in p.px.iter().enumerate() {
            let k = p.room_of[j];
            assert_ne!(k, 255);
            let sg = &p.rooms[k as usize];
            assert!(x >= sg.x0 && x <= sg.x1, "pixel column {x} outside its room {}..{}", sg.x0, sg.x1);
        }
    }
}

#[cfg(test)]
mod b309_carry_tests {
    use super::*;

    /// B309 r2: a pane carried over from a never-painted old copy keeps one
    /// window and one room entry per glass pixel, all from the same pruning.
    #[test]
    fn carried_glass_keeps_its_rooms_per_pixel() {
        let full: Vec<(i16, i16)> = (0..4).flat_map(|y| (0..6).map(move |x| (x, y))).collect();
        let (rooms, room_of) = crate::windows::rooms_of(&full);
        let new = crate::windows::KitPane { px: full.clone(), seg_of: vec![0; full.len()], rooms, room_of, ..Default::default() };
        // the old copy was pruned to the right half (a nearer building hides the left)
        let keep: Vec<usize> = (0..full.len()).filter(|&j| full[j].0 >= 3).collect();
        let old = crate::windows::KitPane {
            px: keep.iter().map(|&j| full[j]).collect(),
            seg_of: keep.iter().map(|&j| new.seg_of[j]).collect(),
            room_of: keep.iter().map(|&j| new.room_of[j]).collect(),
            ..new.clone()
        };
        let p = carry_hidden_glass(old, new);
        assert_eq!(p.px.len(), 12);
        assert_eq!(p.seg_of.len(), p.px.len());
        assert_eq!(p.room_of.len(), p.px.len(), "room_of must be pruned with the glass");
        for (j, &(x, _)) in p.px.iter().enumerate() {
            let k = p.room_of[j];
            if k != 255 {
                let r = &p.rooms[k as usize];
                assert!(x >= r.x0 && x <= r.x1, "pixel {j} at x {x} is outside its room {}..{}", r.x0, r.x1);
            }
        }
    }
}

/// B302 item 2: the islands and lagoon night sheets showed a band across the
/// sea under the horizon, with a hard edge: a coast's band *is* sea, but the
/// map's water had no water target to fade into (the far-plain regrade skipped
/// coasts), so it dissolved into the sky's own sea colour, which at night is
/// much darker than the map's moonlit water.
#[cfg(test)]
mod b302_coast_sea_tests {
    use super::*;

    fn sea_world(w: usize, h: usize) -> (Scene, usize) {
        let mut scene = Scene::new_with_sky(
            SceneConfig {
                width: w,
                height: h,
                seed: 7,
                mode: SceneMode::Sim,
                cars: 0,
                peds: 0,
                buildings: 0,
                rain: false,
            },
            0.30,
        );
        // A coast, whatever land the seed rolled.
        scene.horizon = Horizon::Coast;
        let sky_h = scene.sky_height();
        assert!(sky_h > 40);
        // Open sea under the line: the water's lit colour, every tile water.
        let water = palette::rgb(40, 110, 170);
        scene.water_mask.iter_mut().for_each(|b| *b = u64::MAX);
        for y in sky_h..h {
            for x in 0..w {
                scene.static_layer.px_mut()[y * w + x] = water;
            }
        }
        (scene, sky_h)
    }

    fn sea_sky(w: usize, sky_h: usize) -> Framebuffer {
        let mut sky = Framebuffer::new(w, sky_h);
        for y in 0..sky_h {
            for x in 0..w {
                // A sky whose lower band is sea-blue (but not the map's water).
                sky.px_mut()[y * w + x] = if y > sky_h / 2 {
                    palette::rgb(120, 170, 220)
                } else {
                    palette::rgb(150, 190, 240)
                };
            }
        }
        sky
    }

    /// The map's water fades into a water colour of its own on a coast, and the
    /// band's bottom row is painted with it: the two meet with no step, so there
    /// is no band to see at any light.
    #[test]
    fn a_coasts_sea_band_carries_the_maps_water() {
        let (w, h) = (320, 240);
        let (mut scene, sky_h) = sea_world(w, h);
        scene.set_sky(sea_sky(w, sky_h));
        let fw = scene.far_water.as_ref().expect("a coast's water carries into the band");
        assert!(
            scene.solid_air().water.is_some(),
            "the map's sea must fade into its own water, not the sky's air"
        );
        let ch = |c: Color, s: u32| ((c >> s) & 0xFF) as i32;
        let bottom = scene.sky.px()[(sky_h - 1) * w + 100];
        for s in [16, 8, 0] {
            assert!(
                (ch(bottom, s) - ch(fw.colour, s)).abs() <= 4,
                "the band's bottom row is not the sea's own colour: {bottom:06x} vs {:06x}",
                fw.colour
            );
            assert!(
                (ch(scene.haze_row[100], s) - ch(fw.colour, s)).abs() <= 8,
                "the map's sea hazes into something else than the band"
            );
        }
        // The band above the sea is still the sky's own blue: the regrade only
        // paints the water-coloured rows.
        let high = scene.sky.px()[(sky_h / 2 + 2) * w + 100];
        assert!(palette::b(high) >= 200, "the sky above the sea was repainted: {high:06x}");
    }
}
