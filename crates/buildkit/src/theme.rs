//! B243 (D196): what a themed world's buildings wear.
//!
//! The kit still designs every building (massing, roofs, openings, panes); a
//! theme adapts the lot first (a fantasy kingdom has no glass towers: tall lots
//! become four-storey masonry) and then re-tones the finished sprite the way
//! [`crate::style`] does for a land, but on the kit's own surface tags, so a
//! roof is a roof whatever its height:
//!
//! * the walls and roofs are pulled towards the theme's tones, keeping every
//!   pixel's own shading (the three face steps, courses, joints and grime);
//! * accents are added on the walls: lanterns by the doors in the kingdom, and
//!   in the megacity a vertical neon sign of abstract glyphs (never letters or a
//!   logo) and a neon strip along the shopfront line. At night they are
//!   emissive (alpha 0xFE), so the ambient multiply leaves them alone.
//!
//! Runs once per sprite build (the kit cache), never per frame.

use map::Theme;
use render::palette::{self, Color};
use render::{CityObj, ObjKind};

use crate::types::Sprite;

/// The art bible's variant sheets (tools only): 0 = the theme's whole tone
/// set (the product), 1 and 2 = one half of it each, so the owner can pick a
/// direction.
pub static VARIANT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The tones a variant draws from: all of them, or alternate halves.
fn variant_pick(list: &[u32], h: u64) -> u32 {
    let v = VARIANT.load(std::sync::atomic::Ordering::Relaxed) as usize;
    let sub: Vec<u32> = match v {
        1 => list.iter().copied().step_by(2).collect(),
        2 => list.iter().copied().skip(1).step_by(2).collect(),
        _ => list.to_vec(),
    };
    let sub = if sub.is_empty() { list.to_vec() } else { sub };
    sub[(h % sub.len() as u64) as usize]
}

thread_local! {
    /// Round 2: the theme the kit is drawing for, on this thread, for the
    /// duration of one sprite build (`KitCache` sets it). The generated
    /// designs read it ([`shape`]), so a theme reaches the roofs and walls
    /// without a field on every `BuildingSpec`.
    static DRAWING: std::cell::Cell<Theme> = const { std::cell::Cell::new(Theme::None) };
}

/// Run `f` with the kit drawing for `theme` on this thread.
pub fn drawing_for<R>(theme: Theme, f: impl FnOnce() -> R) -> R {
    let old = DRAWING.with(|d| d.replace(theme));
    let r = f();
    DRAWING.with(|d| d.set(old));
    r
}

/// The theme the kit is drawing for on this thread.
pub fn drawing() -> Theme {
    DRAWING.with(|d| d.get())
}

