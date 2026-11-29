//! `buildkit`: detailed building catalogue and procedural generator for CityLive Iso (B33).
//!
//! Provides ≥ 40 recognisably distinct building types rendered in 64-px tile isometric
//! projection with per-pixel depth masks, day/night variants, and weathering.

pub mod color;
pub mod geom;
pub mod parts;
pub mod types;
pub mod stages;
pub mod ruin;
pub mod style;
pub mod theme;
pub mod setpiece;
pub mod vernacular;
pub mod catalogue;
pub mod lots;
pub mod genkit;

pub use types::{BuildingFunction, BuildingSpec, BuildingStyle, BuildingType, ConstructionStage, Era, LandmarkKind, Light, Sprite};
pub use style::BiomeStyle;
pub use lots::{
    Baked, CacheReport, KitCache, Wanted, light_for, light_for_at, set_city, set_city_in, set_city_ruined, set_city_themed, spec_for,
};
pub use genkit::pick::{new_civic_hall, set_new_civic_hall};

/// Draw a building specified by `spec` under ambient `light` into `out`.
///
/// Output sprite contains 32-bit ARGB/RGBA color pixels (`out.px`), per-pixel depth/height
/// (`out.depth`) for the engine's depth mask, and the anchor point (`out.ox`, `out.oy`) corresponding
/// to the footprint's tile origin (0, 0, 0).
pub fn draw(spec: &BuildingSpec, light: &Light, out: &mut Sprite) {
    // B109: at the real scale the hand-made art that has no real-size version
    // (the old houses, shops, towers, civic and works types) is drawn by the
    // generator instead, at the same lot, in the same style.
    let rerouted;
    let spec = match real_reroute(spec) {
        Some(s) => {
            rerouted = s;
            &rerouted
        }
        None => spec,
    };
    // B100: a building stands inside its own lot. Whatever it draws at ground
    // level (walls, porch, paving) must not reach past the lot's diamond, or
    // it shares ground with its neighbour and no painter's order can be right.
    // Hand-made art and the odd generated plan overshoot by a few pixels, so
    // the plan is pulled in about the lot's centre until it fits (offenders
    // only: most sprites pass the first check).
    let (lw, lh) = (spec.footprint.0.max(1) as i32, spec.footprint.1.max(1) as i32);
    draw_scaled(spec, light, out);
    if fit_off() {
        return;
    }
    let over = |s: &Sprite| ground_overhang(s, lw, lh);
    let mut k = 1.0f32;
    let mut o = over(out);
    for _ in 0..FIT_STEPS {
        if o <= FIT_TOLERANCE_PX {
            break;
        }
        // Pull in by (about) the excess, as a share of the lot's half-width.
        let half = geom::hw() * (lw.max(lh) as f32) * 0.5;
        k = (k - (o as f32 / half).max(0.03)).max(0.6);
        geom::with_fit(lw as f32 * 0.5, lh as f32 * 0.5, k, || draw_scaled(spec, light, out));
        // Pulling the plan in resamples every edge: close the pinholes that
        // leaves in a hand-made silhouette (the generator does its own).
        genkit::building::close_pinpricks(out);
        o = over(out);
        if k <= 0.6 {
            break;
        }
    }
    // B268: the fit in force for this sprite, so the kit's own face-line scan
    // (lots.rs) can walk the drawn geometry exactly.
    LAST_FIT.with(|c| c.set((lw as f32 * 0.5, lh as f32 * 0.5, k)));
}

thread_local! {
    static LAST_FIT: std::cell::Cell<(f32, f32, f32)> = const { std::cell::Cell::new((0.0, 0.0, 1.0)) };
}

/// B268: the lot-centre and plan pull-in the last [`draw`] applied, so a
/// caller scanning the drawn sprite (the face-line scan in `lots`) can project
/// through the same transform. `(0, 0, 1.0)` = no fit.
pub fn last_fit() -> (f32, f32, f32) {
    LAST_FIT.with(|c| c.get())
}

