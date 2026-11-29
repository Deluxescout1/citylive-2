//! B32 integration: turn sim lots into `buildkit` building sprites and hand
//! them to the renderer.
//!
//! `render` cannot depend on `buildkit` (buildkit depends on render for the
//! palette), so the pixels cross the boundary in `render::scene::KitSprite`.
//! This module owns the mapping (a lot → a `BuildingSpec`), the sprite cache
//! keyed by (spec, light bucket) — the brief's rule — and the depth-free blit
//! the scene does at the lot's tile origin.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::{BuildingFunction, BuildingSpec, BuildingStyle, ConstructionStage, Era, LandmarkKind, Light};
use render::city::{CityObj, ObjKind, Stage};
use render::scene::KitSprite;

/// B73c: the before/after switch. `CITYLIVE_KIT=legacy` draws the old hand-made
/// catalogue (and quantised seeds) so a report can measure the same city before
/// and after the generator, without two builds.
static KIT_LEGACY: AtomicU8 = AtomicU8::new(2);

/// Force the hand-made catalogue on or off (the report's two passes).
pub fn set_kit_legacy(v: bool) {
    KIT_LEGACY.store(v as u8, Ordering::Relaxed);
}

fn kit_legacy() -> bool {
    match KIT_LEGACY.load(Ordering::Relaxed) {
        0 => false,
        1 => true,
        _ => {
            let v = std::env::var("CITYLIVE_KIT").map(|s| s == "legacy").unwrap_or(false);
            KIT_LEGACY.store(v as u8, Ordering::Relaxed);
            v
        }
    }
}

/// The most sprites we will hold. A day-180 city needs ~220 with the spec
/// quantisation in `spec_for` (measured); the cap is headroom for a longer run.
///
/// **Never mix systems:** past the cap a lot reuses the nearest sprite of the
/// same function (see `fallback`), never the engine's own art — mixing the two
/// is what made H32's downtown look like floating roofs (B32b).
const CACHE_CAP: usize = 4096;

/// B73b: the kit also stops on bytes, not only on entries. A day-60 downtown is
/// ~110 generated towers and each is its own sprite (~40-80 KB); the two or
/// three light buckets the wallpaper keeps would otherwise grow past the memory
/// ceiling. Past the cap the cache reuses the nearest sprite of the same
/// function (below), never the engine's art.
/// B73c: every family is generated per lot now, so a grown city is ~1200
/// distinct sprites where it used to be ~430. At 1x an apartment block is
/// ~60 KB, a house ~15 KB, and the wallpaper's own city (day 60) needs ~70 MB;
/// the cap sits just above that and the reuse fallback stays for denser worlds.
const CACHE_BYTES: usize = 96 * 1024 * 1024;

/// What a cached sprite was built for, so an overflowing cache can reuse a
/// close match instead of falling back to the engine's art.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct EntryKey {
    function: BuildingFunction,
    style: BuildingStyle,
    storeys: u8,
    footprint: (u8, u8),
    /// B50: the ruin code the sprite was made for (0 = intact).
    ruin: u8,
}

/// B299: how far "the same look again" reaches from a lot, in tiles. A lot is
/// two to three tiles across, so this is the brief's six lots: a skin may not
/// turn up again within six lots of itself.
const REPEAT_REACH: i32 = 16;

/// B299: how often one visual key may appear in one district. The brief starts at
/// three; the picker moves to another variant, and only when a district has used
/// every variant it can reach does it wear the least-used one again.
const REPEAT_CAP: u16 = 3;

/// B299a: the most of a district's tall lots that may wear a flat plant deck as
/// their crown. H299 measured 58 of 68 downtown towers wearing one; the brief
/// puts the ceiling at about a third.
const TALL_FLAT_PCT: u32 = 35;

/// B299b: the most of a district's tall lots that may wear a glass or metal
/// curtain wall. H299 measured a downtown that was almost all blue glass; the
/// brief caps the glass at about 45 % and builds the rest in stone, brick,
/// precast concrete, terracotta, dark bronze and white panel.
const TALL_GLASS_PCT: u32 = 45;

/// B299a: how many seed steps the pick takes looking for a hand-made signature
/// tower that is free (one in fourteen seeds is a signature tower at all, so a
/// few dozen steps is usually enough; when none turns up the lot is generated).
const SIG_TRIES: u64 = 400;

/// B317: how many seed steps the pick takes to find a seed the signature rule
/// leaves a generated tower (thirteen in fourteen leave it alone, so the first
/// step almost always does; the rest is only a guard).
const GEN_TRIES: u64 = 64;

/// B317: the spec a lot is drawn with, and — when the signature rule had to give
/// up on the hand-made tower the lot's seed asks for — the seed the lot itself
/// must wear so that its own spec says "generated" like the picture does. The
/// gate's stand-in check compares the lot's spec with the sprite's, and the
/// names and the feed read the lot's spec.
struct LotChoice {
    spec: BuildingSpec,
    /// The seed to write back on the `CityObj` (`None`: the lot keeps its own).
    seed: Option<u32>,
}

/// B299a: is the design's crown part of the picture? A tower always draws its
/// top; a low-rise block draws one only on a flat roof (`building::rooftop_kit`).
fn crown_drawn(key: &crate::genkit::DesignKey) -> bool {
    key.family == crate::genkit::Family::Tower || key.roof == crate::genkit::RoofForm::Flat
}

/// One placed lot, as the repeat rule remembers it.
#[derive(Clone, Copy)]
struct PlacedLot {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    is_tower: bool,
    key: crate::genkit::DesignKey,
    /// B299: the part of the key the eye sees, computed once per lot.
    visual: crate::genkit::VisualKey,
}

/// The lots already placed, in a coarse grid so neighbour diversity checks cost
/// O(1) per lot instead of scanning the whole city, plus a count of every visual
/// key per district (B299).
#[derive(Default)]
struct Placed {
    cells: HashMap<(i32, i32), Vec<PlacedLot>>,
    districts: HashMap<BuildingStyle, HashMap<crate::genkit::VisualKey, u16>>,
    /// B299a: the hand-made signature towers already standing.
    sig: Vec<SigLot>,
    /// B299a: how often each of the 16 hand-made towers stands per district.
    sig_worn: HashMap<BuildingStyle, [u16; 16]>,
    /// B299a: per district, `(tall lots, of which flat plant decks)`.
    tall: HashMap<BuildingStyle, (u16, u16)>,
    /// B299b: per district, `(tall lots, of which glass or metal curtain walls)`.
    walls: HashMap<BuildingStyle, (u16, u16)>,
}

/// B299a: one placed hand-made tower (the catalogue's 16 designs are hand art,
/// not kit designs, so they have an id of their own).
#[derive(Clone, Copy)]
struct SigLot {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
}

impl Placed {
    const CELL: i32 = 8;

    /// B299a: may hand-made tower `id` stand at `(x, y, w, h)`? No when the
    /// district already wears **any** hand-made tower (at most one per district),
    /// or when the same one stands again within the reach.
    fn sig_clash(&self, x: i32, y: i32, w: i32, h: i32, style: BuildingStyle, id: usize) -> bool {
        if self.sig_worn.get(&style).map_or(0u32, |c| c.iter().map(|&n| n as u32).sum()) > 0 {
            return true;
        }
        self.sig.iter().any(|s| {
            if s.id != id {
                return false;
            }
            let gap_x = (x - (s.x + s.w)).max(s.x - (x + w));
            let gap_y = (y - (s.y + s.h)).max(s.y - (y + h));
            gap_x <= REPEAT_REACH && gap_y <= REPEAT_REACH
        })
    }

    /// B299a: remember a hand-made tower.
    fn insert_sig(&mut self, x: i32, y: i32, w: i32, h: i32, style: BuildingStyle, id: usize) {
        self.sig.push(SigLot { x, y, w, h, id });
        *self.sig_worn.entry(style).or_insert([0; 16]).get_mut(id).unwrap() += 1;
    }

    fn insert(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        is_tower: bool,
        style: BuildingStyle,
        key: crate::genkit::DesignKey,
        tall: bool,
    ) {
        let visual = key.visual();
        let c = (x.div_euclid(Self::CELL), y.div_euclid(Self::CELL));
        self.cells.entry(c).or_default().push(PlacedLot { x, y, w, h, is_tower, key, visual });
        *self.districts.entry(style).or_default().entry(visual).or_insert(0) += 1;
        // B299a: only a crown that is actually drawn counts — a tower's top, or
        // a flat roof's kit. A pitched block's `top` is `FlatPlant` too but the
        // roof form is what is drawn, so it neither counts nor is nudged. A
        // *venue* deck is a bar, a garden, a pool or a court drawn on the deck,
        // not the plant room: it is a crown of its own and does not count as a
        // flat plant deck.
        if tall && crown_drawn(&key) {
            let e = self.tall.entry(style).or_insert((0, 0));
            e.0 += 1;
            if key.top == crate::genkit::Top::FlatPlant {
                e.1 += 1;
            }
        }
        // B299b: the same tall lots count against the glass ceiling, drawn or
        // pitched alike — the wall is what the eye sees.
        if tall {
            let e = self.walls.entry(style).or_insert((0, 0));
            e.0 += 1;
            if crate::genkit::wall_glassy(&key) {
                e.1 += 1;
            }
        }
    }

    /// B299a: is this district's tall skyline already at the flat-deck ceiling?
    /// A tall lot may then wear any crown but `FlatPlant`.
    fn flat_over(&self, style: BuildingStyle, tall: bool, key: crate::genkit::DesignKey) -> bool {
        if !tall || !crown_drawn(&key) || key.top != crate::genkit::Top::FlatPlant {
            return false;
        }
        let Some(&(n, flat)) = self.tall.get(&style) else {
            return false;
        };
        n > 0 && flat as u32 * 100 >= TALL_FLAT_PCT * n as u32
    }

    /// B299b: is this district's tall skyline already at the glass ceiling? A
    /// tall lot may then build in any solid wall but not another curtain wall.
    fn glass_over(&self, style: BuildingStyle, tall: bool, key: crate::genkit::DesignKey) -> bool {
        if !tall || !crate::genkit::wall_glassy(&key) {
            return false;
        }
        let Some(&(n, glass)) = self.walls.get(&style) else {
            return false;
        };
        n > 0 && glass as u32 * 100 >= TALL_GLASS_PCT * n as u32
    }

    /// How many lots within the reach already wear `key`'s look (B299). The
    /// fallback's first score: a crowded district should keep a skin away from
    /// itself even when every variant it can reach is worn out.
    fn near(&self, x: i32, y: i32, w: i32, h: i32, key: crate::genkit::DesignKey) -> u16 {
        let visual = key.visual();
        let (cx, cy) = (x.div_euclid(Self::CELL), y.div_euclid(Self::CELL));
        let span = REPEAT_REACH / Self::CELL + 1;
        let mut n = 0u16;
        for dy in -span..=span {
            for dx in -span..=span {
                let Some(list) = self.cells.get(&(cx + dx, cy + dy)) else {
                    continue;
                };
                for nk in list {
                    let gap_x = (x - (nk.x + nk.w)).max(nk.x - (x + w));
                    let gap_y = (y - (nk.y + nk.h)).max(nk.y - (y + h));
                    if gap_x <= REPEAT_REACH && gap_y <= REPEAT_REACH && nk.visual == visual {
                        n += 1;
                    }
                }
            }
        }
        n
    }

    /// How many lots in this district already wear `key`'s look (B299).
    fn worn(&self, style: BuildingStyle, key: crate::genkit::DesignKey) -> u16 {
        self.districts
            .get(&style)
            .and_then(|d| d.get(&key.visual()))
            .copied()
            .unwrap_or(0)
    }