/// Round 2 (D212): a generated design, dressed for the theme being drawn.
///
/// * **Kingdom:** steep gables (gable, cross gable, half hip, saltbox at a
///   pitch of 85-105), thatch on most cottages and slate or red tile on the
///   rest, timber framing, lime plaster or stone walls, casement or sash
///   windows, no flat roofs, no glass, no garages, no rooftop venues; hedges
///   and low walls round vegetable and flower gardens.
/// * **Megacity:** no pitched cottage roofs: flat decks with plant; concrete,
///   panel and dark brick; ribbon or strip glazing.
pub fn shape(d: &mut crate::genkit::Design) {
    use crate::genkit::{Base, Finish, OpeningStyle, Ornament, RoofForm, RoofMat};
    let theme = drawing();
    let h = |k: u64| hash(d.seed, 0x7E4E_0000 + k);
    match theme {
        Theme::FantasyKingdom | Theme::WalledCity | Theme::AdventureRealm => {
            d.roof = [RoofForm::Gable, RoofForm::GableCross, RoofForm::HalfHip, RoofForm::Gable, RoofForm::Saltbox][(h(1) % 5) as usize];
            d.pitch = 85 + (h(2) % 21) as u8;
            // Stage 3: the walled city is a stone-and-tile town (little
            // thatch behind the walls); the adventure realm's market town
            // keeps more thatch and warm timber.
            let thatch = match (theme, d.storeys) {
                (Theme::WalledCity, 0..=1) => 3,
                (Theme::WalledCity, _) => 0,
                (Theme::AdventureRealm, 0..=2) => 8,
                (_, 0..=2) => 7,
                (_, 3) => 3,
                _ => 0,
            };
            d.roof_mat = if (h(3) % 10) < thatch {
                RoofMat::Thatch
            } else if h(3) % 10 < 7 {
                RoofMat::Slate
            } else {
                RoofMat::Tile
            };
            d.finish = match (theme, h(4) % 10) {
                (Theme::WalledCity, 0..=2) => Finish::Timber,
                (Theme::WalledCity, 3..=5) => Finish::Stucco,
                (Theme::WalledCity, _) => Finish::Stone,
                (_, 0..=4) => Finish::Timber,
                (_, 5..=7) => Finish::Stucco,
                _ => Finish::Stone,
            };
            if !matches!(d.opening, OpeningStyle::Sash | OpeningStyle::Casement | OpeningStyle::Arched) {
                d.opening = if h(5) % 3 == 0 { OpeningStyle::Sash } else { OpeningStyle::Casement };
            }
            if matches!(d.ornament, Ornament::Balconies | Ornament::Pergola | Ornament::Portico) {
                d.ornament = if h(6) % 3 == 0 { Ornament::Turret } else { Ornament::None };
            }
            if !matches!(d.base, Base::None | Base::ShopFront | Base::StonePlinth) {
                d.base = Base::None;
            }
            d.garage = 0;
            d.chimney = d.chimney.max(1);
            d.garden = [1, 2, 2, 0][(h(7) % 4) as usize];
            d.fence = [1, 2, 2, 1][(h(8) % 4) as usize];
            d.venue = 0;
            d.eaves = d.eaves.max(1);
            // The pick sized the roof for its own pitch; a kingdom's is steep.
            let span = d.w.min(d.d) * crate::geom::hw();
            let vy = render::worldscale::vy;
            let rise = ((span * d.pitch as f32 / 100.0) as i32).clamp(vy(12), vy(36));
            d.z_crown = d.z_crown.max(d.z_top + rise);
        }
        // Stage 4: the brass city: brick and dressed stone, mansards and
        // steep slate or copper roofs, sash and arched windows, cornices,
        // shopfronts, plenty of chimneys; no glass, no siding, no garages.
        Theme::Steampunk => {
            d.roof = [RoofForm::Mansard, RoofForm::Gable, RoofForm::Mansard, RoofForm::Hip, RoofForm::GableCross][(h(1) % 5) as usize];
            d.pitch = 60 + (h(2) % 25) as u8;
            d.roof_mat = if h(3) % 10 < 6 { RoofMat::Slate } else { RoofMat::Metal };
            d.finish = if h(4) % 10 < 7 { Finish::Brick } else { Finish::Stone };
            if !matches!(d.opening, OpeningStyle::Sash | OpeningStyle::Arched | OpeningStyle::Bay) {
                d.opening = if h(5) % 3 == 0 { OpeningStyle::Arched } else { OpeningStyle::Sash };
            }
            if matches!(d.ornament, Ornament::Balconies | Ornament::Pergola | Ornament::None) {
                d.ornament = [Ornament::Cornice, Ornament::Quoins, Ornament::Turret, Ornament::Cornice][(h(6) % 4) as usize];
            }
            if !matches!(d.base, Base::None | Base::ShopFront | Base::StonePlinth | Base::Colonnade) {
                d.base = Base::StonePlinth;
            }
            d.garage = 0;
            d.chimney = d.chimney.max(2);
            d.venue = 0;
            d.eaves = d.eaves.max(1);
            // Round 5: the facade and material too, or a block keeps the
            // generator's fins, balconies or panels and reads as vertical
            // boards: brick with stone trim (coursed, lintels, a real window
            // rhythm) or punched windows in dressed stone.
            use crate::genkit::{Facade, Material};
            if d.finish == Finish::Stone {
                d.facade = Facade::PunchedStone;
                d.material = [Material::Sandstone, Material::Limestone, Material::Brownstone][(h(7) % 3) as usize];
            } else {
                d.facade = Facade::BrickTrim;
                d.material = [Material::RedBrick, Material::Brownstone, Material::RedBrick, Material::BuffBrick][(h(7) % 4) as usize];
            }
        }
        Theme::NeonMegacity => {
            if !matches!(d.roof, RoofForm::Flat) && d.storeys >= 3 {
                d.roof = RoofForm::Flat;
                d.roof_mat = RoofMat::Membrane;
            }
            if matches!(d.finish, Finish::Clapboard | Finish::Shingle | Finish::Timber | Finish::Log | Finish::Adobe) {
                d.finish = [Finish::Concrete, Finish::Panel, Finish::Brick][(h(4) % 3) as usize];
            }
            if matches!(d.opening, OpeningStyle::Casement | OpeningStyle::FrenchBalcony) {
                d.opening = OpeningStyle::Ribbon;
            }
            d.garage = 0;
            d.fence = 0;
        }
        _ => {}
    }
}