/// B109: the generated stand-in for a hand-made archetype at the real scale.
/// `None` when the spec is already generated, or is one of the landmarks that
/// keep their own art (the stadium, lighthouse, container port, ferris wheel and
/// bridge pylon, drawn with stretched heights; see `catalogue::draw_building`).
pub fn real_reroute(spec: &BuildingSpec) -> Option<BuildingSpec> {
    use BuildingType as T;
    if !render::worldscale::is_real() {
        return None;
    }
    let bt = spec.building_type.or_else(|| spec.landmark_kind.map(|_| spec.resolved_type()))?;
    let mut s = spec.clone();
    match bt {
        // Already generated, or drawn by the generator with a civic program.
        T::HouseGenerated | T::TownhouseGenerated | T::ShopGenerated | T::ApartmentGenerated | T::OfficeGenerated
        | T::IndustrialGenerated | T::CivicGenerated | T::TowerGenerated | T::CivicSchool | T::CivicLibrary
        | T::CivicFireStation | T::CivicTownHall | T::CivicHospital | T::CivicChurch => return None,
        // Landmarks that keep their own art.
        T::LandmarkStadium | T::LandmarkLighthouse | T::LandmarkContainerPort | T::LandmarkFerrisWheel | T::LandmarkBridgePylon => {
            return None;
        }
        T::LandmarkSignatureTower => {
            s.function = BuildingFunction::Tower;
            s.building_type = Some(T::TowerGenerated);
            s.style = BuildingStyle::ModernGlass;
            s.storeys = s.storeys.max(30);
        }
        T::LandmarkCathedral => {
            s.function = BuildingFunction::Civic;
            s.building_type = Some(T::CivicChurch);
            s.style = BuildingStyle::European;
            s.storeys = 3;
        }
        T::LandmarkMuseum => {
            s.function = BuildingFunction::Civic;
            s.building_type = Some(T::CivicLibrary);
            s.storeys = 3;
        }
        T::LandmarkTownHall => {
            s.function = BuildingFunction::Civic;
            s.building_type = Some(T::CivicTownHall);
            s.storeys = 3;
        }
        T::LandmarkTrainStation => {
            s.function = BuildingFunction::Civic;
            s.building_type = Some(T::CivicGenerated);
            s.storeys = 2;
        }
        _ => {
            // A hand-made house, shop, apartment, office, tower or works.
            let g = match spec.function {
                BuildingFunction::House => T::HouseGenerated,
                BuildingFunction::Townhouse => T::TownhouseGenerated,
                BuildingFunction::Shop => T::ShopGenerated,
                BuildingFunction::Apartment => T::ApartmentGenerated,
                BuildingFunction::Office => T::OfficeGenerated,
                BuildingFunction::Tower => T::TowerGenerated,
                BuildingFunction::Industrial => T::IndustrialGenerated,
                BuildingFunction::Civic => T::CivicGenerated,
                BuildingFunction::Landmark => return None,
            };
            s.building_type = Some(g);
        }
    }
    Some(s)
}

/// Ground-level pixels tolerated past the lot's diamond.
pub const FIT_TOLERANCE_PX: i32 = 1;
const FIT_STEPS: usize = 8;
/// What counts as ground level, in pixels of height.
pub const GROUND_PX: u16 = 10;

fn fit_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("CITYLIVE_NO_FIT").is_ok())
}

/// How far the ground-level pixels of `s` reach past an `lw` x `lh` lot (see
/// `render::scene::lot_overhang`).
pub fn ground_overhang(s: &Sprite, lw: i32, lh: i32) -> i32 {
    render::scene::lot_overhang(s.w, s.h, s.ox, s.oy, lw, lh, |i| (s.px[i] >> 24) >= 0x80 && s.depth[i] <= GROUND_PX)
}

fn draw_scaled(spec: &BuildingSpec, light: &Light, out: &mut Sprite) {
    let (fw, fh) = (
        spec.footprint.0.max(1) as f32,
        spec.footprint.1.max(1) as f32,
    );
    let h_max = catalogue::max_height(spec);

    // B109: the generator's walls are vertical, so its sprite needs no sideways
    // allowance for height (the old art's 0.72 was for its leaning shadows).
    let lean = if render::worldscale::is_real() && genkit::design_of(spec).is_some() { 0.18 } else { 0.72 };
    let (hw, hh) = (geom::hw(), geom::hh());
    let min_x = (-((fh * hw + h_max * lean + 16.0).ceil())) as i32;
    let max_x = ((fw * hw + 24.0).ceil()) as i32;
    let min_y = (-((h_max + 24.0).ceil())) as i32;
    let max_y = (((fw + fh) * hh + 24.0).ceil()) as i32;

    let w = (max_x - min_x + 1).max(1) as usize;
    let h = (max_y - min_y + 1).max(1) as usize;
    let ox = -min_x;
    let oy = -min_y;

    out.resize(w, h);
    out.ox = ox;
    out.oy = oy;
    out.on_surface(render::snow::NONE);

    // B46b: the land draws its own low-rise buildings (adobe, timber cabin,
    // stilt house) out of the parts system. Anything else falls through to the
    // catalogue, and takes the gentler material shift instead.
    if !vernacular::dispatch(spec, light, out, ox as f32, oy as f32) {
        // D66 item 4 used to put the land's palette wash on every building. The
        // kit (B73c) picks the land's own parts instead, so the wash only
        // reaches the hand-made art it was written for.
        if !catalogue::draw_building(spec, light, out, ox as f32, oy as f32) {
            style::apply_style(out, spec);
        }
    }
    // B76 r3: a horizontal face nobody tagged is still a surface snow lies on —
    // the hand-made catalogue's stepped crowns and roof decks fill their tops
    // directly. The depth plane says which pixels are horizontal: on a wall or
    // a slope the height falls away from the pixel above, on a top face it does
    // not. Ground (the plot's lawn and pavement) is far below that.
    tag_horizontal_tops(out);
    street_spill(out, light);
    lot_ground(out, light);
}

