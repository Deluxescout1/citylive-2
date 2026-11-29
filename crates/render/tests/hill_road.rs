//! B109c item 1: a Road/Paved tile on a steep ramp is painted as road at the
//! real scale (24 px per level), not as the grass or rock round it.
//!
//! Its own file (own process): it switches the world scale to Real, which the
//! unit tests (pinned to the old tile) must not see.

use map::{Kind, TileMap};
use render::framebuffer::TAG_BUILT;
use render::{palette, Scene, SceneConfig, SceneMode};

const W: usize = 1600;
const H: usize = 800;
const SKY: f32 = 0.20;

fn scene(m: TileMap, seed: u64) -> Scene {
    let cfg = SceneConfig { width: W, height: H, seed, mode: SceneMode::Sim, cars: 0, peds: 0, buildings: 0, rain: false };
    let mut s = Scene::from_map_with_sky(m, cfg, SKY);
    s.set_light([1.0, 1.0, 1.0], 0.0);
    let sky = render::Framebuffer::new(W, s.sky_height());
    s.set_sky(sky);
    s
}

/// A road that climbs through rock: flat paved tiles stepping down a level every
/// two tiles, high end at the back (as the sim cuts a hill road), rock on both sides two levels higher.
fn hill(kind_side: Kind) -> (TileMap, Vec<(i32, i32, u8)>) {
    let vp = map::world_for_viewport(W as i32, (H as f32 * (1.0 - SKY)) as i32);
    let mut m = map::generate_with(5, vp.w, vp.h, Some(map::Biome::Temperate)).expect("map");
    for y in 0..m.h {
        for x in 0..m.w {
            m.with_tile_mut(x, y, |t| {
                t.kind = Kind::Grass;
                t.corner = [7; 4];
                t.prop = map::Prop::None;
                t.aux = 0;
            });
        }
    }
    // Middle of the map, away from the edges.
    let (cx, cy) = (m.w / 2, m.h / 2);
    // A massif a dozen tiles from the road's low end: the draw map pulls the
    // ground round a landform down to its foot (`landform::flatten`); the road
    // is still where the sim put it.
    m.landforms.push(map::massif::Massif { cx: (cx - 7 - 12) as f32 + 0.5, cy: cy as f32 + 0.5, radius: 5.0, base: 4.0, peak: 10.0, seed: 3 });
    let mut road = Vec::new();
    for i in 0..14 {
        let x = cx - 7 + i;
        let level = 16 - (i / 2) as u8; // the road comes down toward the viewer
        let level = level.min(map::MAX_LEVEL);
        for dy in [-1, 1] {
            m.with_tile_mut(x, cy + dy, |t| {
                t.kind = kind_side;
                t.corner = [level.min(map::MAX_LEVEL); 4];
            });
        }
        m.with_tile_mut(x, cy, |t| {
            t.kind = Kind::Paved;
            t.corner = [level; 4];
        });
        road.push((x, cy, level));
    }
    (m, road)
}

#[test]
fn a_road_on_a_steep_ramp_is_painted_as_road() {
    render::worldscale::set(render::worldscale::WorldScale::Zoom);
    for side in [Kind::Rock, Kind::Scree, Kind::Grass] {
        let (m, road) = hill(side);
        let s = scene(m, 5);
        let layer = s.static_layer();
        let mut bad = Vec::new();
        for &(x, y, level) in &road {
            // The tile's centre, at its own surface.
            let (sx, sy) = s.cam.project(x as f32 + 0.5, y as f32 + 0.5, level as i32 * map::iso_consts::height_unit());
            let (px, py) = (sx as usize, sy as usize);
            if px >= W || py >= H || py < s.sky_height() + 40 {
                continue;
            }
            let p = layer.px()[py * W + px];
            if palette::alpha(p) != TAG_BUILT {
                bad.push((x, y, level, sx as i32, sy as i32, palette::alpha(p)));
            }
        }
        assert!(bad.is_empty(), "side {side:?}: road tiles not painted as road: {bad:?}");
    }
}