const EMISSIVE: u32 = 0xFE00_0000;
const OPAQUE: u32 = 0xFF00_0000;

/// The lot a themed world draws. The sim's lot is unchanged; only what the
/// kit is asked to draw for it.
pub fn adapt(o: &CityObj, theme: Theme) -> CityObj {
    let mut o = o.clone();
    match theme {
        Theme::FantasyKingdom | Theme::WalledCity | Theme::AdventureRealm => {
            let cap = theme.kit().max_storeys.unwrap_or(u8::MAX);
            // No curtain walls in a castle town: offices and towers are tall
            // stone-and-timber houses and halls.
            o.kind = match o.kind {
                ObjKind::Tower | ObjKind::Office | ObjKind::Apartment => ObjKind::Townhouse,
                ObjKind::Landmark(render::city::LandmarkKind::SignatureTower) => {
                    ObjKind::Landmark(render::city::LandmarkKind::Cathedral)
                }
                // Stage 3: no big wheel in a walled town: a church.
                ObjKind::Landmark(render::city::LandmarkKind::FerrisWheel) => {
                    ObjKind::Landmark(render::city::LandmarkKind::Cathedral)
                }
                k => k,
            };
            o.storeys = o.storeys.min(cap);
            // Round 2: the town's rows are two and three storeys, the old
            // apartment and office lots four at most (the keep stands above).
            if o.kind == ObjKind::Townhouse {
                let tall = (o.seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 61 == 0;
                o.storeys = o.storeys.min(if tall { cap.min(4) } else { 3 }).min(cap);
            }
            // The European family: render, stone and timber frame with steep
            // gables (the art bible's region a). Industry keeps its sheds.
            if !matches!(o.kind, ObjKind::Industry) && o.style != 6 {
                o.style = 1;
            }
        }
        // Stage 4: no glass towers in the age of steam: the tall lots are
        // brick blocks and mills up to the theme's cap; siding and glass
        // districts become the brick core.
        Theme::Steampunk => {
            let cap = theme.kit().max_storeys.unwrap_or(u8::MAX);
            o.kind = match o.kind {
                ObjKind::Tower | ObjKind::Office => ObjKind::Apartment,
                ObjKind::Landmark(render::city::LandmarkKind::SignatureTower) => {
                    ObjKind::Landmark(render::city::LandmarkKind::Cathedral)
                }
                k => k,
            };
            o.storeys = o.storeys.min(cap);
            // Style 0 picks glass from 8 storeys up and suburban siding
            // under 3: the brass city's tall lots are European blocks, its
            // low ones brick main street.
            // Round 5: never the industrial style either (it draws ribbon
            // glazing on a block).
            o.style = match o.style {
                0 | 2 | 3 | 5 if o.storeys >= 6 => 1,
                2 | 3 | 5 => 0,
                s => s,
            };
        }
        Theme::NeonMegacity => {
            // Round 2 (D212): the denser, taller skyline is the city's shape
            // (`endfx::kinds::megacity`, which knows the land line); here only
            // the family.
            if o.style == 2 {
                o.style = 0;
            }
        }
        _ => {}
    }
    o
}

fn lum(c: Color) -> f32 {
    (palette::r(c) as f32 * 3.0 + palette::g(c) as f32 * 6.0 + palette::b(c) as f32) / 10.0
}

fn is_ink(c: Color) -> bool {
    let (r, g, b) = (palette::r(c), palette::g(c), palette::b(c));
    let max = r.max(g).max(b);
    max < 40 && max - r.min(g).min(b) < 20
}

/// Glass, sky reflections and other cool, saturated pixels: they stay glass.
fn is_glassy(c: Color) -> bool {
    let (r, g, b) = (palette::r(c) as i32, palette::g(c) as i32, palette::b(c) as i32);
    b > r + 22 && b >= g
}

fn is_roof_tag(t: u8) -> bool {
    use render::snow::*;
    matches!(t, FLAT | SLOPE_GENTLE | SLOPE_MEDIUM | SLOPE_STEEP | RIDGE)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Skip,
    Wall,
    Roof,
    /// Glass and panes: never re-toned, but a sign may hang in front of them.
    Glass,
}

fn facade(p: Part) -> bool {
    matches!(p, Part::Wall | Part::Glass)
}

fn hash(seed: u64, k: u64) -> u64 {
    let mut z = seed ^ k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Re-tone one finished sprite for a theme. `night` is the kit's night bake
/// (accents are lit, written emissive).
pub fn apply(s: &mut Sprite, theme: Theme, seed: u64, night: bool) {
    if !theme.is_themed() {
        return;
    }
    let kit = theme.kit();
    if kit.walls.is_empty() {
        return;
    }
    let n = s.px.len();
    let mut pane = vec![false; n];
    for p in &s.win {
        for &(x, y) in &p.px {
            if x >= 0 && y >= 0 && (x as usize) < s.w && (y as usize) < s.h {
                pane[y as usize * s.w + x as usize] = true;
            }
        }
    }
    let part: Vec<Part> = (0..n)
        .map(|i| {
            let c = s.px[i];
            let a = c >> 24;
            if a < 0x80 || is_ink(c) {
                return Part::Skip;
            }
            let tag = s.surf.get(i).copied().unwrap_or(0);
            if is_roof_tag(tag) && a != 0xFE {
                Part::Roof
            } else if tag != render::snow::NONE {
                Part::Skip
            } else if a == 0xFE || pane[i] || is_glassy(c) {
                Part::Glass
            } else {
                Part::Wall
            }
        })
        .collect();
    let mean = |want: Part| {
        let (mut sum, mut k) = (0.0f32, 0usize);
        for i in 0..n {
            if part[i] == want {
                sum += lum(s.px[i]);
                k += 1;
            }
        }
        if k == 0 { 128.0 } else { (sum / k as f32).max(1.0) }
    };
    let (wall_ref, roof_ref) = (mean(Part::Wall), mean(Part::Roof));
    // Round 2: the kingdom's generated designs choose their own thatch,
    // slate, tile, timber and plaster; the pull only warms the walls a little.
    let (wall_pull, roof_pull) = match theme {
        Theme::FantasyKingdom | Theme::WalledCity => (kit.wall_pull * 0.35, 0.0),
        // Stage 3: the adventure realm's town is the bright storybook one:
        // warm tan walls and red-brown roofs pulled together, so it reads
        // apart from the kingdom's mixed slate and thatch at phone size.
        Theme::AdventureRealm => (kit.wall_pull * 0.6, kit.roof_pull * 0.75),
        // Stage 4: the brass city's designs pick brick and stone; the pull
        // darkens them with soot and turns the metal roofs to copper.
        Theme::Steampunk => (kit.wall_pull * 0.5, kit.roof_pull),
        _ => (kit.wall_pull, kit.roof_pull),
    };
    let wall = variant_pick(kit.walls, hash(seed, 1));
    let roof = variant_pick(kit.roofs, hash(seed, 2));
    let retone = |c: Color, tone: u32, reference: f32, pull: f32| -> Color {
        let tone = tone as Color;
        let k = (lum(c) / reference).clamp(0.35, 1.7);
        palette::mix(c, palette::shade(tone, k), pull)
    };
    for i in 0..n {
        let c = s.px[i];
        let out = match part[i] {
            Part::Wall => retone(c, wall, wall_ref, wall_pull),
            Part::Roof if roof_pull > 0.0 => retone(c, roof, roof_ref, roof_pull),
            Part::Roof => continue,
            Part::Skip | Part::Glass => continue,
        };
        s.px[i] = (c & 0xFF00_0000) | (out & 0x00FF_FFFF);
    }
    match theme {
        Theme::NeonMegacity => neon(s, &part, kit.accents, seed, night),
        Theme::FantasyKingdom | Theme::WalledCity | Theme::AdventureRealm => lanterns(s, &part, kit.accents, seed, night),
        Theme::Steampunk => {
            copper_trim(s, &part, seed);
            lanterns(s, &part, kit.accents, seed, night);
        }
        Theme::Overgrown => overgrow(s, &part, seed, night),
        _ => {}
    }
}

/// Stage 4 (brass city): a verdigris copper flashing where every roof meets
/// its wall, with a brass rivet every few pixels: the brass city's roofline
/// at phone size, by day and night (it is metal, not light).
fn copper_trim(s: &mut Sprite, part: &[Part], seed: u64) {
    let green = 0x5fae94u32;
    let brass = 0xd8a848u32;
    let mut edge = Vec::new();
    for y in 1..s.h.saturating_sub(2) {
        for x in 0..s.w {
            let i = y * s.w + x;
            if part[i] == Part::Roof && facade(part[i + s.w]) {
                edge.push((x, y + 1));
            }
        }
    }
    let k = (hash(seed, 21) % 3) as usize + 5;
    for (x, y) in edge {
        let c = if x % k == 0 { brass } else { green };
        put(s, part, x, y, c, false);
        put(s, part, x, y + 1, palette::shade(green as Color, 0.7), false);
    }
}

fn h32(seed: u64, x: usize, y: usize) -> u64 {
    hash(seed ^ (x as u64).wrapping_mul(0x51_7CC1), y as u64)
}

/// Stage 4 (resettled ruins): the old city as the survivors found it.
/// Vines climb each wall from its foot in tongues of uneven height (most
/// buildings to a third, some to the eaves), moss patches the roofs, a
/// share of the windows are broken (dark) by day, and at night only a few
/// rooms are lit: the ones people have moved into.
fn overgrow(s: &mut Sprite, part: &[Part], seed: u64, night: bool) {
    let greens = [0x2f6b2eu32, 0x3f8a3a, 0x58a84a, 0x4a7a36];
    let cols = columns(s, part);
    // Most buildings green to two-thirds, a third of them to the eaves
    // (what reads as "overgrown" at phone size).
    let reach = 0.5 + (hash(seed, 31) % 60) as f32 / 100.0;
    // Smooth tongues: a value per 6 px block of columns, eased between.
    let tongue = |x: usize| {
        let i = x / 6;
        let f = (x % 6) as f32 / 6.0;
        let a = (hash(seed, 40 + i as u64) % 100) as f32 / 100.0;
        let b = (hash(seed, 41 + i as u64) % 100) as f32 / 100.0;
        let f = f * f * (3.0 - 2.0 * f);
        a + (b - a) * f
    };
    for x in 0..s.w {
        let Some(foot) = cols[x].0 else { continue };
        let tall = cols[x].2.max(1);
        let up = (tall as f32 * reach * (0.35 + tongue(x) * 0.9)) as usize;
        for d in 0..up.min(foot) {
            let y = foot - d;
            let i = y * s.w + x;
            if part[i] != Part::Wall && part[i] != Part::Glass {
                continue;
            }
            // Thinner near the tip.
            let keep = 1.0 - d as f32 / up.max(1) as f32 * 0.6;
            if (h32(seed, x, y) % 100) as f32 / 100.0 > keep {
                continue;
            }
            let g = greens[(h32(seed ^ 7, x, y) % 4) as usize];
            s.px[i] = (s.px[i] & 0xFF00_0000) | g;
            if s.px[i] >> 24 == 0xFE {
                s.px[i] = OPAQUE | g;
            }
        }
    }
    // Glass curtain walls are the old city's: most panes broken or grimed
    // dark (in blocks the size of a pane), the rest dulled to a grey-green,
    // so a glass tower reads as derelict, not as a new office (seed 42's
    // tower cluster read as a clean blue skyline at phone size). Lit panes
    // (emissive) are left alone: those rooms are lived in.
    for y in 0..s.h {
        for x in 0..s.w {
            let i = y * s.w + x;
            if part[i] != Part::Glass || s.px[i] >> 24 == 0xFE || s.px[i] >> 24 < 0x80 {
                continue;
            }
            let pane = hash(seed ^ 0x6A, ((x / 4) * 977 + y / 6) as u64) % 100;
            let c = s.px[i] as Color;
            let g = if pane < 55 {
                palette::mix(0x1e2420, c, 0.15)
            } else {
                palette::mix(palette::mix(c, 0x7a8478, 0.6), 0x5a6a4a, 0.2)
            };
            s.px[i] = (s.px[i] & 0xFF00_0000) | (g & 0x00FF_FFFF);
        }
    }
    // Moss on the roofs, in patches.
    for y in 0..s.h {
        for x in 0..s.w {
            let i = y * s.w + x;
            if part[i] != Part::Roof {
                continue;
            }
            let patch = hash(seed ^ 0x55, ((x / 5) * 131 + (y / 4)) as u64) % 100;
            if patch < 40 && h32(seed, x, y) % 3 != 0 {
                let g = palette::mix(s.px[i] as Color, greens[(h32(seed, y, x) % 4) as usize] as Color, 0.7);
                s.px[i] = (s.px[i] & 0xFF00_0000) | (g & 0x00FF_FFFF);
            }
        }
    }
    // Windows: broken by day, mostly dark by night.
    for (k, p) in s.win.iter().enumerate() {
        let hk = hash(seed ^ 0x77, k as u64) % 10;
        let dark = if night { hk >= 2 } else { hk < 3 };
        if !dark {
            continue;
        }
        for &(x, y) in &p.px {
            if x >= 0 && y >= 0 && (x as usize) < s.w && (y as usize) < s.h {
                let i = y as usize * s.w + x as usize;
                if s.px[i] >> 24 >= 0x80 && part[i] != Part::Wall {
                    s.px[i] = OPAQUE | if night { 0x161a20 } else { 0x1c2024 };
                }
            }
        }
    }
}

/// Per column: the wall pixels' lowest row (the wall foot) and the longest
/// vertical run of wall (start row, length).
fn columns(s: &Sprite, part: &[Part]) -> Vec<(Option<usize>, usize, usize)> {
    (0..s.w)
        .map(|x| {
            let mut foot = None;
            let (mut best_y, mut best_len) = (0, 0);
            let (mut run_y, mut run_len) = (0, 0);
            for y in 0..s.h {
                if facade(part[y * s.w + x]) {
                    if run_len == 0 {
                        run_y = y;
                    }
                    run_len += 1;
                    foot = Some(y);
                    if run_len > best_len {
                        best_len = run_len;
                        best_y = run_y;
                    }
                } else {
                    run_len = 0;
                }
            }
            (foot, best_y, best_len)
        })
        .collect()
}

fn put(s: &mut Sprite, part: &[Part], x: usize, y: usize, c: u32, lit: bool) {
    if x >= s.w || y >= s.h {
        return;
    }
    let i = y * s.w + x;
    if !facade(part[i]) {
        return;
    }
    s.px[i] = (c & 0x00FF_FFFF) | if lit { EMISSIVE } else { OPAQUE };
}

/// The megacity's signs: a vertical blade of abstract glyphs on the tallest
/// run of wall, and a neon strip along the shopfront line that follows the
/// face (it is placed per column from that column's wall foot, so it slopes
/// with the iso face).
fn neon(s: &mut Sprite, part: &[Part], accents: &[u32], seed: u64, night: bool) {
    if accents.is_empty() {
        return;
    }
    let cols = columns(s, part);
    let a = variant_pick(accents, hash(seed, 3));
    let b = variant_pick(accents, hash(seed, 4));
    // By day a tube is a coloured stroke on a dark panel; at night it glows.
    let tube = |c: u32| if night { c } else { palette::shade(c as Color, 0.78) };
    // The shopfront strip (most buildings): 22-23 px above the foot (the top
    // of a 3 m ground floor is 30 px; a fascia sits just below it).
    if hash(seed, 5) % 20 < 19 {
        for x in 0..s.w {
            let Some(foot) = cols[x].0 else { continue };
            if foot < 26 {
                continue;
            }
            let y = foot - 23;
            put(s, part, x, y, tube(a), night);
            put(s, part, x, y + 1, tube(a), night);
        }
    }
    // Neon outlines along the roof edges (most blocks): the line where a
    // roof meets its wall, which follows the building's own silhouette and
    // carries the megacity at phone size.
    if hash(seed, 8) % 10 < 9 {
        let c = variant_pick(accents, hash(seed, 9));
        let mut edge = Vec::new();
        for y in 1..s.h.saturating_sub(1) {
            for x in 0..s.w {
                let i = y * s.w + x;
                if part[i] == Part::Roof && facade(part[i + s.w]) {
                    edge.push(i + s.w);
                }
            }
        }
        for i in edge {
            s.px[i] = (tube(c) & 0x00FF_FFFF) | if night { EMISSIVE } else { OPAQUE };
        }
    }
    // The blade signs: on the columns with the longest wall runs.
    let blades = 2 + (hash(seed, 6) % 3) as usize;
    let mut taken: Vec<usize> = Vec::new();
    const BW: usize = 7;
    for k in 0..blades {
        let pick = (0..s.w.saturating_sub(BW))
            .filter(|&x| taken.iter().all(|&t| x.abs_diff(t) > 18))
            .filter(|&x| (0..BW).all(|d| cols[x + d].2 >= 44))
            .max_by_key(|&x| (cols[x].2 / 8, hash(seed ^ k as u64, x as u64) % 7));
        let Some(x0) = pick else { break };
        taken.push(x0);
        let (run_y, run_len) = (cols[x0 + BW / 2].1, cols[x0 + BW / 2].2);
        let h = (run_len - 14).clamp(28, 120);
        let y0 = run_y + 8;
        let colour = if k % 2 == 0 { b } else { a };
        // The panel.
        for y in y0..y0 + h {
            for d in 0..BW {
                put(s, part, x0 + d, y, 0x18161e, false);
            }
        }
        // The frame (lit tube round the panel edge).
        for y in y0..y0 + h {
            put(s, part, x0, y, tube(colour), night);
            put(s, part, x0 + BW - 1, y, tube(colour), night);
        }
        for d in 0..BW {
            put(s, part, x0 + d, y0, tube(colour), night);
            put(s, part, x0 + d, y0 + h - 1, tube(colour), night);
        }
        // Glyphs: 3 px wide cells, 6 px tall, abstract strokes from a hash
        // (bars, dots, hooks). Never letters: no two strokes form a word.
        let mut y = y0 + 2;
        let mut g = 0u64;
        while y + 5 < y0 + h - 1 {
            let pat = hash(seed ^ 0x6c79, g) & 0x7fff;
            for gy in 0..5 {
                for gx in 0..3 {
                    if (pat >> (gy * 3 + gx)) & 1 == 1 {
                        put(s, part, x0 + 2 + gx, y + gy, tube(a), night);
                    }
                }
            }
            y += 6;
            g += 1;
        }
    }
}

/// The kingdom's lanterns: two or three iron lanterns by the doors, on the
/// ground floor (a bracket and a warm flame, lit at night).
fn lanterns(s: &mut Sprite, part: &[Part], accents: &[u32], seed: u64, night: bool) {
    let cols = columns(s, part);
    let warm = accents.first().copied().unwrap_or(0xffc46a);
    let flame = if night { warm } else { 0x8a6a3a };
    let n = 2 + (hash(seed, 7) % 2) as usize;
    let wall_cols: Vec<usize> = (2..s.w.saturating_sub(2)).filter(|&x| cols[x].0.is_some_and(|f| f >= 20)).collect();
    if wall_cols.len() < 8 {
        return;
    }
    for k in 0..n {
        let x = wall_cols[(k + 1) * wall_cols.len() / (n + 1)];
        let foot = cols[x].0.unwrap();
        let y = foot - 17;
        // Bracket and cage (dark iron), then the flame.
        put(s, part, x, y - 1, 0x2a2622, false);
        put(s, part, x - 1, y, 0x2a2622, false);
        put(s, part, x + 1, y, 0x2a2622, false);
        put(s, part, x, y, flame, night);
        put(s, part, x, y + 1, flame, night);
        put(s, part, x - 1, y + 1, 0x2a2622, false);
        put(s, part, x + 1, y + 1, 0x2a2622, false);
        put(s, part, x, y + 2, 0x2a2622, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::city::Stage;

    fn obj(kind: ObjKind, storeys: u8) -> CityObj {
        CityObj {
            arch: 0,
            x: 10,
            y: 12,
            w: 2,
            h: 2,
            level: 0,
            kind,
            storeys,
            style: 0,
            stage: Stage::Finished,
            seed: 77,
            front: 1,
            t: 0.0,
            kit: 0,
            wear: render::Wear::default(),
            driveway: 0,
        }
    }

    fn sprite(o: &CityObj, theme: Theme, night: bool) -> Sprite {
        let o = adapt(o, theme);
        let spec = crate::lots::spec_for(&o).expect("a kit building");
        let mut s = Sprite::new(1, 1);
        let light = if night { crate::Light::night() } else { crate::Light::day() };
        crate::draw(&spec, &light, &mut s);
        apply(&mut s, theme, spec.seed, night);
        s
    }

    #[test]
    fn the_kingdom_has_no_towers() {
        let o = adapt(&obj(ObjKind::Tower, 30), Theme::FantasyKingdom);
        assert_eq!(o.kind, ObjKind::Townhouse);
        assert!(o.storeys <= 4);
        let r = adapt(&obj(ObjKind::Tower, 30), Theme::None);
        assert_eq!((r.kind, r.storeys), (ObjKind::Tower, 30));
    }

    /// Stage 4: no glass in the age of steam: towers and offices become
    /// brick blocks under the cap, and no lot keeps a style that draws glass
    /// or siding (style 0 draws glass from 8 storeys up).
    #[test]
    fn the_brass_city_has_no_glass_towers() {
        let cap = Theme::Steampunk.kit().max_storeys.unwrap();
        for kind in [ObjKind::Tower, ObjKind::Office, ObjKind::Apartment] {
            for style in 0..6u8 {
                for seed in 0..6u32 {
                    let mut o = obj(kind, 30);
                    o.style = style;
                    o.seed = seed;
                    let a = adapt(&o, Theme::Steampunk);
                    assert!(!matches!(a.kind, ObjKind::Tower | ObjKind::Office), "{kind:?} stays {:?}", a.kind);
                    assert!(a.storeys <= cap);
                    assert!(!matches!(a.style, 2 | 3), "{kind:?} style {style} keeps {}", a.style);
                    assert!(!(a.style == 0 && a.storeys >= 8), "{kind:?} style {style}: glass at {} storeys", a.storeys);
                }
            }
        }
    }

    #[test]
    fn realistic_is_untouched() {
        let o = obj(ObjKind::Apartment, 5);
        let a = sprite(&o, Theme::None, false);
        let mut b = Sprite::new(1, 1);
        crate::draw(&crate::lots::spec_for(&o).unwrap(), &crate::Light::day(), &mut b);
        assert!(a.px == b.px);
    }

    /// The megacity pulls most of a building to its concrete and membrane
    /// tones; the kingdom (round 2) only warms its walls a little, because
    /// its generated designs choose their own thatch, slate and timber.
    #[test]
    fn themes_retone_the_building() {
        let o = obj(ObjKind::Apartment, 4);
        for (theme, share) in [(Theme::NeonMegacity, 3), (Theme::FantasyKingdom, 10)] {
            let mut base = Sprite::new(1, 1);
            crate::draw(&crate::lots::spec_for(&adapt(&o, theme)).unwrap(), &crate::Light::day(), &mut base);
            let f = sprite(&o, theme, false);
            assert_eq!(f.px.len(), base.px.len(), "the theme never changes the sprite box");
            let opaque = base.px.iter().filter(|c| (**c >> 24) >= 0x80).count();
            let changed = base.px.iter().zip(&f.px).filter(|(a, b)| (**a >> 24) >= 0x80 && a != b).count();
            assert!(changed * share > opaque, "{theme:?}: {changed}/{opaque} re-toned");
        }
    }

    /// Round 2: the kingdom's designs are steep, thatched or slated, never
    /// flat or glass.
    #[test]
    fn kingdom_designs_are_steep_and_never_flat() {
        use crate::genkit::{Finish, RoofForm};
        let mut thatch = 0;
        for seed in 0..60u32 {
            let mut o = obj(ObjKind::Townhouse, 3);
            o.seed = seed * 7919;
            let o = adapt(&o, Theme::FantasyKingdom);
            let spec = crate::lots::spec_for(&o).unwrap();
            let d = drawing_for(Theme::FantasyKingdom, || crate::genkit::design_of(&spec)).unwrap();
            assert!(!matches!(d.roof, RoofForm::Flat | RoofForm::Shed | RoofForm::Butterfly), "{:?}", d.roof);
            assert!(d.pitch >= 85, "pitch {}", d.pitch);
            assert!(!matches!(d.finish, Finish::Glass | Finish::Panel | Finish::Concrete | Finish::Corrugated));
            if d.roof_mat == crate::genkit::RoofMat::Thatch {
                thatch += 1;
            }
        }
        assert!(thatch >= 6, "only {thatch} of 60 thatched");
        assert_eq!(drawing(), Theme::None, "the theme is scoped to the draw");
    }

    /// The megacity glows at night (neon is emissive) and the signs are drawn
    /// by day too (as unlit tubes), never outside the building's own walls.
    #[test]
    fn neon_is_emissive_at_night_and_stays_on_the_walls() {
        let o = obj(ObjKind::Apartment, 6);
        let day = sprite(&o, Theme::NeonMegacity, false);
        let night = sprite(&o, Theme::NeonMegacity, true);
        let a = adapt(&o, Theme::NeonMegacity);
        let mut plain = Sprite::new(1, 1);
        crate::draw(&crate::lots::spec_for(&a).unwrap(), &crate::Light::night(), &mut plain);
        let lit = |s: &Sprite| s.px.iter().filter(|c| (**c >> 24) == 0xFE).count();
        assert!(lit(&night) > lit(&plain) + 40, "neon adds lit pixels: {} vs {}", lit(&night), lit(&plain));
        // Nothing new outside the silhouette.
        for (i, (p, n)) in plain.px.iter().zip(&night.px).enumerate() {
            if (*p >> 24) < 0x80 {
                assert!((*n >> 24) < 0x80, "pixel {i} painted outside the building");
            }
        }
        assert_eq!(lit(&day), {
            let mut d = Sprite::new(1, 1);
            crate::draw(&crate::lots::spec_for(&a).unwrap(), &crate::Light::day(), &mut d);
            lit(&d)
        });
    }
}