/// B298 r3: under a look whose walls take less of the night grade than the
/// ground, the lot's flat ground (plaza paving, a fountain's water, a
/// forecourt) must still take the ground's grade, or plazas glow pale at
/// night. Mark it ([`render::framebuffer::TAG_LOT_GROUND`]); the blit writes
/// it as plain ground. Flat ground: at most [`GROUND_PX`] up and level with
/// the pixel above it and both sides (a wall's foot rises one pixel a row).
/// Night bakes only, so the day and today's look are untouched.
fn lot_ground(out: &mut Sprite, light: &Light) {
    let look = render::look::params();
    if light.night <= 0.0 || !look.walls_only() {
        return;
    }
    let (w, h) = (out.w, out.h);
    if w < 3 || h < 2 {
        return;
    }
    let opaque = |out: &Sprite, i: usize| (out.px[i] >> 24) == 0xFF;
    let mut mark = Vec::new();
    for y in 1..h {
        for x in 1..w - 1 {
            let i = y * w + x;
            if !opaque(out, i) {
                continue;
            }
            let d = out.depth[i];
            if d > GROUND_PX {
                continue;
            }
            let level = |j: usize| !opaque(out, j) || out.depth[j] == d;
            if level(i - w) && level(i - 1) && level(i + 1) {
                mark.push(i);
            }
        }
    }
    let tag = (render::framebuffer::TAG_LOT_GROUND as u32) << 24;
    for i in mark {
        out.px[i] = (out.px[i] & 0x00FF_FFFF) | tag;
    }
}

/// B298 r2: the street lights' warm spill on the face away from the sky, on
/// the lower floors only. The depth plane holds each pixel's height above the
/// ground and says which face it is on: along a row, a wall facing the
/// viewer's right gets lower to the right (its foot climbs the screen), the
/// other face lower to the left, and a flat top not at all. Baked per light,
/// so it costs nothing a frame.
fn street_spill(out: &mut Sprite, light: &Light) {
    let look = render::look::params();
    let [lo, hi] = look.spill_fade;
    let night = light.night.clamp(0.0, 1.0);
    if hi <= 0.0 || night <= 0.0 || look.is_today() {
        return;
    }
    let spill = look.spill_face;
    let (w, h) = (out.w, out.h);
    if w < 5 {
        return;
    }
    use render::palette::{alpha, b, g, r, rgb, with_alpha};
    let wall = |out: &Sprite, i: usize| (out.px[i] >> 24) >= 0x80 && out.surf[i] == render::snow::NONE;
    for y in 0..h {
        for x in 2..w - 2 {
            let i = y * w + x;
            if !wall(out, i) || !wall(out, i - 2) || !wall(out, i + 2) {
                continue;
            }
            let d = out.depth[i] as f32;
            if d >= hi {
                continue;
            }
            let (dl, dr) = (out.depth[i - 2] as i32, out.depth[i + 2] as i32);
            // Two pixels either side: the right face falls 0.5 px a pixel.
            if !(1..=3).contains(&(dl - dr)) {
                continue;
            }
            let fade = if d <= lo { 1.0 } else { 1.0 - (d - lo) / (hi - lo) };
            let k = night * fade;
            let c = out.px[i];
            let add = |v: u8, s: f32| (v as f32 + s * k).min(255.0) as u8;
            out.px[i] = with_alpha(rgb(add(r(c), spill[0]), add(g(c), spill[1]), add(b(c), spill[2])), alpha(c));
        }
    }
}

/// Tag every untagged, horizontal, raised face as a flat roof surface.
fn tag_horizontal_tops(out: &mut Sprite) {
    let (w, h) = (out.w, out.h);
    if w < 3 || h < 2 {
        return;
    }
    const MIN_DEPTH: u16 = 8;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if out.surf[i] != render::snow::NONE || out.px[i] == 0 {
                continue;
            }
            let d = out.depth[i];
            if d < MIN_DEPTH {
                continue;
            }
            let above = out.depth[i - w];
            let below = out.depth[i + w];
            let left = out.depth[i - 1];
            // Horizontal: nothing above it is higher, and it does not fall away
            // to the sides or towards the viewer.
            if d >= above && d >= below && d >= left {
                out.surf[i] = render::snow::FLAT;
            }
        }
    }
}
