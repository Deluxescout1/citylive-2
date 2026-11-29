//! B251 stage 3: the glue between the sim's wildfires and the renderer.

/// The renderer's picture of the wildfire at the sim's real clock, or `None`.
pub fn fx(s: &sim::Sim) -> Option<render::wildfire::Fx> {
    let v = s.wildfire_view(s.smooth_ending_time())?;
    Some(render::wildfire::Fx {
        tiles: v
            .tiles
            .iter()
            .map(|t| render::wildfire::Tile { x: t.x, y: t.y, heat: t.heat, crown: t.crown, fuel: t.fuel })
            .collect(),
        units: v
            .units
            .iter()
            .map(|u| render::wildfire::Unit {
                kind: u.kind,
                x: u.x,
                y: u.y,
                dir: u.dir,
                alt: u.alt,
                working: u.working,
                target: u.target,
                idx: u.idx,
            })
            .collect(),
        lots: v.lots.clone(),
        drops: v.drops.clone(),
        wind: v.wind,
        seed: v.seed,
    })
}

/// Tell the scene what is burning this frame. Returns true when the frame
/// must be composited (a fire animates every frame).
pub fn sync(scene: &mut render::Scene, s: &sim::Sim) -> bool {
    let f = fx(s);
    if f.is_none() && !scene.wildfire_on() {
        return false;
    }
    scene.set_wildfire(f)
}