    /// May `key` be placed at `(x, y, w, h)`? No when
    /// * it is the same design key as a lot it touches, or a touching tower shares
    ///   its crown, its shaft+facade+material or its diagrid/exoskeleton lattice;
    /// * its **visual key** turns up again within [`REPEAT_REACH`] tiles (B299);
    /// * the district already wears that visual key [`REPEAT_CAP`] times (B299).
    fn clash(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        is_tower: bool,
        style: BuildingStyle,
        key: crate::genkit::DesignKey,
    ) -> bool {
        use crate::genkit::Facade;
        let visual = key.visual();
        if self.worn(style, key) >= REPEAT_CAP {
            return true;
        }
        let (cx, cy) = (x.div_euclid(Self::CELL), y.div_euclid(Self::CELL));
        let span = REPEAT_REACH / Self::CELL + 1;
        for dy in -span..=span {
            for dx in -span..=span {
                let Some(list) = self.cells.get(&(cx + dx, cy + dy)) else {
                    continue;
                };
                for nk in list {
                    let gap_x = (x - (nk.x + nk.w)).max(nk.x - (x + w));
                    let gap_y = (y - (nk.y + nk.h)).max(nk.y - (y + h));
                    if gap_x > REPEAT_REACH || gap_y > REPEAT_REACH {
                        continue;
                    }
                    if gap_x <= 1 && gap_y <= 1 {
                        if nk.key == key {
                            return true;
                        }
                        if is_tower && nk.is_tower {
                            // Neighbouring towers never share the same crown, shaft+facade+material,
                            // or diagrid/exoskeleton lattice pattern.
                            if nk.key.top == key.top
                                || (nk.key.body, nk.key.facade, nk.key.material)
                                    == (key.body, key.facade, key.material)
                                || (matches!(key.facade, Facade::Diagrid | Facade::Exoskeleton)
                                    && matches!(nk.key.facade, Facade::Diagrid | Facade::Exoskeleton)
                                    && (nk.key.facade, nk.key.variant_id)
                                        == (key.facade, key.variant_id))
                            {
                                return true;
                            }
                        }
                    }
                    // B299: the eye's rule, at any distance inside the reach.
                    if nk.visual == visual {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// What a cached sprite is made for: spec, light bucket, ruin code, wall light.
type SpriteKey = (BuildingSpec, u8, u8, u8);

/// B269: a sprite to bake. Needs nothing of the cache, so it can be done on any thread.
pub struct Wanted {
    key: SpriteKey,
    light: Light,
    seed: u32,
    /// B243: the world's theme (not in the key: one per world).
    theme: map::Theme,
}

/// B269: a sprite, baked.
pub struct Baked {
    key: SpriteKey,
    kit: KitSprite,
    /// Bare columns and all columns of its skyline, if mostly bare (B76 r3).
    bare: Option<(usize, usize)>,
    snowed: bool,
}

/// A slot let go.
fn blank() -> KitSprite {
    KitSprite {
        w: 1,
        h: 1,
        ox: 0,
        oy: 0,
        px: std::sync::Arc::new(render::scene::KitPixels::from_colors(&[0])),
        top: 0,
        foot: [0.0; 4],
        roof: None,
        deck: None,
        lights: Vec::new(),
        panes: Vec::new(),
        surf: Vec::new(),
        fences: Vec::new(),
        face_top: [0; 2],
    }
}

impl Wanted {
    pub fn bake(self) -> Baked {
        let Wanted { key, light, seed, theme } = self;
        let mut s = crate::Sprite::new(1, 1);
        // B243 round 2: the generated designs read the theme while the sprite
        // is drawn (thread-local, so a worker thread draws its own).
        crate::theme::drawing_for(theme, || crate::draw(&key.0, &light, &mut s));
        // B243: the theme's tones and accents, on the finished art.
        crate::theme::apply(&mut s, theme, key.0.seed, light.bucket == Light::NIGHT_BUCKET || light.bucket == 3);
        let (kit, bare, snowed) = bake_sprite(s, &light, key.2, seed);
        Baked { key, kit, bare, snowed }
    }
}

/// A drawn sprite to the scene's form: the 1-bit alpha, the night pass
/// (emissive tags, dark panes after midnight, the sky floor), the ending's
/// ruin, the crop, the panes and the surface tags; and whether its skyline is
/// mostly bare (B76 r3) and whether it holds any snow surface. Shared by the
/// buildings and the theme's set pieces (B243), so both are one art system.
fn bake_sprite(mut s: crate::Sprite, light: &Light, ruin: u8, seed: u32) -> (KitSprite, Option<(usize, usize)>, bool) {
    {
        // B240: only the glass still showing once the roof and every nearer part
        // are drawn is a window.
        let vis_panes = s.visible_panes();
        // buildkit blends its cast shadow onto a transparent sprite, which
        // leaves pixels with alpha 0 but a dark colour. The engine's blitter is
        // 1-bit alpha, so those must become transparent (the engine draws its
        // own ground shadow for kit buildings).
        let top = s
            .px
            .iter()
            .zip(s.depth.iter())
            .filter(|(c, _)| (**c >> 24) >= 0x80)
            .map(|(_, d)| *d)
            .max()
            .unwrap_or(0);
        let px: Vec<u32> = s
            .px
            .into_iter()
            .map(|c| if (c >> 24) < 0x80 { 0 } else { c })
            .collect();
        let face_top = [0u16; 2];
        // B36b: at night the kit's lit windows and neon must survive the ambient
        // tint, or the whole city goes flat blue. They are written with alpha
        // 0xFE, which the renderer treats as "emissive: do not tint me".
        // B38: after midnight most homes are dark (D25). The late bucket keeps a
        // third of the warm panes, chosen deterministically per pixel.
        let late = light.bucket == 3;
        // B240: the pane ids say exactly which pixels are window glass. The
        // colour classifier below cannot tell a lit pane from a pale wall (a
        // tower's cream cladding came on as one glowing slab after dark), so a
        // warm/cool light is only painted where a pane still owns the pixel.
        let pane_of = std::mem::take(&mut s.pane_of);
        let px: Vec<u32> = if light.bucket == Light::NIGHT_BUCKET || late {
            px.into_iter()
                .enumerate()
                .map(|(i, c)| {
                    let is_pane = pane_of.get(i).copied().unwrap_or(0) != 0;
                    if c == 0 {
                        return c;
                    }
                    // B99d: a pixel the catalogue already tagged as a lamp keeps
                    // its own colour; the pass below is for what it painted as
                    // plain material.
                    if (c >> 24) == 0xFE {
                        return c;
                    }
                    // B38: structural steel (the dark towers' cross-bracing) is
                    // painted nearly white by the catalogue and read as glowing
                    // zigzags at night. It is not a light: darken it.
                    //
                    // B104e: this used to be a hard `min > 110 && max - min < 45`
                    // cut, and a flat roof's own ±4 gravel grain straddles 110 —
                    // so half of every roof deck took the 42 % dim and half did
                    // not, and downtown read as TV static at dusk. Ramp both
                    // tests instead: a smooth surface now stays smooth whatever
                    // its brightness, and pale steel still ends up at 42 %.
                    if let Some(dimmed) = dim_pale_steel(c) {
                        return dimmed;
                    }
                    match night_light(c).filter(|k| is_pane || matches!(k, NightLight::Neon)) {
                        Some(NightLight::Warm) => {
                            if late && (c.wrapping_mul(2654435761) >> 16) % 3 != 0 {
                                // Dark pane at 3 am: the same colour as an unlit
                                // window, so it does not glow.
                                return 0x1a2232;
                            }
                            (c & 0x00FF_FFFF) | (0xFE << 24)
                        }
                        // Cool panes: a glass tower where *every* pane is lit
                        // reads as a white slab with grey zigzags (B38). Keep a
                        // quarter of them lit, the rest dark glass.
                        Some(NightLight::Cool) => {
                            if (c.wrapping_mul(2246822519) >> 16) % 4 != 0 {
                                return 0x1a2232;
                            }
                            let dim = |v: u32| ((v * 55) / 100).min(255);
                            let r = dim((c >> 16) & 0xFF);
                            let g = dim((c >> 8) & 0xFF);
                            let b = dim(c & 0xFF);
                            (0xFE << 24) | (r << 16) | (g << 8) | b
                        }
                        Some(NightLight::Neon) => (c & 0x00FF_FFFF) | (0xFE << 24),
                        None => {
                            // B99c round 2: a surface under an open night sky is
                            // never black. A big unlit roof came out at two or
                            // three percent and, beside lit water, read as a hole
                            // punched in the frame. Each face keeps a floor of the
                            // sky's own colour, written emissive so the ambient
                            // tint does not multiply it away again.
                            let r = (c >> 16) & 0xFF;
                            let g = (c >> 8) & 0xFF;
                            let b = c & 0xFF;
                            if r.max(g).max(b) < 74 {
                                return (0xFE << 24) | (0x22 << 16) | (0x2a << 8) | 0x3c;
                            }
                            c
                        }
                    }
                })
                .collect()
        } else {
            px
        };
        // Crop to the drawn pixels: the catalogue sizes its sprite box for the
        // worst case (a 250-px tower's shadow reach), which leaves large empty
        // margins that would otherwise be kept in memory for every sprite.
        let mut px = px;
        if ruin != 0 {
            crate::ruin::apply(&mut px, s.w, s.h, s.ox, s.oy, ruin, seed);
        }
        // B76 r3: the surface tags travel with the pixels (cropped to the same
        // box, packed two to a byte, so they cost an eighth of the pixels).
        let (surf_tags, _, _, _, _) = crop_plane(&px, &s.surf, s.w, s.h, s.ox, s.oy);
        let surf = render::snow::pack(&surf_tags);
        let (px, w, h, ox, oy) = crop(&px, s.w, s.h, s.ox, s.oy);
        // B72: the panes' pixels move with the crop.
        let (dx, dy) = (s.ox - ox, s.oy - oy);
        let panes: Vec<render::scene::KitSpritePane> = vis_panes
            .iter()
            .map(|p| render::scene::KitSpritePane {
                px: p.px.iter().map(|(x, y)| ((x - dx as i16), (y - dy as i16))).collect(),
                warm: p.warm,
                sealed: p.sealed,
                floor: p.floor,
                floors: p.floors,
            })
            .collect();
        let foot = KitSprite::footprint_of(&px, w, h, ox, oy);
        let kit = KitSprite {
            w,
            h,
            ox,
            oy,
            px: std::sync::Arc::new(render::scene::KitPixels::from_colors(&px)),
            top,
            foot,
            roof: s.roof,
            deck: s.deck,
            lights: s.lights.iter().map(|&(x, y, c)| (x - dx as i16, y - dy as i16, c)).collect(),
            panes,
            surf,
            fences: s.fences.clone(),
            face_top,
        };
        // B76 r3: how much of the sprite's *skyline* is a snow surface. A column's
        // first drawn pixel is the top of whatever stands there (a ridge, a deck,
        // a spire); if most of those are untagged, this roof will stay bare.
        let (kw, kh) = (kit.w.max(1), kit.h);
        let mut tops = 0usize;
        let mut bare = 0usize;
        for x in 0..kw {
            for y in 0..kh {
                let j = y * kw + x;
                if kit.px[j] == 0 {
                    continue;
                }
                tops += 1;
                let t = kit.surf_at(x, y);
                if !matches!(
                    t,
                    render::snow::FLAT
                        | render::snow::SLOPE_GENTLE
                        | render::snow::SLOPE_MEDIUM
                        | render::snow::SLOPE_STEEP
                        | render::snow::RIDGE
                        | render::snow::LEDGE
                        | render::snow::EQUIP_TOP
                        | render::snow::FOLIAGE
                ) {
                    bare += 1;
                }
                break;
            }
        }
        let bare = (tops > 0 && bare * 10 > tops * 4).then_some((bare, tops));
        let snowed = (0..kw * kh).any(|j| {
            matches!(
                kit.surf_at(j % kw, j / kw),
                render::snow::FLAT
                    | render::snow::SLOPE_GENTLE
                    | render::snow::SLOPE_MEDIUM
                    | render::snow::SLOPE_STEEP
                    | render::snow::EQUIP_TOP
                    | render::snow::LEDGE
            )
        });
        (kit, bare, snowed)
    }
}

/// Sprite cache: one entry per (spec, light bucket).
#[derive(Default)]
pub struct KitCache {
    map: HashMap<SpriteKey, u16>,
    /// The land's building style (D66 item 4).
    biome: crate::style::BiomeStyle,
    /// B243: the world's theme (one per world, like the land, so it is not
    /// part of the sprite key).
    theme: map::Theme,
    /// (`None`: let go)
    keys: Vec<Option<EntryKey>>,
    /// The spec each cached sprite was built for (report / test helper;
    /// `None` for a set piece or a slot let go).
    specs: Vec<Option<BuildingSpec>>,
    /// B243: the set pieces' sprites, by (kind, seed, light bucket, stage, mask).
    pieces: HashMap<(map::theme::PropKind, u32, u8, u8, u8), u16>,
    sprites: Vec<KitSprite>,
    /// B269: slots whose sprite was let go (a light no longer worn), to be used again.
    free: Vec<u16>,
    /// B269: slots filled since [`Self::take_fresh`].
    fresh: Vec<u16>,
    /// Bytes held by the sprite pixels, kept as they are pushed.
    bytes_held: usize,
    /// B76 r3: sprites whose skyline is mostly not snow surface.
    bare_roofs: Vec<(crate::BuildingFunction, Option<crate::BuildingType>, usize, usize)>,
    /// B76 r3: sprites with no snow surface (see `CacheReport::unsnowed`).
    unsnowed: usize,
    /// Draws served from the cache and sprites actually rasterised.
    pub hits: usize,
    pub builds: usize,
    /// Lots that had to reuse another lot's sprite because the cache was full.
    pub reused: usize,
}

impl KitCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// A cache whose sprites wear one land's vernacular (D66).
    pub fn with_style(biome: crate::style::BiomeStyle) -> Self {
        Self {
            biome,
            ..Self::default()
        }
    }

    /// B243: dress this world's buildings for its theme. Call before the first
    /// sprite is built (a change drops the cached sprites' keys, so a theme
    /// set later rebuilds rather than mixing two looks).
    pub fn set_theme(&mut self, theme: map::Theme) {
        if theme != self.theme {
            self.theme = theme;
            self.map.clear();
            self.pieces.clear();
        }
    }

    pub fn theme(&self) -> map::Theme {
        self.theme
    }

    /// The sprite index (1-based, for `CityObj::kit`) for one lot, building it
    /// on first use.
    pub fn index_for(&mut self, o: &CityObj, light: &Light) -> u16 {
        self.index_for_ruin(o, light, 0)
    }

    /// As [`Self::index_for`], for a building the world's ending has done
    /// something to (B50): `ruin` is a `sim::ending::R_*` code.
    pub fn index_for_ruin(&mut self, o: &CityObj, light: &Light, ruin: u8) -> u16 {
        self.index_for_in(o, light, ruin, None).0
    }

    /// The spec a lot is drawn with (its neighbours so far are in `chosen`).
    fn planned(&self, o: &CityObj, chosen: Option<&mut Placed>) -> Option<LotChoice> {
        // B243 round 2: the generated designs read the theme while this
        // lot's design is chosen.
        crate::theme::drawing_for(self.theme, || self.planned_themed(o, chosen))
    }

    fn planned_themed(&self, o: &CityObj, mut chosen: Option<&mut Placed>) -> Option<LotChoice> {
        let themed;
        let o = if self.theme.is_themed() {
            themed = crate::theme::adapt(o, self.theme);
            &themed
        } else {
            o
        };
        let mut spec = spec_for(o)?;
        spec.biome = self.biome;
        // B243: no rooftop bars or pools in a castle town.
        if self.theme.is_horse_age() {
            spec.roof_venue = 0;
        }
        // B317: the seed the lot must wear when it gives up its hand-made tower.
        let mut moved = None;
        let mut sig = spec.building_type.and_then(signature_id);
        if let Some(map) = chosen.as_deref_mut() {
            // B299a: the hand-made towers follow the same repeat rule as the
            // generated ones — one per district, never twice within the reach.
            if let Some(id) = sig {
                let style = spec.style;
                let free = |i: usize| !map.sig_clash(o.x, o.y, o.w, o.h, style, i);
                if !free(id) {
                    match signature_seed(o, spec.seed, free) {
                        Some((seed, idx)) => {
                            spec.seed = seed;
                            spec.building_type = Some(crate::BuildingType::TOWERS_16[idx]);
                            sig = Some(idx);
                        }
                        // B317: every hand-made tower is taken here, so the lot
                        // draws a generated tower. It also takes a seed the
                        // signature rule leaves alone, and its spec is made
                        // again from that seed: the lot's own spec then says
                        // what the picture shows (the gate's stand-in check,
                        // the names and the feed read the lot, not the sprite).
                        // The walk is a pure function of the lot's seed, so a
                        // saved city draws the same tower again.
                        None => {
                            spec.building_type = None;
                            if let Some(s) = generated_seed(o) {
                                let mut alt = o.clone();
                                alt.seed = s;
                                if let Some(g) = spec_for(&alt) {
                                    spec = g;
                                    spec.biome = self.biome;
                                    if self.theme.is_horse_age() {
                                        spec.roof_venue = 0;
                                    }
                                    moved = Some(s);
                                }
                            }
                            sig = None;
                        }
                    }
                }
            }
            let is_tower = spec.function == crate::BuildingFunction::Tower;
            let style = spec.style;
            // B299a: a tall lot counts against its district's flat-deck ceiling.
            // A lot with a rooftop venue cannot change its crown (the venue is
            // drawn on a flat deck), so only the rest are nudged off it.
            let tall = is_tower || o.storeys >= 8;
            let can_change_top = spec.roof_venue == 0;
            if crate::genkit::key_of(&spec).is_some() {
                // B299: one rule now — the design's *visual* key may not repeat
                // within reach or past the district's cap, and a touching
                // neighbour's rules still hold. When a look cannot be avoided the
                // pick takes the least-worn variant rather than a duplicate.
                let clash = |k: crate::genkit::DesignKey| {
                    map.clash(o.x, o.y, o.w, o.h, is_tower, style, k)
                        || (can_change_top && map.flat_over(style, tall, k))
                        || map.glass_over(style, tall, k)
                };
                let score = |k: crate::genkit::DesignKey| {
                    (map.near(o.x, o.y, o.w, o.h, k), map.worn(style, k))
                };
                if let Some(seed) = crate::genkit::nudge_seed_spread(&spec, clash, score) {
                    spec.seed = seed;
                }
            }
            // B299a/B299b: the crown and glass ceilings are checked for **every**
            // tall lot, not only the ones the skin rule sent looking for another
            // seed (most lots never clash, so a check inside `clash` alone was
            // never asked). The skin rule's own fallback can hand back a flat
            // deck or a curtain wall, so one walk asks for a design that passes
            // both — leaving the flat deck must not land on blue glass, and
            // leaving glass must not land on the flat deck.
            let over = |k: crate::genkit::DesignKey| {
                map.glass_over(style, tall, k) || (can_change_top && map.flat_over(style, tall, k))
            };
            if crate::genkit::key_of(&spec).is_some_and(over) {
                let ok = |d: &crate::genkit::Design| {
                    let k = d.key();
                    !map.glass_over(style, tall, k)
                        && (!can_change_top || !map.flat_over(style, tall, k))
                };
                if let Some(seed) = crate::genkit::nudge_tall(&spec, ok) {
                    spec.seed = seed;
                }
            }
            if let Some(id) = sig {
                map.insert_sig(o.x, o.y, o.w, o.h, style, id);
            }
            if let Some(k) = crate::genkit::key_of(&spec) {
                map.insert(o.x, o.y, o.w, o.h, is_tower, style, k, tall);
            }
        }
        Some(LotChoice { spec, seed: moved })
    }

    /// No room for another sprite (B99): lots share what there is.
    pub fn full(&self) -> bool {
        self.sprites.len() - self.free.len() >= CACHE_CAP || self.bytes_held >= CACHE_BYTES
    }

    /// B269: every lot's sprite under `light` where it is cached (0 = the lot has none, `None` = not baked
    /// yet), and the sprites still to bake, in the order [`Self::attach_ruined`] would bake them.
    /// B317: `objects` takes the seed of any lot that gives up its hand-made
    /// tower (so the lot's own spec and the sprite agree), as `attach` does.
    pub fn plan(&self, objects: &mut [CityObj], light: &Light, ruin: &[u8]) -> (Vec<Option<u16>>, Vec<Wanted>) {
        let mut chosen = Placed::default();
        let mut wanted: Vec<Wanted> = Vec::new();
        let mut seen: std::collections::HashSet<SpriteKey> = Default::default();
        let at = objects
            .iter_mut()
            .enumerate()
            .map(|(i, o)| {
                let r = ruin.get(i).copied().unwrap_or(0);
                let Some(choice) = self.planned(o, Some(&mut chosen)) else { return Some(0) };
                if let Some(s) = choice.seed {
                    o.seed = s;
                }
                let key = (choice.spec, light.bucket, r, light.wall_key());
                if let Some(i) = self.map.get(&key) {
                    return Some(i + 1);
                }
                if seen.insert(key.clone()) {
                    wanted.push(Wanted { key, light: *light, seed: o.seed, theme: self.theme });
                }
                None
            })
            .collect();
        (at, wanted)
    }

    /// B269: the slots of sprites for any light but this one.
    pub fn of_other_lights(&self, light: &Light) -> Vec<u16> {
        let pieces = self.pieces.iter().filter(|(k, _)| k.2 != light.bucket).map(|(_, &i)| i);
        self.map.iter().filter(|(k, _)| (k.1, k.3) != (light.bucket, light.wall_key())).map(|(_, &i)| i).chain(pieces).collect()
    }

    /// B269: let go of these slots (nothing may be wearing them).
    pub fn let_go(&mut self, slots: &[u16]) {
        let gone: std::collections::HashSet<u16> = slots.iter().copied().collect();
        self.map.retain(|_, i| !gone.contains(i));
        self.pieces.retain(|_, i| !gone.contains(i));
        for &i in &gone {
            let k = std::mem::replace(&mut self.sprites[i as usize], blank());
            self.bytes_held -= k.px.bytes() + k.surf.len();
            self.keys[i as usize] = None;
            self.specs[i as usize] = None;
            self.free.push(i);
        }
    }

    /// B269: the slots filled since the last call, with copies for the scene (the pixels are shared).
    pub fn take_fresh(&mut self) -> Vec<(usize, KitSprite)> {
        std::mem::take(&mut self.fresh).into_iter().map(|i| (i as usize, self.sprites[i as usize].clone())).collect()
    }

    /// B269: take in a sprite baked elsewhere. False if it is known or there is no room.
    pub fn absorb(&mut self, b: Baked) -> bool {
        if self.full() || self.map.contains_key(&b.key) {
            return false;
        }
        self.insert(b);
        true
    }

    /// The one path both attach functions and the single-lot callers take.
    /// `chosen` is the city so far, for the neighbour rule: B73b's towers may
    /// not share shaft+facade+material with a tower that touches them. Returns
    /// the kit index (1-based) and, when the lot gave up its hand-made tower,
    /// the seed it must wear for its own spec to agree (B317).
    fn index_for_in(
        &mut self,
        o: &CityObj,
        light: &Light,
        ruin: u8,
        chosen: Option<&mut Placed>,
    ) -> (u16, Option<u32>) {
        let Some(choice) = self.planned(o, chosen) else {
            return (0, None);
        };
        let moved = choice.seed;
        let spec = choice.spec;
        let key = (spec.clone(), light.bucket, ruin, light.wall_key());
        if let Some(i) = self.map.get(&key) {
            self.hits += 1;
            return (i + 1, moved);
        }
        if self.full() {
            // Full: reuse the nearest sprite of the same function, so the city
            // stays one art system (never a mix of kit sprites and engine art).
            self.reused += 1;
            let want = EntryKey {
                function: spec.function,
                style: spec.style,
                storeys: spec.storeys,
                footprint: spec.footprint,
                ruin,
            };
            return (self.fallback(want).map(|i| i + 1).unwrap_or(0), moved);
        }
        (
            self.insert(
                Wanted { key, light: *light, seed: moved.unwrap_or(o.seed), theme: self.theme }.bake(),
            ) + 1,
            moved,
        )
    }

    fn insert(&mut self, b: Baked) -> u16 {
        let Baked { key, kit, bare, snowed } = b;
        let (spec, ruin) = (&key.0, key.2);
        let entry = EntryKey {
            function: spec.function,
            style: spec.style,
            storeys: spec.storeys,
            footprint: spec.footprint,
            ruin,
        };
        let i = self.put(kit, bare, snowed, entry, Some(spec.clone()), spec.building_type);
        self.map.insert(key, i);
        i
    }

    /// A baked sprite into a free slot (or a new one): the one place the
    /// slots, the byte count and the snow report are kept (buildings and
    /// B243's set pieces alike).
    fn put(
        &mut self,
        kit: KitSprite,
        bare: Option<(usize, usize)>,
        snowed: bool,
        entry: EntryKey,
        spec: Option<BuildingSpec>,
        building_type: Option<crate::BuildingType>,
    ) -> u16 {
        let i = match self.free.pop() {
            Some(i) => i,
            None => {
                self.sprites.push(blank());
                self.keys.push(None);
                self.specs.push(None);
                self.sprites.len() as u16 - 1
            }
        };
        let at = i as usize;
        self.bytes_held += kit.px.bytes() + kit.surf.len();
        if let Some((bare, tops)) = bare {
            self.bare_roofs.push((entry.function, building_type, bare, tops));
        }
        if !snowed {
            self.unsnowed += 1;
        }
        self.sprites[at] = kit;
        self.keys[at] = Some(entry);
        self.specs[at] = spec;
        self.fresh.push(i);
        self.builds += 1;
        i
    }

    /// B243: the theme's set pieces as city objects with their kit sprites
    /// (built on first use, shared like a building's). Append the result to
    /// the lots before handing the city to the scene. A piece is never a
    /// fallback for a building (its key holds ruin code 0xFF).
    pub fn set_pieces(&mut self, plan: &[crate::setpiece::Placed], light: &Light) -> Vec<CityObj> {
        let night = light.bucket == Light::NIGHT_BUCKET || light.bucket == 3;
        let mut out = Vec::with_capacity(plan.len());
        for p in plan {
            // A few designs per kind (the seed picks one of eight), so the cache
            // holds a handful of sprites, not one per piece.
            // Walls take one design (their look is the neighbour mask).
            // Stage 3: ring walls take three (a cannon on some straight runs).
            let variant = match p.kind {
                map::theme::PropKind::Wall => 0,
                map::theme::PropKind::RingWall => p.seed % 3,
                _ => p.seed % 8,
            };
            let key = (p.kind, variant, light.bucket, p.stage, p.mask);
            let idx = match self.pieces.get(&key) {
                Some(&i) => i,
                None => {
                    let mut s = crate::Sprite::new(1, 1);
                    crate::setpiece::draw(p.kind, variant, p.stage, p.mask, night, &mut s);
                    let (kit, bare, snowed) = bake_sprite(s, light, 0, variant);
                    let entry = EntryKey {
                        function: BuildingFunction::Landmark,
                        style: BuildingStyle::European,
                        storeys: 0,
                        footprint: (p.kind.size() as u8, p.kind.size() as u8),
                        ruin: 0xFF,
                    };
                    let i = self.put(kit, bare, snowed, entry, None, None);
                    self.pieces.insert(key, i);
                    i
                }
            };
            let size = p.kind.size();
            out.push(CityObj {
                arch: 0,
                x: p.x,
                y: p.y,
                w: size,
                h: size,
                level: p.level,
                kind: render::ObjKind::SetPiece,
                storeys: 0,
                style: 0,
                stage: Stage::Finished,
                seed: p.seed,
                front: 1,
                t: 0.0,
                kit: idx + 1,
                wear: render::Wear::default(),
                driveway: 0,
            });
        }
        out
    }

    /// The closest cached sprite to `want`: same function and style first, then
    /// same function. `None` only if the cache holds nothing of that function.
    fn fallback(&self, want: EntryKey) -> Option<u16> {
        let same = |k: &EntryKey| k.function == want.function && k.ruin == want.ruin;
        let mut best: Option<(i32, usize)> = None;
        for (i, k) in self.keys.iter().enumerate() {
            let Some(k) = k else { continue };
            if !same(k) {
                continue;
            }
            // Lower is better: style mismatch costs 1000, storey difference 1.
            let mut cost = (k.storeys as i32 - want.storeys as i32).abs();
            if k.style != want.style {
                cost += 1000;
            }
            if k.footprint != want.footprint {
                cost += 100;
            }
            if best.map(|(c, _)| cost < c).unwrap_or(true) {
                best = Some((cost, i));
            }
        }
        best.map(|(_, i)| i as u16)
    }

    /// Fill in every lot's `kit` index.
    pub fn attach(&mut self, objects: &mut [CityObj], light: &Light) {
        let mut chosen = Placed::default();
        for o in objects.iter_mut() {
            let (kit, seed) = self.index_for_in(o, light, 0, Some(&mut chosen));
            o.kit = kit;
            if let Some(s) = seed {
                o.seed = s;
            }
        }
    }

    /// As [`Self::attach`], with the ending's ruin code for each object, in
    /// the same order (B50). A short list means "intact" for the rest.
    pub fn attach_ruined(&mut self, objects: &mut [CityObj], light: &Light, ruin: &[u8]) {
        let mut chosen = Placed::default();
        for (i, o) in objects.iter_mut().enumerate() {
            let (kit, seed) =
                self.index_for_in(o, light, ruin.get(i).copied().unwrap_or(0), Some(&mut chosen));
            o.kit = kit;
            if let Some(s) = seed {
                o.seed = s;
            }
        }
    }

    /// The spec a cached sprite was built for (test/report helper).
    pub fn spec_of(&self, i: usize) -> Option<&BuildingSpec> {
        self.specs.get(i).and_then(|s| s.as_ref())
    }

    /// A cached sprite (test/report helper).
    pub fn sprite_of(&self, i: usize) -> Option<&KitSprite> {
        self.sprites.get(i)
    }

    /// The footprint a cached sprite was built for (test/report helper).
    pub fn footprint_of(&self, i: usize) -> (u8, u8) {
        self.keys.get(i).and_then(|k| k.as_ref()).map(|k| k.footprint).unwrap_or((1, 1))
    }

    /// Hand the sprites to a scene.
    pub fn into_sprites(self) -> Vec<KitSprite> {
        self.sprites
    }

    /// How many sprites are cached so far.
    pub fn sprite_count(&self) -> usize {
        self.sprites.len()
    }

    /// Copies of the sprites added since `from` (B34: a growing city only needs
    /// the new ones appended to the scene, not the whole set handed over again).
    pub fn sprites_from(&self, from: usize) -> Vec<KitSprite> {
        self.sprites.iter().skip(from).cloned().collect()
    }

    /// Bytes held by the sprite pixels (for the memory report).
    pub fn bytes(&self) -> usize {
        self.bytes_held
    }

    /// B76 r3: sprites with no surface snow can lie on (see
    /// [`CacheReport::unsnowed`]).
    pub fn unsnowed(&self) -> usize {
        self.unsnowed
    }

    /// B76 r3: the cached sprites whose skyline is mostly bare roof.
    pub fn bare_roofs(
        &self,
    ) -> &[(crate::BuildingFunction, Option<crate::BuildingType>, usize, usize)] {
        &self.bare_roofs
    }
}

/// Crop a plane to the pixels a sprite actually drew, keeping the anchor's
/// place relative to the image. Returns `(plane, w, h, ox, oy)`.
fn crop_plane(px: &[u32], plane: &[u8], w: usize, h: usize, ox: i32, oy: i32) -> (Vec<u8>, usize, usize, i32, i32) {
    let (mut x0, mut y0, mut x1, mut y1) = (w as i32, h as i32, -1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            if px[y * w + x] != 0 {
                x0 = x0.min(x as i32);
                x1 = x1.max(x as i32);
                y0 = y0.min(y as i32);
                y1 = y1.max(y as i32);
            }
        }
    }
    if x1 < x0 || y1 < y0 {
        return (vec![0], 1, 1, 0, 0);
    }
    let (nw, nh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let mut out = vec![0u8; nw * nh];
    for y in 0..nh {
        let src = (y0 as usize + y) * w + x0 as usize;
        out[y * nw..(y + 1) * nw].copy_from_slice(&plane[src..src + nw]);
    }
    (out, nw, nh, ox - x0, oy - y0)
}

/// Crop a sprite to the pixels it actually drew, keeping the anchor's place
/// relative to the image. Returns `(px, w, h, ox, oy)`.
fn crop(px: &[u32], w: usize, h: usize, ox: i32, oy: i32) -> (Vec<u32>, usize, usize, i32, i32) {
    let (mut x0, mut y0, mut x1, mut y1) = (w as i32, h as i32, -1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            if px[y * w + x] != 0 {
                x0 = x0.min(x as i32);
                x1 = x1.max(x as i32);
                y0 = y0.min(y as i32);
                y1 = y1.max(y as i32);
            }
        }
    }
    if x1 < x0 || y1 < y0 {
        // Nothing drawn: a 1x1 transparent sprite keeps the index valid.
        return (vec![0], 1, 1, 0, 0);
    }
    let (nw, nh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let mut out = vec![0u32; nw * nh];
    for y in 0..nh {
        let src = (y0 as usize + y) * w + x0 as usize;
        out[y * nw..(y + 1) * nw].copy_from_slice(&px[src..src + nw]);
    }
    (out, nw, nh, ox - x0, oy - y0)
}

/// The hand-made archetype the old `resolved_type` picked for a lot, so the
/// report's "before" pass draws the catalogue exactly as it was.
fn legacy_type(function: BuildingFunction, seed: u32) -> crate::BuildingType {
    use crate::BuildingType as T;
    let v = (seed % 4) as usize;
    match function {
        BuildingFunction::House => [
            T::NewEnglandCape,
            T::NewEnglandColonial,
            T::NewEnglandSaltbox,
            T::NewEnglandFarmhouse,
        ][v],
        BuildingFunction::Townhouse => [
            T::EuropeanHaussmann,
            T::EuropeanStuccoTownhouse,
            T::EuropeanCanalHouse,
            T::EuropeanOldTownHalfTimbered,
        ][v],
        BuildingFunction::Shop => [
            T::BrickShop2Storey,
            T::BrickBakeryCafe3Storey,
            T::BrickCornerStore4Storey,
            T::BrickBookstoreArcade,
        ][v],
        BuildingFunction::Apartment => T::APARTMENTS_8[(v + (seed as usize % 6)) % 8],
        BuildingFunction::Office => T::OFFICES_8[(v + (seed as usize % 6)) % 8],
        BuildingFunction::Industrial => [
            T::IndustrialBrickFactory,
            T::IndustrialWarehouse,
            T::IndustrialSilos,
            T::IndustrialPowerSubstation,
        ][v],
        BuildingFunction::Civic => [
            T::CivicSchool,
            T::CivicTownHall,
            T::CivicLibrary,
            T::CivicFireStation,
            T::CivicHospital,
        ][v % 5],
        // A tower keeps B73b's own split (signature or generated).
        BuildingFunction::Tower => T::TowerGenerated,
        BuildingFunction::Landmark => T::CivicGenerated,
    }
}

/// The kit's generated type for a function (B73c): every family but the
/// landmarks comes from the generator now.
fn generated_type(function: BuildingFunction) -> crate::BuildingType {
    use crate::BuildingType as T;
    match function {
        BuildingFunction::House => T::HouseGenerated,
        BuildingFunction::Townhouse => T::TownhouseGenerated,
        BuildingFunction::Shop => T::ShopGenerated,
        BuildingFunction::Apartment => T::ApartmentGenerated,
        BuildingFunction::Office => T::OfficeGenerated,
        BuildingFunction::Tower => T::TowerGenerated,
        BuildingFunction::Industrial => T::IndustrialGenerated,
        BuildingFunction::Civic => T::CivicGenerated,
        // A landmark is hand-made art; this is never reached for one.
        BuildingFunction::Landmark => T::CivicGenerated,
    }
}

/// The buildkit spec for a lot, or `None` when the engine's own art should draw
/// it (parks, construction sites, barns).
/// One of the hand-made signature towers, if one is drawn for a footprint that
/// fits this lot (B100): the art is made for its own plan (1x1 or 1x2) and
/// stands wherever that plan fits; on a smaller or turned lot it would reach
/// into the neighbour's ground, so the lot gets a generated tower instead.
fn signature_tower(h: u32, o: &CityObj) -> Option<crate::BuildingType> {
    let bt = crate::BuildingType::TOWERS_16[(h / 14) as usize % 16];
    let (fw, fh) = bt.default_spec(0, 0).footprint;
    (fw as i32 <= o.w && fh as i32 <= o.h).then_some(bt)
}

/// B299a: which of the 16 hand-made towers an archetype is, if it is one.
fn signature_id(bt: crate::BuildingType) -> Option<usize> {
    crate::BuildingType::TOWERS_16.iter().position(|t| *t == bt)
}

/// B299a: one step of the seed walk the repeat rules use (B299/B299a). The same
/// arithmetic as `genkit::nudge_seed_spread`, so the two stay in step.
fn walk_seed(seed: u64, step: u64) -> u64 {
    seed.wrapping_add(0x9E37_79B9_7F4A_7C15)
        .rotate_left(7)
        .wrapping_add(step.wrapping_mul(0x517C_C1B7_2722_0A95))
}

/// B299a: the hand-made tower a lot may draw. The lot's own seed first, then the
/// seed walk, taking the first signature tower that fits the lot and is free
/// (`free`: not within the reach and not already in the district). `None` means
/// no hand-made tower is free, so the lot takes a generated one — the rule is
/// obeyed rather than falling back to a duplicate.
fn signature_seed(o: &CityObj, base: u64, mut free: impl FnMut(usize) -> bool) -> Option<(u64, usize)> {
    let mut seed = base;
    for step in 0..=SIG_TRIES {
        if step > 0 {
            seed = walk_seed(seed, step);
        }
        let h = crate::color::hash_seed(seed, 0x51);
        if h % 14 != 0 {
            continue;
        }
        let idx = (h / 14) as usize % 16;
        let (fw, fh) = crate::BuildingType::TOWERS_16[idx].default_spec(0, 0).footprint;
        if fw as i32 <= o.w && fh as i32 <= o.h && free(idx) {
            return Some((seed, idx));
        }
    }
    None
}

/// B317: the seed a lot takes when it gives up the hand-made tower its own seed
/// asks for. The signature rule reads `hash_seed(o.seed, 0x51) % 14` straight
/// from the lot's seed, so the first step of the seed walk whose hash is not a
/// signature seed leaves the lot a generated tower. Pure in the lot, so the same
/// city draws the same tower after a reload.
fn generated_seed(o: &CityObj) -> Option<u32> {
    let mut seed = o.seed as u64;
    for step in 0..=GEN_TRIES {
        if step > 0 {
            seed = walk_seed(seed, step);
        }
        let s = seed as u32;
        if crate::color::hash_seed(s as u64, 0x51) % 14 != 0 {
            return Some(s);
        }
    }
    None
}

pub fn spec_for(o: &CityObj) -> Option<BuildingSpec> {
    // B35: tall buildings and landmarks go up through the kit's construction
    // stages (excavation, foundation, framing with a tower crane, cladding);
    // cottages keep the engine's own stage art, which is cheaper and reads fine.
    let stage = kit_stage(o.stage);
    // B43c: every plot under construction uses the engine's site art (frame,
    // scaffold, cranes), so a tall tower and a cottage read alike.
    if stage != ConstructionStage::Finished {
        return None;
    }
    use crate::BuildingType as T;
    use render::city::LandmarkKind as R;
    let (function, landmark, forced) = match o.kind {
        // B39: the settlers' log cabin is engine art (the catalogue has none).
        ObjKind::LogCabin => return None,
        // B243: a set piece's sprite is built by `set_pieces`, not from a spec.
        ObjKind::SetPiece => return None,
        ObjKind::Park | ObjKind::Cemetery => return None,
        // B59: the car places are engine art too (a forecourt, a car park).
        ObjKind::CarPark
        | ObjKind::CarParkDeck
        | ObjKind::GasStation
        | ObjKind::ChargingHub
        | ObjKind::DriveThrough
        | ObjKind::CarWash
        | ObjKind::Dealership
        | ObjKind::Motel => return None,
        ObjKind::Landmark(R::Plaza) => return None,
        // B62: the zoo and the castle are engine art.
        ObjKind::Landmark(R::Zoo | R::Castle | R::Courthouse | R::PoliceStation | R::PostOffice) => return None,
        // The civic four are catalogue buildings, not "landmark" archetypes.
        ObjKind::Landmark(R::School) => (BuildingFunction::Civic, None, Some(T::CivicSchool)),
        ObjKind::Landmark(R::Library) => (BuildingFunction::Civic, None, Some(T::CivicLibrary)),
        ObjKind::Landmark(R::FireStation | R::FireShed) => {
            (BuildingFunction::Civic, None, Some(T::CivicFireStation))
        }
        ObjKind::Landmark(R::Hospital) => (BuildingFunction::Civic, None, Some(T::CivicHospital)),
        // B52: the government district. The kit's civic catalogue has no court,
        // police station or post office of its own, so each wears the nearest
        // archetype and the renderer's civic dressing (columns, flags, the blue
        // lamp, the mail box) makes them read as what they are.
        ObjKind::Landmark(R::Courthouse) => (BuildingFunction::Civic, None, Some(T::CivicTownHall)),
        ObjKind::Landmark(R::PoliceStation) => (BuildingFunction::Civic, None, Some(T::CivicFireStation)),
        ObjKind::Landmark(R::PostOffice) => (BuildingFunction::Civic, None, Some(T::CivicLibrary)),
        ObjKind::Landmark(R::Cathedral) => {
            (BuildingFunction::Landmark, Some(LandmarkKind::Cathedral), None)
        }
        ObjKind::Landmark(R::Station) => (
            BuildingFunction::Landmark,
            Some(LandmarkKind::TrainStation),
            None,
        ),
        ObjKind::Landmark(R::Museum) => (BuildingFunction::Landmark, Some(LandmarkKind::Museum), None),
        ObjKind::Landmark(R::Stadium) => {
            (BuildingFunction::Landmark, Some(LandmarkKind::Stadium), None)
        }
        ObjKind::Landmark(R::SignatureTower) => (
            BuildingFunction::Landmark,
            Some(LandmarkKind::SignatureTower),
            None,
        ),
        ObjKind::Landmark(R::Lighthouse) => (
            BuildingFunction::Landmark,
            Some(LandmarkKind::Lighthouse),
            None,
        ),
        ObjKind::Landmark(R::Port) => (
            BuildingFunction::Landmark,
            Some(LandmarkKind::ContainerPort),
            None,
        ),
        ObjKind::Landmark(R::FerrisWheel) => (
            BuildingFunction::Landmark,
            Some(LandmarkKind::FerrisWheel),
            None,
        ),
        // B80: a farmstead's house (lot style 6) is the kit's farmhouse.
        ObjKind::House if o.style == 6 => (BuildingFunction::House, None, Some(T::NewEnglandFarmhouse)),
        ObjKind::House => (BuildingFunction::House, None, None),
        ObjKind::Townhouse => (BuildingFunction::Townhouse, None, None),
        ObjKind::Apartment => (BuildingFunction::Apartment, None, None),
        ObjKind::Shop | ObjKind::Store => (BuildingFunction::Shop, None, None),
        ObjKind::Office => (BuildingFunction::Office, None, None),
        ObjKind::Tower => (BuildingFunction::Tower, None, None),
        // B80: a barn is the engine's own art (red walls, gambrel roof, silo).
        ObjKind::Barn => return None,
        ObjKind::Industry => (BuildingFunction::Industrial, None, None),
        // B73c: the village church and the hall keep their program; the kit
        // generates their architecture.
        ObjKind::Church => (BuildingFunction::Civic, None, Some(T::CivicChurch)),
        ObjKind::Hall => (BuildingFunction::Civic, None, Some(T::CivicTownHall)),
    };
    let style = match o.style {
        1 => BuildingStyle::European,
        2 => BuildingStyle::Suburban,
        3 => BuildingStyle::ModernGlass,
        4 => BuildingStyle::HighEnd,
        5 => BuildingStyle::Industrial,
        _ => {
            if o.storeys >= 8 {
                BuildingStyle::ModernGlass
            } else if o.storeys <= 2 {
                BuildingStyle::NewEngland
            } else {
                BuildingStyle::BrickMainStreet
            }
        }
    };
    let era = match o.storeys {
        0 | 1 => Era::Village,
        2..=4 => Era::Town,
        5..=9 => Era::City,
        _ => Era::Metropolis,
    };
    // B78 (D84): age now comes from the sim — the lot's own years, not a dice
    // roll. `Wear::grime` is what shows (the streak/moss pass in `render::wear`);
    // `repaint` and `fascia` change the *design*: a renovated building comes back
    // with a new paint scheme, an extension or a loft (a new seed), and a shop
    // that changed hands gets a new fascia and sign.
    // The sprite itself stays crisp: all the weathering (streaks, soot, moss,
    // paint fade) happens once, in `render::wear`, so an aged city is one system
    // rather than two that disagree.
    let age = 0.0f32;
    // Every generated family gets the lot's own seed (position, height and the
    // sim's seed folded in), so two lots are two buildings; `attach*` steps a
    // clashing neighbour's seed (see `genkit::nudge_seed`). The street theme is
    // a coarser hash — the block the lot stands on — so a row shares a paint and
    // a roof family but no two houses are the same building (brief §4).
    let legacy = kit_legacy();
    let is_tower = function == BuildingFunction::Tower;
    // B195/D177: a roof with a venue is the kit's own generated building (a
    // flat deck the furniture is drawn on), never a hand-made archetype.
    let roof_venue = if legacy { 0 } else { o.roof_venue().map_or(0, |v| map::rooftop::pack(v, o.seed)) };
    let seed = if legacy && !is_tower {
        (o.seed as u64 % 6) * 0x9E37_79B9
    } else {
        (o.seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ ((o.x as u64) << 22)
            ^ ((o.y as u64) << 7)
            ^ ((o.storeys as u64) << 44)
    };
    // A repaint or a new fascia is a new design for the same lot: fold the count
    // into the seed so the kit's generator picks a different scheme (and, for a
    // house, now and then a slightly different massing — the loft/extension).
    let seed = seed
        ^ (o.wear.repaint as u64).wrapping_mul(0x2545_F491_4F6C_DD1D)
        ^ (o.wear.fascia as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let block = (o.x.div_euclid(6), o.y.div_euclid(5));
    let theme = (crate::color::hash2(block.0, block.1) % 251) as u8;
    // The archetype a lot draws: hand-made art for the landmarks and the rare
    // signature towers, the kit for everything else (B73c).
    let building_type = if legacy {
        if is_tower {
            let h = crate::color::hash_seed(o.seed as u64, 0x51);
            if h % 14 == 0 {
                signature_tower(h, o)
            } else {
                None
            }
        } else {
            forced.or_else(|| {
                if landmark.is_some() {
                    None
                } else {
                    // The pre-B73c catalogue: every family a hand-made
                    // archetype, chosen the way `resolved_type` used to.
                    Some(legacy_type(function, o.seed))
                }
            })
        }
    } else if is_tower {
        let h = crate::color::hash_seed(o.seed as u64, 0x51);
        if h % 14 == 0 && roof_venue == 0 {
            signature_tower(h, o)
        } else {
            None
        }
    } else if landmark.is_some() {
        None
    } else {
        Some(forced.unwrap_or_else(|| generated_type(function)))
    };
    let arch = if legacy { 0 } else { o.arch };
    // B230 (D191): a world that has style sets grows **era-true** — a lot's
    // materials and massing follow the year it went up, not its storey count.
    // A legacy lot (an old save) keeps the storey-derived era it has always
    // had, so old worlds draw exactly what they drew before.
    let era = if arch == 0 {
        era
    } else {
        match map::arch::LotArch::unpack(arch).era {
            0 => Era::Settlement,
            1 => Era::Village,
            2 => Era::Town,
            3 => Era::City,
            _ => Era::Metropolis,
        }
    };
    Some(BuildingSpec {
        roof_venue,
        // B230: the lot's style set, parent city and build era (0 = legacy).
        arch,
        // The catalogue draws each archetype at its own size and ignores
        // `spec.footprint` (B32b finding), so a shallow lot — a 2x1 house plot —
        // must be given a shallow archetype or the building overhangs its
        // neighbours. 1.15x1.05 and 2.10x1.05 archetypes are the shallow ones.
        building_type,
        function,
        style,
        footprint: (o.w.clamp(1, 255) as u8, o.h.clamp(1, 255) as u8),
        storeys: o.storeys.max(1),
        era,
        age,
        seed,
        variant: if legacy {
            (o.seed % 4) as u8
        } else if function == BuildingFunction::Industrial {
            // B165: a works' chimney is the lot's own (the smoke draws from the
            // same answer): theme % 3 carries it, the rest of the theme is kept.
            (theme / 3) * 3 + render::industry::works_stack(o.seed, o.x, o.y)
        } else {
            theme
        },
        landmark_kind: landmark,
        stage,
        // Set by the cache that asks for the sprite (D66 item 4).
        biome: crate::style::BiomeStyle::Temperate,
        front: o.front,
        driveway: if o.kind == ObjKind::House && o.style != 6 { o.driveway } else { 0 },
    })
}

/// What kind of night light a catalogue pixel is (B36b).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NightLight {
    Warm,
    Cool,
    Neon,
}

/// Classify a night pixel: a warm tungsten pane (and its shaded variants), a cool
/// LED/TV pane, or a neon sign. Everything else is wall and gets tinted.
pub(crate) fn night_light(c: u32) -> Option<NightLight> {
    let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    // Warm tungsten: 0xffd27e and the shades the catalogue paints around it.
    // The bar is high on purpose: tan walls and brass trim must not glow (B38:
    // the dark towers' grey cross-bracing lit up at night).
    if r >= 0xd0 && g >= 0x90 && g <= 0xe8 && b <= 0x9c && r > b + 0x48 {
        return Some(NightLight::Warm);
    }
    // Cool LED/TV: 0xc8e6ff and its shades — bright and strongly blue, not a
    // blue-grey steel member.
    if b >= 0xd8 && g >= 0xc0 && r >= 0x98 && b > r + 0x30 {
        return Some(NightLight::Cool);
    }
    // Neon signs (color.rs NEON_*).
    const NEON: [(u32, u32, u32); 4] = [
        (0xff, 0x3e, 0xc8),
        (0x26, 0xe0, 0xff),
        (0xff, 0x9a, 0x3c),
        (0x36, 0xe6, 0x78),
    ];
    if NEON.contains(&(r, g, b)) {
        return Some(NightLight::Neon);
    }
    None
}

/// The kit's construction stage for a sim stage (B35/D33).
fn kit_stage(s: Stage) -> ConstructionStage {
    match s {
        Stage::Staked | Stage::Graded => ConstructionStage::Excavation,
        Stage::Foundation => ConstructionStage::Foundation,
        Stage::Framing | Stage::Scaffold => ConstructionStage::Framing,
        Stage::Roofed => ConstructionStage::Cladding,
        Stage::Finished => ConstructionStage::Finished,
    }
}

pub fn set_city(scene: &mut render::Scene, objects: Vec<CityObj>, light: &Light) -> CacheReport {
    set_city_in(scene, objects, light, crate::style::BiomeStyle::Temperate)
}

/// As [`set_city`], in a land's vernacular (D66 item 4).
pub fn set_city_in(
    scene: &mut render::Scene,
    mut objects: Vec<CityObj>,
    light: &Light,
    biome: crate::style::BiomeStyle,
) -> CacheReport {
    let mut cache = KitCache::with_style(biome);
    cache.attach(&mut objects, light);
    let report = CacheReport {
        sprites: cache.sprites.len(),
        bytes: cache.bytes(),
        hits: cache.hits,
        builds: cache.builds,
        reused: cache.reused,
        unsnowed: cache.unsnowed(),
        bare_roofs: cache.bare_roofs().to_vec(),
    };
    // One rebuild for sprites + city (B34: this used to be three).
    scene.set_city_with_sprites(cache.into_sprites(), objects);
    report
}

/// As [`set_city_in`], with the ending's ruin code for each lot (B50).
pub fn set_city_ruined(
    scene: &mut render::Scene,
    mut objects: Vec<CityObj>,
    light: &Light,
    biome: crate::style::BiomeStyle,
    ruin: &[u8],
) -> CacheReport {
    let mut cache = KitCache::with_style(biome);
    cache.attach_ruined(&mut objects, light, ruin);
    let report = CacheReport {
        sprites: cache.sprites.len(),
        bytes: cache.bytes(),
        hits: cache.hits,
        builds: cache.builds,
        reused: cache.reused,
        unsnowed: cache.unsnowed(),
        bare_roofs: cache.bare_roofs().to_vec(),
    };
    scene.set_city_with_sprites(cache.into_sprites(), objects);
    report
}

/// B243 round 2: as [`set_city_ruined`], for a world that may be themed: the
/// buildings wear the theme, the sim's reserved set-piece ground is drawn as
/// the theme's pieces, and the scene gets the theme's look (grade, motion,
/// halos). A realistic world is exactly `set_city_ruined`.
#[allow(clippy::too_many_arguments)]
pub fn set_city_themed(
    scene: &mut render::Scene,
    mut objects: Vec<CityObj>,
    light: &Light,
    biome: crate::style::BiomeStyle,
    ruin: &[u8],
    map: &map::TileMap,
    theme: map::Theme,
) -> CacheReport {
    let mut cache = KitCache::with_style(biome);
    cache.set_theme(theme);
    cache.attach_ruined(&mut objects, light, ruin);
    let plan = crate::setpiece::from_city(map, &mut objects, theme);
    if theme.is_themed() {
        objects.extend(cache.set_pieces(&plan, light));
    }
    let report = CacheReport {
        sprites: cache.sprites.len(),
        bytes: cache.bytes(),
        hits: cache.hits,
        builds: cache.builds,
        reused: cache.reused,
        unsnowed: cache.unsnowed(),
        bare_roofs: cache.bare_roofs().to_vec(),
    };
    scene.set_city_with_sprites(cache.into_sprites(), objects);
    scene.set_theme(crate::setpiece::look(&plan, theme));
    report
}

/// What the cache did, for the handback and the debug line.
#[derive(Clone, Debug, Default)]
pub struct CacheReport {
    pub sprites: usize,
    pub bytes: usize,
    pub hits: usize,
    pub builds: usize,
    /// Lots that reused another lot's sprite (cache full).
    pub reused: usize,
    /// B76 r3: sprites with no surface snow can lie on at all (their roof is a
    /// spire, a lattice or bare structure). The report keeps them honest.
    pub unsnowed: usize,
    /// B76 r3: sprites whose skyline is mostly not a snow surface — the roofs
    /// that would stay bare in winter. `(function, type, bare tops, tops)`.
    pub bare_roofs: Vec<(crate::BuildingFunction, Option<crate::BuildingType>, usize, usize)>,
}

/// The buildkit light for the scene's ambient state.
/// The window glow at which the evening's materials switch (see [`light_for`]).
/// Two steps only: a sprite set per step costs memory, and the frame's own
/// ambient runs continuously between them.
///
/// B240 (T142): the dusk step used to start at glow 0.30, which the sky reaches
/// with the sun still 19 degrees up (a November 15:00): the sunset skin's
/// skylights, crown lights and clerestories came on and the curtain walls took
/// their warm dusk reflection in full afternoon sun. It now starts with the sun
/// about 8 degrees up, just before the first room lights (`render::windows::
/// WINDOW_GLOW_ON`).
pub const DUSK_GLOW: f32 = 0.55;
pub const NIGHT_GLOW: f32 = 0.93;

pub fn light_for(tint: [f32; 3], glow: f32, hour: f32) -> Light {
    light_for_at(tint, glow, hour, 0.0, 0.0)
}

/// B104: as [`light_for`], with the sun's own side and warmth for the walls
/// (`sky::Palette::sun_side` / `wall_warm`). A caller that has no palette keeps
/// the old behaviour through [`light_for`].
pub fn light_for_at(tint: [f32; 3], glow: f32, hour: f32, sun_side: f32, sun_warm: f32) -> Light {
    let small_hours = (0.0..5.0).contains(&hour);
    // B99d: the night skin waits for the sky to be genuinely dark (the sun down
    // about 6 degrees), not for the glow to pass a half: at 0.72 the sun was
    // still up in a November evening and the city had already switched over.
    let bucket = if glow > NIGHT_GLOW && !small_hours {
        Light::NIGHT_BUCKET
    } else if glow > NIGHT_GLOW {
        // B38: 00:00-05:00 — night, but most windows have gone dark.
        3
    } else if glow > DUSK_GLOW {
        Light::SUNSET_BUCKET
    } else {
        Light::DAY_BUCKET
    };
    // B99d: night *materials* belong to the night buckets, not to "the glow has
    // passed a half". The old rule flipped a tower's glass to its night skin at
    // glow 0.5 while the sky was still an hour off sunset, and the dusk ambient
    // then turned that dark skin flat brown. `night` carries the fade itself, so
    // the glass darkens and the panes come on across the buckets instead of
    // snapping.
    let night = match bucket {
        Light::DAY_BUCKET => 0.0,
        Light::SUNSET_BUCKET => 0.30,
        _ => 1.0,
    };
    // B104: the wall light only exists while the sun is up and low. At night
    // there is no face to warm, whatever the hour.
    let sun_warm = if night >= 0.999 { 0.0 } else { sun_warm };
    Light {
        bucket,
        is_night: bucket == Light::NIGHT_BUCKET || bucket == 3,
        night,
        tint,
        hour,
        sun_side,
        sun_warm,
        flare_side: 0.0,
        flare: 0.0,
    }
}

/// B38/B104e: darken a *pale, neutral* material that is not a light — the dark
/// towers' near-white cross-bracing read as glowing zigzags at night, and the
/// night pass pulls it down to 42 % of its brightness.
///
/// Both tests are ramps, not cuts. They were hard (`min > 110 && max - min <
/// 45`) and a flat roof's own ±4 gravel grain straddles 110, so half of every
/// roof deck took the dim and half did not: downtown was TV static at dusk.
/// Now a surface a few levels brighter is a few levels dimmer, and pale steel
/// still ends up at 42 %.
fn dim_pale_steel(c: u32) -> Option<u32> {
    let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let bright = ((min as f32 - 100.0) / 80.0).clamp(0.0, 1.0);
    let neutral = ((50.0 - (max - min) as f32) / 30.0).clamp(0.0, 1.0);
    let steel = bright * neutral;
    if steel <= 0.0 {
        return None;
    }
    let f = 1.0 - 0.58 * steel;
    let dim = |v: u32| (v as f32 * f).round().min(255.0) as u32;
    Some((0xFF << 24) | (dim(r) << 16) | (dim(g) << 8) | dim(b))
}

#[cfg(test)]
mod evening_tests {
    use super::*;

    /// B104e: the night pass must not turn a smooth surface into speckle.
    ///
    /// The steel rule used to be a hard `min > 110 && max - min < 45` cut, and
    /// a flat roof's own +/-4 gravel grain straddles 110 — so half of every roof
    /// deck took the 42 % dim and half did not, and downtown read as TV static
    /// at dusk. Sweep a roof-coloured grey through the pass and check that
    /// neighbouring levels come out neighbouring.
    #[test]
    fn the_night_steel_rule_has_no_step() {
        let mut prev: Option<i32> = None;
        let mut worst = (0i32, 0u8);
        for v in 100u8..=200 {
            let c = (0xFFu32 << 24) | ((v as u32) << 16) | ((v as u32) << 8) | v as u32;
            let out = dim_pale_steel(c).map_or(c, |d| d);
            let r = ((out >> 16) & 0xFF) as i32;
            if let Some(p) = prev {
                let d = (r - p).abs();
                if d > worst.0 {
                    worst = (d, v);
                }
            }
            prev = Some(r);
        }
        assert!(
            worst.0 <= 6,
            "the night pass steps {} levels between v={} and its neighbour",
            worst.0,
            worst.1
        );
    }

    /// B99d: night *materials* belong to the night buckets. The old rule flipped
    /// them at glow 0.5, which is still an hour before sunset in November, and
    /// the dusk ambient then turned the dark skin flat brown.
    #[test]
    fn night_materials_wait_for_the_night_bucket() {
        let day = light_for([1.0, 1.0, 1.0], 0.05, 12.0);
        assert_eq!(day.bucket, Light::DAY_BUCKET);
        assert_eq!(day.night, 0.0);
        assert!(!day.is_night);

        // B240: a November mid-afternoon (sun 18 degrees, glow 0.34) is day:
        // nothing baked emissive, no dusk skin on the glass.
        let afternoon = light_for([1.0, 1.0, 1.0], 0.34, 15.0);
        assert_eq!(afternoon.bucket, Light::DAY_BUCKET);
        assert_eq!(afternoon.night, 0.0);

        // An hour before sunset: the dusk bucket, lit a little, not night-skinned.
        let dusk = light_for([1.0, 1.0, 1.0], 0.60, 16.0);
        assert_eq!(dusk.bucket, Light::SUNSET_BUCKET);
        assert!(!dusk.is_night, "dusk must not wear the night skin");
        assert!(dusk.night > 0.0 && dusk.night < 1.0, "dusk is part-way: {}", dusk.night);

        // After sunset: the night bucket.
        let night = light_for([1.0, 1.0, 1.0], 0.99, 18.0);
        assert_eq!(night.bucket, Light::NIGHT_BUCKET);
        assert!(night.is_night);
        assert_eq!(night.night, 1.0);
    }

    /// B104: the low sun lands on one wall. In the evening it is the west
    /// (screen-right) wall that warms and the other that goes cool blue; in the
    /// morning it is the mirror. That is the whole "west walls glow at sunset"
    /// of D96, and it has to be visible in the sprite's own pixels.
    #[test]
    fn the_low_sun_warms_the_wall_that_faces_it() {
        use crate::color::{surf, FACE_L, FACE_R};
        let wall = render::palette::rgb(0xc8, 0xc0, 0xb0);
        let warmth = |c: u32| {
            render::palette::r(c) as f32 - render::palette::b(c) as f32
        };
        // Sunset (the sun in the west, so the right-hand wall faces it), with
        // and without the wall light: only `sun_warm` differs.
        let on = light_for_at([1.0, 1.0, 1.0], 0.5, 18.0, 1.0, 1.0);
        let off = light_for_at([1.0, 1.0, 1.0], 0.5, 18.0, 1.0, 0.0);
        let lit = surf(wall, &on, FACE_R);
        let lit0 = surf(wall, &off, FACE_R);
        let shade = surf(wall, &on, FACE_L);
        let shade0 = surf(wall, &off, FACE_L);
        assert!(
            warmth(lit) > warmth(lit0) + 15.0,
            "the west wall must warm at sunset: {lit:#08x} vs {lit0:#08x}"
        );
        assert!(
            warmth(shade) < warmth(shade0),
            "the other wall must stay cool: {shade:#08x} vs {shade0:#08x}"
        );
        assert!(
            render::palette::b(shade) > render::palette::b(lit),
            "the shaded wall is the bluer one"
        );
        // Morning is the mirror image: the east (screen-left) wall.
        let on_m = light_for_at([1.0, 1.0, 1.0], 0.5, 7.0, -1.0, 1.0);
        let off_m = light_for_at([1.0, 1.0, 1.0], 0.5, 7.0, -1.0, 0.0);
        assert!(
            warmth(surf(wall, &on_m, FACE_L)) > warmth(surf(wall, &off_m, FACE_L)) + 15.0,
            "morning lights the east wall"
        );
        assert!(warmth(surf(wall, &on_m, FACE_R)) < warmth(surf(wall, &off_m, FACE_R)));
        // A night has no wall light whatever the caller says.
        let dark = light_for_at([0.3, 0.3, 0.5], 1.0, 23.0, 1.0, 1.0);
        let dark_flat = light_for_at([0.3, 0.3, 0.5], 1.0, 23.0, 1.0, 0.0);
        for face in [FACE_L, FACE_R] {
            assert_eq!(surf(wall, &dark, face), surf(wall, &dark_flat, face), "no wall light at night");
        }
    }

    /// B205: the glass flare and the "neither wall" case are part of the sprite
    /// key, so a flared bake never shares sprites with a plain one.
    #[test]
    fn wall_key_tells_flare_and_neither_wall_apart() {
        let base = light_for_at([1.0, 1.0, 1.0], 0.5, 18.0, 1.0, 1.0);
        let mut flared = base;
        flared.flare_side = 1.0;
        flared.flare = 1.0;
        let mut left = flared;
        left.flare_side = -1.0;
        let neither = light_for_at([1.0, 1.0, 1.0], 0.5, 18.0, 0.0, 1.0);
        let keys = [base.wall_key(), flared.wall_key(), left.wall_key(), neither.wall_key()];
        for i in 0..4 {
            for j in i + 1..4 {
                assert_ne!(keys[i], keys[j], "{keys:?}");
            }
        }
    }

    #[test]
    fn the_night_factor_never_goes_backwards() {
        let mut prev = -1.0;
        let mut glow = 0.0f32;
        while glow <= 1.0 {
            let l = light_for([1.0, 1.0, 1.0], glow, 21.0);
            assert!(l.night >= prev, "night went backwards at glow {glow}: {prev} -> {}", l.night);
            prev = l.night;
            glow += 0.02;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::city::Stage;
    use render::scene::Scene;

    fn lot(x: i32, y: i32, w: i32, h: i32, kind: ObjKind, storeys: u8, style: u8, seed: u32) -> CityObj {
        CityObj {
            x,
            y,
            w,
            h,
            level: 4,
            kind,
            storeys,
            style,
            stage: Stage::Finished,
            seed,
            front: 0,
            t: 0.0,
            kit: 0, wear: Default::default(),
            driveway: 0,
            arch: 0,
        }
    }

    /// Sprites baked ahead on a thread and taken in are those `attach_ruined` would have baked.
    #[test]
    fn a_light_baked_ahead_is_the_light_baked_at_once() {
        let mut objs: Vec<CityObj> = (0..24)
            .map(|i| lot(i * 3, 2 + (i % 4) * 3, 2, 2, ObjKind::House, 1 + (i % 3) as u8, (i % 4) as u8, 77 + i as u32 / 2))
            .collect();
        let (day, night) = (light_for([1.0, 1.0, 1.0], 0.0, 12.0), light_for([1.0, 1.0, 1.0], 1.0, 21.0));
        let (mut a, mut b) = (KitCache::new(), KitCache::new());
        a.attach(&mut objs, &day);
        b.attach(&mut objs, &day);
        let (_, wanted) = b.plan(&mut objs, &night, &[]);
        assert!(!wanted.is_empty());
        for s in std::thread::spawn(move || wanted.into_iter().map(Wanted::bake).collect::<Vec<_>>()).join().unwrap() {
            assert!(b.absorb(s));
        }
        let (at, wanted) = b.plan(&mut objs, &night, &[]);
        assert!(wanted.is_empty());
        a.attach(&mut objs, &night);
        assert_eq!(at, objs.iter().map(|o| Some(o.kit)).collect::<Vec<_>>());
        assert_eq!((a.sprite_count(), a.bytes()), (b.sprite_count(), b.bytes()));
        for (x, y) in a.sprites.iter().zip(&b.sprites) {
            assert_eq!((x.w, x.h, x.ox, x.oy, x.top, &x.surf, &x.lights), (y.w, y.h, y.ox, y.oy, y.top, &y.surf, &y.lights));
            assert!((0..x.w * x.h).all(|i| x.px[i] == y.px[i]));
            assert!(x.panes.iter().zip(&y.panes).all(|(p, q)| p.px == q.px) && x.panes.len() == y.panes.len());
        }
        // The day's sprites let go: their slots are used again, and nothing of them is found any more.
        let (n, held) = (b.sprite_count(), b.bytes());
        let old = b.of_other_lights(&night);
        b.let_go(&old);
        assert!(!old.is_empty() && b.bytes() < held);
        b.take_fresh();
        b.attach(&mut objs, &day);
        assert_eq!((b.sprite_count(), b.bytes()), (n, held));
        let mut slots: Vec<u16> = b.take_fresh().iter().map(|f| f.0 as u16).collect();
        let mut was = old.clone();
        slots.sort();
        was.sort();
        assert_eq!(slots, was);
    }

    /// A day-180-ish downtown: towers, offices, apartments, shops and houses,
    /// plus a park and two sites (which must keep the engine's stage art).
    fn city() -> Vec<CityObj> {
        let mut v = Vec::new();
        let mut seed = 1u32;
        // Laid out inside the visible diamond of the 1920x1080 test scene.
        for i in 0..7 {
            let x = 20 + i * 4;
            v.push(lot(x, 20, 3, 3, ObjKind::Tower, 14 + (i % 6) as u8, 3, seed));
            seed += 7;
            v.push(lot(x, 24, 2, 2, ObjKind::Office, 8 + (i % 4) as u8, 3, seed));
            seed += 5;
            v.push(lot(x, 27, 2, 2, ObjKind::Apartment, 5, 1, seed));
            seed += 3;
            v.push(lot(x, 30, 2, 2, ObjKind::Shop, 3, 0, seed));
            seed += 2;
            v.push(lot(x, 33, 2, 1, ObjKind::House, 2, 2, seed));
            seed += 1;
        }
        v.push(lot(22, 34, 2, 2, ObjKind::Park, 0, 0, 99));
        let mut site = lot(28, 34, 2, 2, ObjKind::House, 2, 2, 42);
        site.stage = Stage::Framing;
        v.push(site);
        let mut site2 = lot(34, 34, 3, 3, ObjKind::Tower, 12, 3, 43);
        site2.stage = Stage::Foundation;
        v.push(site2);
        v
    }

    /// B299: a planted pair of towers that *look* the same. Same family, body,
    /// massing, facade, material and crown; they differ only in the indices the
    /// draw never shows (paint, trim, roof tint) — exactly the ones the old rule
    /// compared, which is why it let these stand a few lots apart.
    fn twin_towers() -> (CityObj, CityObj) {
        let a = lot(30, 22, 2, 2, ObjKind::Tower, 20, 3, 0x5EED);
        let da = crate::genkit::design_of(&spec_for(&a).expect("tower spec")).expect("generated tower");
        for s in 1u32..60_000 {
            let mut b = a;
            b.seed = s;
            // A seed that lands on a hand-made signature tower has no design;
            // its art is the catalogue's, not the kit's.
            let Some(d) = crate::genkit::design_of(&spec_for(&b).expect("tower spec")) else {
                continue;
            };
            if d.visual() == da.visual() && d.key() != da.key() && d.paint != da.paint {
                return (a, b);
            }
        }
        panic!("no twin tower inside 60k seeds");
    }

    /// B299: the same skin may not stand again within the reach — the duplicate
    /// the old rule passed. The old rule compared the full key at touching
    /// distance only, and inside 3 lots it compared roof tint, paint and finish,
    /// so two towers that differ in a paint index they never draw passed as two
    /// buildings. The new rule rejects the second; beyond the reach it is allowed
    /// again, and a different district keeps its own count.
    #[test]
    fn b299_a_duplicate_skin_is_rejected_where_the_old_rule_passed_it() {
        let (a, b) = twin_towers();
        let ka = crate::genkit::key_of(&spec_for(&a).expect("tower")).expect("key");
        let kb = crate::genkit::key_of(&spec_for(&b).expect("tower")).expect("key");
        assert_eq!(ka.visual(), kb.visual(), "the planted pair must look the same");
        let old_look = |x: crate::genkit::DesignKey, y: crate::genkit::DesignKey| {
            (x.roof, x.roof_tint, x.finish, x.paint, x.facade, x.material)
                == (y.roof, y.roof_tint, y.finish, y.paint, y.facade, y.material)
        };
        assert!(!old_look(ka, kb), "the planted pair is the pair the old rule passed as two buildings");

        let empty = Placed::default();
        assert!(!empty.clash(36, 22, 2, 2, true, BuildingStyle::ModernGlass, kb));
        let mut placed = Placed::default();
        placed.insert(30, 22, 2, 2, true, BuildingStyle::ModernGlass, ka, false);
        assert!(
            placed.clash(36, 22, 2, 2, true, BuildingStyle::ModernGlass, kb),
            "the duplicate skin four tiles away must be rejected"
        );
        // Past the reach the skin may stand again (its district count is 1).
        assert!(!placed.clash(56, 22, 2, 2, true, BuildingStyle::ModernGlass, kb));
        // A different district has its own count (the reach still applies).
        assert!(!placed.clash(200, 22, 2, 2, true, BuildingStyle::HighEnd, kb));
        assert_eq!(placed.worn(BuildingStyle::ModernGlass, kb), 1);
    }

    /// B299: three lots in one district may wear one skin; the fourth may not,
    /// however far apart they stand.
    #[test]
    fn b299_a_skin_may_not_be_worn_more_than_the_cap_in_one_district() {
        let (a, _) = twin_towers();
        let k = crate::genkit::key_of(&spec_for(&a).expect("tower")).expect("key");
        let mut placed = Placed::default();
        for i in 0..3 {
            placed.insert(10 + i * 40, 10, 2, 2, true, BuildingStyle::ModernGlass, k, false);
        }
        assert_eq!(placed.worn(BuildingStyle::ModernGlass, k), REPEAT_CAP);
        assert!(
            placed.clash(0, 60, 2, 2, true, BuildingStyle::ModernGlass, k),
            "the fourth must move to another skin"
        );
        assert!(
            !placed.clash(0, 60, 2, 2, true, BuildingStyle::HighEnd, k),
            "another district may still wear it"
        );
    }

    /// B299: the rule is deterministic (the same city twice gives the same
    /// sprites), and on the fixture city no two lots inside the reach wear one
    /// skin, in any district.
    #[test]
    fn b299_no_skin_repeats_within_reach_and_the_rule_is_deterministic() {
        let mut objs = city();
        let light = crate::Light::day();
        let (mut a, mut b) = (KitCache::new(), KitCache::new());
        a.attach(&mut objs, &light);
        let first: Vec<u16> = objs.iter().map(|o| o.kit).collect();
        b.attach(&mut objs, &light);
        let second: Vec<u16> = objs.iter().map(|o| o.kit).collect();
        assert_eq!(first, second, "the same city twice must draw the same sprites");

        let skins: Vec<Option<crate::genkit::VisualKey>> = objs
            .iter()
            .map(|o| {
                o.kit
                    .checked_sub(1)
                    .and_then(|i| a.spec_of(i as usize))
                    .and_then(crate::genkit::design_of)
                    .map(|d| d.visual())
            })
            .collect();
        let mut bad = 0usize;
        for i in 0..objs.len() {
            for j in i + 1..objs.len() {
                let (p, q) = (&objs[i], &objs[j]);
                let gap_x = (p.x - (q.x + q.w)).max(q.x - (p.x + p.w));
                let gap_y = (p.y - (q.y + q.h)).max(q.y - (p.y + p.h));
                if gap_x <= REPEAT_REACH && gap_y <= REPEAT_REACH && skins[i].is_some() && skins[i] == skins[j] {
                    bad += 1;
                }
            }
        }
        assert_eq!(bad, 0, "{bad} pairs of lots inside the reach wear the same skin");
    }

    /// B317: a lot that gives up its hand-made tower is drawn as a generated
    /// tower **and its own spec says so**. The gate's stand-in check compares
    /// the lot's spec (`spec_for`) with the sprite's, and the names and the
    /// feed read the lot's spec; a district whose hand-made towers are all
    /// taken must therefore hand the lot a generated seed.
    #[test]
    fn b317_a_lot_that_gives_up_its_hand_made_tower_says_generated() {
        // Seeds that land on a hand-made tower: only a fourteenth of tower
        // seeds do (and a roof venue takes some of those), so find them first.
        let mut seeds = Vec::new();
        for s in 1..200_000u32 {
            let o = lot(10, 10, 2, 2, ObjKind::Tower, 18, 3, s);
            if spec_for(&o).and_then(|sp| sp.building_type).and_then(signature_id).is_some() {
                seeds.push(s);
                if seeds.len() == 2 {
                    break;
                }
            }
        }
        assert_eq!(seeds.len(), 2);
        let light = crate::Light::day();

        // The brief's case: every one of the 16 hand-made towers already stands
        // in the district, so the lot must leave the signature rule altogether.
        let mut full = Placed::default();
        for id in 0..16 {
            full.insert_sig(10 + id as i32 * 30, 10, 2, 2, BuildingStyle::ModernGlass, id);
        }
        let o = lot(400, 200, 2, 2, ObjKind::Tower, 18, 3, seeds[0]);
        let choice = KitCache::new().planned(&o, Some(&mut full)).expect("a finished tower has a spec");
        assert_eq!(choice.spec.resolved_type(), crate::BuildingType::TowerGenerated, "all 16 taken must give a generated tower");
        assert!(choice.spec.building_type.is_none());
        let s = choice.seed.expect("the lot must take a generated seed");
        assert_ne!(s, o.seed);
        let mut alt = o.clone();
        alt.seed = s;
        assert_eq!(spec_for(&alt).expect("a finished tower has a spec").resolved_type(), crate::BuildingType::TowerGenerated, "the lot's own spec must say generated");

        // In a city: two signature seeds in one district. The first keeps its
        // hand-made tower, the second is drawn generated and its spec agrees.
        let mut objs = vec![
            lot(10, 10, 2, 2, ObjKind::Tower, 18, 3, seeds[0]),
            lot(40, 10, 2, 2, ObjKind::Tower, 18, 3, seeds[1]),
        ];
        let before: Vec<u32> = objs.iter().map(|o| o.seed).collect();
        let mut cache = KitCache::new();
        cache.attach(&mut objs, &light);
        assert_ne!(objs[1].seed, before[1], "the second lot must take a generated seed");
        assert!(signature_id(cache.spec_of(objs[0].kit as usize - 1).unwrap().resolved_type()).is_some(), "the first keeps its hand-made tower");
        // Every lot's own spec and the sprite it wears agree (the gate's check).
        for (i, o) in objs.iter().enumerate() {
            let want = spec_for(o).expect("a finished tower has a spec");
            let got = cache.spec_of(o.kit.checked_sub(1).expect("drawn with a kit sprite") as usize).expect("its sprite");
            assert_eq!(
                (want.function, want.landmark_kind, want.resolved_type(), want.footprint),
                (got.function, got.landmark_kind, got.resolved_type(), got.footprint),
                "lot {i} wants {:?} but is drawn {:?}",
                want.resolved_type(),
                got.resolved_type()
            );
        }
        assert_eq!(want_generated(&objs[1]), crate::BuildingType::TowerGenerated);
    }

    /// The type a lot's own spec resolves to (the gate's `want`).
    fn want_generated(o: &CityObj) -> crate::BuildingType {
        spec_for(o).expect("a finished lot has a spec").resolved_type()
    }

    /// B299a: the hand-made towers (the catalogue's 16) follow the same repeat
    /// rule as the generated skins — one per district, never twice within the
    /// reach. Forty towers in two districts give several signature candidates;
    /// after the attach every one of them is free or was turned into a generated
    /// tower.
    #[test]
    fn b299a_a_hand_made_tower_is_never_duplicated_in_reach_or_district() {        // Seeds that land on a hand-made tower: only a fourteenth of tower
        // seeds do (and a roof venue takes some of those), so find them first.
        let mut seeds = Vec::new();
        for s in 1..200_000u32 {
            let o = lot(10, 10, 2, 2, ObjKind::Tower, 18, 3, s);
            if spec_for(&o).and_then(|sp| sp.building_type).and_then(signature_id).is_some() {
                seeds.push(s);
                if seeds.len() == 6 {
                    break;
                }
            }
        }
        assert_eq!(seeds.len(), 6);
        let mut objs = Vec::new();
        for (d, style) in [3u8, 4].iter().enumerate() {
            for i in 0..20 {
                let seed = if i < 3 { seeds[d * 3 + i] } else { 1000 + (d as u32) * 100 + i as u32 };
                objs.push(lot(10 + (i as i32 % 10) * 6, 10 + d as i32 * 60 + (i as i32 / 10) * 30, 2, 2, ObjKind::Tower, 18, *style, seed));
            }
        }
        // The fixture must have candidates to place, or the test proves nothing.
        let candidates: Vec<usize> = objs
            .iter()
            .enumerate()
            .filter(|(_, o)| spec_for(o).and_then(|s| s.building_type).and_then(signature_id).is_some())
            .map(|(i, _)| i)
            .collect();
        assert!(candidates.len() >= 5, "only {} signature candidates", candidates.len());

        let light = crate::Light::day();
        let mut cache = KitCache::new();
        cache.attach(&mut objs, &light);
        let sigs: Vec<(usize, usize)> = objs
            .iter()
            .enumerate()
            .filter_map(|(i, o)| {
                let spec = cache.spec_of(o.kit.checked_sub(1)? as usize)?;
                Some((i, signature_id(spec.building_type?)?))
            })
            .collect();
        assert!(!sigs.is_empty(), "a city of 60 towers kept no hand-made tower at all");
        // One per district.
        for style in [3u8, 4] {
            let n = sigs.iter().filter(|(i, _)| objs[*i].style == style).count();
            assert!(n <= 1, "district {style} wears {n} hand-made towers");
        }
        // Never twice within the reach, across districts too.
        for (a, (i, id)) in sigs.iter().enumerate() {
            for (j, idj) in sigs.iter().skip(a + 1) {
                let (p, q) = (&objs[*i], &objs[*j]);
                let gap_x = (p.x - (q.x + q.w)).max(q.x - (p.x + p.w));
                let gap_y = (p.y - (q.y + q.h)).max(q.y - (p.y + p.h));
                if gap_x <= REPEAT_REACH && gap_y <= REPEAT_REACH {
                    assert_ne!(id, idj, "the same hand-made tower twice within the reach");
                }
            }
        }
        // The rule is deterministic: the same city twice gives the same specs.
        let first: Vec<Option<crate::BuildingType>> =
            (0..objs.len()).map(|i| cache.spec_of(i).and_then(|s| s.building_type)).collect();
        let mut again = objs.clone();
        for o in &mut again {
            o.kit = 0;
        }
        let mut second = KitCache::new();
        second.attach(&mut again, &light);
        let twice: Vec<Option<crate::BuildingType>> =
            (0..again.len()).map(|i| second.spec_of(i).and_then(|s| s.building_type)).collect();
        assert_eq!(first, twice);
    }

    /// B299a: the brief's ceiling — no more than about a third of a district's
    /// tall lots wear the flat plant deck as their crown; the rest wear a roof
    /// garden, a lantern, a ring, a spire, a ziggurat or a water tank. A lot
    /// with a rooftop venue cannot change its crown (the venue is drawn on a
    /// flat deck), so the ceiling is met when the venues leave room for it.
    #[test]
    fn b299a_most_tall_lots_wear_a_crown_that_is_not_the_flat_deck() {
        let mut objs = Vec::new();
        let mut seed = 1u32;
        for i in 0..40 {
            objs.push(lot(10 + (i % 10) * 5, 10 + (i / 10) * 6, 2, 2, ObjKind::Tower, 12 + (i % 5) as u8, 3, seed));
            seed += 7;
            objs.push(lot(12 + (i % 10) * 5, 40 + (i / 10) * 6, 2, 2, ObjKind::Office, 8 + (i % 9) as u8, 4, seed));
            seed += 5;
        }
        let mut cache = KitCache::new();
        cache.attach(&mut objs, &crate::Light::day());
        let mut per: HashMap<u8, (usize, usize)> = HashMap::new();
        for o in &objs {
            let Some(spec) = o.kit.checked_sub(1).and_then(|i| cache.spec_of(i as usize)) else { continue };
            let Some(d) = crate::genkit::design_of(spec) else { continue };
            let tall = o.storeys >= 8 || matches!(o.kind, ObjKind::Tower);
            // Only a crown that is drawn: a tower's top, or a flat roof's kit.
            if !tall || !(d.family == crate::genkit::Family::Tower || d.roof == crate::genkit::RoofForm::Flat) {
                continue;
            }
            let e = per.entry(o.style).or_default();
            e.0 += 1;
            if d.top == crate::genkit::Top::FlatPlant {
                e.1 += 1;
            }
        }
        assert_eq!(per.len(), 2, "the fixture must have two districts");
        for (style, (n, flat)) in per {
            assert!(n >= 20, "district {style} has only {n} tall lots");
            assert!(
                flat * 100 <= TALL_FLAT_PCT as usize * n,
                "district {style} wears the flat deck on {flat} of {n} tall lots"
            );
        }
    }

    /// B299a: the ceiling holds in a district big enough to wear out every skin
    /// (the skin rule's fallback then hands back the least-worn key, which can be
    /// a flat deck — the crown step is what moves those lots off it).
    #[test]
    fn b299a_a_full_district_still_keeps_the_flat_deck_under_the_ceiling() {
        let mut objs = Vec::new();
        for i in 0..60 {
            objs.push(lot(10 + (i % 15) * 4, 10 + (i / 15) * 4, 2, 2, ObjKind::Tower, 12 + (i % 8) as u8, 3, 1 + i as u32 * 13));
            objs.push(lot(10 + (i % 15) * 4, 60 + (i / 15) * 4, 2, 2, ObjKind::Apartment, 9 + (i % 10) as u8, 3, 500 + i as u32 * 7));
        }
        let mut cache = KitCache::new();
        cache.attach(&mut objs, &crate::Light::day());
        let (mut n, mut flat) = (0usize, 0usize);
        for o in &objs {
            let Some(spec) = o.kit.checked_sub(1).and_then(|i| cache.spec_of(i as usize)) else { continue };
            let Some(d) = crate::genkit::design_of(spec) else { continue };
            if !(d.family == crate::genkit::Family::Tower || d.roof == crate::genkit::RoofForm::Flat) {
                continue;
            }
            n += 1;
            if d.top == crate::genkit::Top::FlatPlant {
                flat += 1;
            }
        }
        assert!(n >= 100, "the fixture draws only {n} crowns");
        assert!(flat * 100 <= TALL_FLAT_PCT as usize * n, "{flat} of {n} tall lots wear the flat deck");
    }

    /// B32b: the regression was a *mix* of art systems — most lots fell back to
    /// the engine's massing (whose flat cap floated above the kit buildings),
    /// while a few drew a kit sprite. Every finished building must get exactly
    /// one kit sprite, and nothing else may be drawn for it.
    ///
    /// B43c: every plot under construction draws the engine's site art.
    #[test]
    fn every_finished_lot_gets_exactly_one_sprite() {
        let mut objs = city();
        let mut cache = KitCache::new();
        let light = crate::Light::day();
        cache.attach(&mut objs, &light);
        assert_eq!(cache.reused, 0, "the cache overflowed for a normal city");
        let mut engine_art = 0usize;
        for o in &objs {
            if o.stage == Stage::Finished && o.kind != ObjKind::Park {
                assert!(o.kit != 0, "finished lot at {},{} got no kit sprite", o.x, o.y);
            } else {
                // B43c: every site, tall or short, is the engine's site art.
                assert_eq!(o.kit, 0, "a site or park must keep the engine's art");
                engine_art += 1;
            }
        }
        let sprites = cache.into_sprites();
        let with_sprite = objs.iter().filter(|o| o.kit != 0).count();

        let mut scene = Scene::new(render::SceneConfig {
            width: 1920,
            height: 1080,
            seed: 3,
            mode: render::SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        });
        scene.set_kit_sprites(sprites.clone());
        scene.set_city(objs);
        scene.flush_dirty();
        // One blit per lot with a sprite; the engine's own art only for the
        // park and the short site.
        assert_eq!(
            scene.stats.kit_draws, with_sprite,
            "expected {with_sprite} kit blits, got {}",
            scene.stats.kit_draws
        );
        assert_eq!(
            scene.stats.engine_draws, engine_art,
            "engine art must only draw the park and short sites, got {}",
            scene.stats.engine_draws
        );
    }

    /// No sprite may carry a detached roof. The catalogue's H32 rule was a
    /// column scan; B73c's parts (an eave, a chimney, a porch roof, a civic
    /// spire) make a column scan ambiguous, so the rule is stated as what it
    /// means: everything a building draws above the ground is one connected
    /// piece (8-connected, so an eave that touches its wall on the diagonal is
    /// still attached), and no more than a few stray pixels are loose.
    #[test]
    fn no_sprite_has_a_floating_roof() {
        let objs = city();
        let light = crate::Light::day();
        let mut specs: Vec<BuildingSpec> = Vec::new();
        for o in &objs {
            if let Some(sp) = spec_for(o) {
                if specs.iter().any(|x| x == &sp) {
                    continue;
                }
                specs.push(sp);
            }
        }
        assert!(specs.len() > 10, "the fixture must cover every family");
        for (i, spec) in specs.iter().enumerate() {
            let mut s = crate::Sprite::new(1, 1);
            crate::draw(spec, &light, &mut s);
            let (w, h) = (s.w, s.h);
            // The building itself: above the lot's ground plot (depth 0).
            let on = |x: usize, y: usize| s.px[y * w + x] != 0 && s.depth[y * w + x] > 0;
            let mut seen = vec![false; w * h];
            let mut components: Vec<(usize, Vec<(usize, usize)>)> = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    if seen[y * w + x] || !on(x, y) {
                        continue;
                    }
                    let mut stack = vec![(x, y)];
                    seen[y * w + x] = true;
                    let mut px = Vec::new();
                    while let Some((cx, cy)) = stack.pop() {
                        px.push((cx, cy));
                        for dy in -1i32..=1 {
                            for dx in -1i32..=1 {
                                let (nx, ny) = (cx as i32 + dx, cy as i32 + dy);
                                if nx < 0 || ny < 0 || nx as usize >= w || ny as usize >= h {
                                    continue;
                                }
                                let (nx, ny) = (nx as usize, ny as usize);
                                if !seen[ny * w + nx] && on(nx, ny) {
                                    seen[ny * w + nx] = true;
                                    stack.push((nx, ny));
                                }
                            }
                        }
                    }
                    components.push((px.len(), px));
                }
            }
            components.sort_by(|a, b| b.0.cmp(&a.0));
            let total: usize = components.iter().map(|(n, _)| n).sum();
            // A separate piece is allowed only if it stands on the ground in
            // its own right (a detached garage or a garden outbuilding); a part
            // that hangs in the air attached to nothing is a detached roof.
            let floating: Vec<(usize, (usize, usize))> = components
                .iter()
                .skip(1)
                .filter(|(n, px)| *n >= 8 && !px.iter().any(|&(x, y)| s.depth[y * w + x] <= 8))
                .map(|(n, px)| (*n, px[0]))
                .collect();
            assert!(
                floating.is_empty(),
                "spec {i}: {total} drawn px, floating parts {floating:?} ({spec:?})"
            );
            assert!(total > 200, "spec {i} drew only {total} px ({spec:?})");
        }
    }

    /// The sprite's anchor must be the footprint's tile origin: a building's
    /// lowest drawn pixel has to sit at or above the anchor row, and the anchor
    /// column has to fall inside the drawn footprint.
    #[test]
    fn sprite_anchor_is_the_lot_origin() {
        let mut objs = city();
        let mut cache = KitCache::new();
        cache.attach(&mut objs, &crate::Light::day());
        let footprints: Vec<(u8, u8)> = (0..cache.sprites.len()).map(|i| cache.footprint_of(i)).collect();
        let sprites = cache.into_sprites();
        for (i, s) in sprites.iter().enumerate() {
            let (fw, fh) = footprints[i];
            assert!((0..s.w as i32).contains(&s.ox), "sprite {i}: ox {} outside 0..{}", s.ox, s.w);
            assert!((0..=s.h as i32).contains(&s.oy), "sprite {i}: oy {} outside 0..{}", s.oy, s.h);
            // The anchor is the footprint's near (north) corner, so the drawn
            // ground diamond reaches at most (fw + fh) * 16 px below it — and
            // nothing at all above it.
            let bottom = (0..s.h).rev().find(|y| (0..s.w).any(|x| s.px[y * s.w + x] != 0));
            if let Some(b) = bottom {
                let limit = (fw as i32 + fh as i32) * 16 + 6;
                assert!(
                    b as i32 <= s.oy + limit,
                    "sprite {i}: draws {} px below its anchor (limit {limit})",
                    b as i32 - s.oy
                );
            }
        }
    }

    /// B299b: the brief's second ceiling — a district's tall lots are no longer
    /// a wall of blue glass. At most about 45 % wear a glass or metal curtain
    /// wall; the rest build in stone, brick, precast concrete, terracotta, dark
    /// bronze or white panel, and more than one of them actually turns up.
    #[test]
    fn b299b_a_district_builds_most_of_its_towers_in_a_solid_wall() {
        let mut objs = Vec::new();
        for i in 0..80 {
            let kind = if i % 3 == 0 { ObjKind::Office } else { ObjKind::Tower };
            objs.push(lot(10 + (i % 16) * 4, 10 + (i / 16) * 5, 2, 2, kind, 10 + (i % 15) as u8, 3, 900 + i as u32 * 17));
        }
        let mut cache = KitCache::new();
        cache.attach(&mut objs, &crate::Light::day());
        let mut tall = 0usize;
        let mut glass = 0usize;
        let mut solid_mats = std::collections::HashSet::new();
        for o in &objs {
            let Some(spec) = o.kit.checked_sub(1).and_then(|i| cache.spec_of(i as usize)) else { continue };
            let Some(d) = crate::genkit::design_of(spec) else { continue };
            if !(o.storeys >= 8 || matches!(o.kind, ObjKind::Tower)) {
                continue;
            }
            tall += 1;
            if crate::genkit::wall_glassy(&d.key()) {
                glass += 1;
            } else {
                solid_mats.insert(format!("{:?}", d.material));
            }
        }
        assert!(tall >= 60, "the fixture draws only {tall} tall lots");
        // The gate refuses a curtain wall once the district is at the ceiling;
        // the lot that crosses it can leave the count a fraction over, so allow
        // one lot (45.5 % at worst), never half the district.
        assert!(
            glass * 100 <= TALL_GLASS_PCT as usize * tall + 100,
            "{glass} of {tall} tall lots are a glass or metal curtain wall"
        );
        assert!(solid_mats.len() >= 3, "the solid walls are only {solid_mats:?}");
    }
}





#[cfg(test)]
mod landmark_tests {
    use super::*;
    use render::city::{LandmarkKind as R, ObjKind, Stage};

    fn lot(kind: ObjKind, w: i32, h: i32, storeys: u8) -> CityObj {
        CityObj {
            x: 20,
            y: 20,
            w,
            h,
            level: 4,
            kind,
            storeys,
            style: 0,
            stage: Stage::Finished,
            seed: 7,
            front: 0,
            t: 0.0,
            kit: 0, wear: Default::default(),
            driveway: 0,
            arch: 0,
        }
    }

    /// B35: every landmark must produce a spec and a sprite with pixels in it.
    #[test]
    fn every_landmark_draws() {
        let kinds = [
            (R::Cathedral, 3, 4, 4),
            (R::Station, 5, 3, 2),
            (R::School, 4, 3, 3),
            (R::Library, 3, 3, 3),
            (R::FireStation, 3, 3, 2),
            (R::Hospital, 5, 4, 6),
            (R::Museum, 4, 3, 3),
            (R::Stadium, 6, 5, 4),
            (R::SignatureTower, 3, 3, 22),
            (R::Lighthouse, 2, 2, 3),
            (R::Port, 5, 4, 1),
            (R::FerrisWheel, 3, 3, 4),
        ];
        let mut cache = KitCache::new();
        for (k, w, h, st) in kinds {
            let o = lot(ObjKind::Landmark(k), w, h, st);
            let spec = spec_for(&o).unwrap_or_else(|| panic!("{k:?}: no spec"));
            let mut s = crate::Sprite::new(1, 1);
            crate::draw(&spec, &crate::Light::day(), &mut s);
            let set = s.px.iter().filter(|c| **c != 0).count();
            assert!(set > 40, "{k:?}: sprite has only {set} pixels ({}x{})", s.w, s.h);
            let _ = cache.index_for(&o, &crate::Light::day());
        }
        assert_eq!(cache.sprite_count(), 12, "one sprite per landmark");
        // The plaza is engine art, not a kit building.
        assert!(spec_for(&lot(ObjKind::Landmark(R::Plaza), 5, 5, 0)).is_none());
    }
}

#[cfg(test)]
mod plaza_scene_test {
    use super::*;
    use render::city::{LandmarkKind as R, ObjKind, Stage};

    #[test]
    fn the_plaza_reaches_the_frame() {
        let mut scene = render::Scene::new(render::SceneConfig {
            width: 1920,
            height: 1080,
            seed: 3,
            mode: render::SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        });
        let cx = scene.viewport.w / 2;
        let cy = scene.viewport.h / 2;
        let objs = vec![CityObj {
            x: cx - 2,
            y: cy - 2,
            w: 5,
            h: 5,
            level: scene.map.at(cx, cy).max_level(),
            kind: ObjKind::Landmark(R::Plaza),
            storeys: 0,
            style: 0,
            stage: Stage::Finished,
            seed: 7,
            front: 0,
            t: 0.0,
            kit: 0, wear: Default::default(),
            driveway: 0,
            arch: 0,
        }];
        let mut before = render::Framebuffer::new(1920, 1080);
        scene.composite(&mut before);
        scene.set_city(objs);
        let mut after = render::Framebuffer::new(1920, 1080);
        scene.composite(&mut after);
        let diff = before.px().iter().zip(after.px()).filter(|(a, b)| a != b).count();
        assert!(diff > 2000, "the plaza changed only {diff} pixels");
    }
}

#[cfg(test)]
mod scene_landmark_test {
    use super::*;
    use render::city::{LandmarkKind as R, ObjKind, Stage};

    #[test]
    fn a_landmark_reaches_the_frame() {
        let mut scene = render::Scene::new(render::SceneConfig {
            width: 1920,
            height: 1080,
            seed: 3,
            mode: render::SceneMode::Sim,
            cars: 0,
            peds: 0,
            buildings: 0,
            rain: false,
        });
        let mut before = render::Framebuffer::new(1920, 1080);
        scene.composite(&mut before);
        let cx = scene.viewport.w / 2;
        let cy = scene.viewport.h / 2;
        let mut objs = vec![CityObj {
            x: cx - 2,
            y: cy - 2,
            w: 4,
            h: 3,
            level: scene.map.at(cx, cy).max_level(),
            kind: ObjKind::Landmark(R::School),
            storeys: 3,
            style: 0,
            stage: Stage::Finished,
            seed: 7,
            front: 0,
            t: 0.0,
            kit: 0, wear: Default::default(),
            driveway: 0,
            arch: 0,
        }];
        let mut cache = KitCache::new();
        cache.attach(&mut objs, &crate::Light::day());
        assert_ne!(objs[0].kit, 0, "no sprite index");
        assert_eq!(scene.stats.engine_draws, 0, "engine drew nothing before the city");
        scene.set_city_with_sprites(cache.into_sprites(), objs);
        let mut after = render::Framebuffer::new(1920, 1080);
        scene.composite(&mut after);
        let diff = before.px().iter().zip(after.px()).filter(|(a, b)| a != b).count();
        assert!(diff > 400, "the landmark changed only {diff} pixels");
    }
}

#[cfg(test)]
mod dump_cross {
    #[test]
    fn dump_crossbraced() {
        use crate::types::*;
        let spec = BuildingSpec {
            roof_venue: 0,
            arch: 0,
            building_type: Some(BuildingType::TowerCrossBraced),
            function: BuildingFunction::Tower,
            landmark_kind: None,
            style: BuildingStyle::ModernGlass,
            footprint: (3, 3),
            storeys: 14,
            era: Era::City,
            stage: ConstructionStage::Finished,
            age: 0.0,
            seed: 0x9E37_79B9,
            variant: 1,
            biome: crate::style::BiomeStyle::Temperate,
            front: 1,
            driveway: 0,
        };
        let mut sp = crate::Sprite::new(1, 1);
        crate::draw(&spec, &crate::light_for([1.0,1.0,1.0], 1.0, 21.0), &mut sp);
        let mut v: Vec<(u32, usize)> = Vec::new();
        for c in sp.px.iter().filter(|c| **c != 0) {
            if let Some(x) = v.iter_mut().find(|(k, _)| k == c) { x.1 += 1; } else { v.push((*c, 1)); }
        }
        v.sort_by_key(|(c, _)| {
            let l = ((c >> 16) & 0xFF) + ((c >> 8) & 0xFF) + (c & 0xFF);
            std::cmp::Reverse(l)
        });
        for (c, n) in v.iter().take(10) {
            eprintln!("#{:06x} x{}", c & 0xFFFFFF, n);
        }
    }

    /// B105 item 7 (D102): "several adjacent towers share identical diagonal
    /// criss-cross lattice textures". The bracing on the mega towers and the
    /// diagrid on the generated towers both come in three patterns, chosen from
    /// the building's own seed: two towers of one type and one variant, given
    /// different seeds, must not come out as the same picture.
    #[test]
    fn a_towers_lattice_varies_with_its_own_seed() {
        use crate::{BuildingType, Light};
        let light: Light = crate::light_for([1.0, 1.0, 1.0], 0.0, 12.25);
        for t in [BuildingType::TowerCrossBraced, BuildingType::TowerDiagridHex] {
            let mut distinct: Vec<Vec<u32>> = Vec::new();
            for seed in 0u64..9 {
                let spec = t.default_spec(seed, 0);
                let mut sp = crate::Sprite::new(1, 1);
                crate::draw(&spec, &light, &mut sp);
                if !distinct.iter().any(|d| *d == sp.px) {
                    distinct.push(sp.px.clone());
                }
            }
            assert!(
                distinct.len() >= 3,
                "{t:?}: nine seeds drew only {} distinct tower{}",
                distinct.len(),
                if distinct.len() == 1 { "" } else { "s" }
            );
        }
    }

}
