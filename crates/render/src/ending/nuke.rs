//! B246 (D201): the nuclear ending, drawn. Cinematic, never graphic.
//!
//! * **warning**: the roads out of town fill with cars, and an army convoy
//!   comes in the other way (the sim lays the road, `aux[3..7]`);
//! * **spectacle**: one white flash that fades (one, never a strobe), a
//!   fireball that climbs into a mushroom cloud (stem, cap lit from inside, a
//!   condensation ring), a shockwave ring of dust running out over the map,
//!   cars burnt where they stood and then turned over as it passes;
//! * **aftermath**: the cloud spreads into the pall, ash falls like grey snow,
//!   the sun is a dull red coin. Nobody is drawn: the sim empties the streets.
//!
//! The sky's wash (white, orange, ash) is baked with the sky band; everything
//! here that moves is damage-limited (`damage`).

use super::*;
use crate::framebuffer::Sprite;
use crate::traffic::{self, Style};

/// Seconds since the flash (0 before it), on the ending's smooth clock.
fn since(fx: &Fx) -> f32 {
    match fx.phase {
        phase::SPECTACLE => fx.secs,
        phase::AFTERMATH => fx.aux[7].max(1.0) + fx.secs,
        phase::MORPH => 1e6,
        _ => 0.0,
    }
}

/// The city's radius and the shockwave's reach, in tiles.
fn radii(fx: &Fx) -> (f32, f32) {
    (fx.aux[1].max(6.0), fx.aux[2].max(10.0))
}

// ---------------------------------------------------------------------------
// The sky: white, then orange, then ash grey, and a red-brown sun
// ---------------------------------------------------------------------------

pub(super) fn draw_sky(dst: &mut Framebuffer, c: &Ctx) {
    let fx = c.fx;
    if fx.u < 1.0 {
        return;
    }
    let s = since(fx);
    // The ash pall: nearly the whole band, a little lighter at the top.
    let ash = 0.78 * ramp(s, 8.0, 140.0) * (1.0 - 0.5 * ramp(fx.u, 2.55, 3.5));
    // A low orange glow that lingers along the horizon under the pall.
    let orange = 0.62 * ramp(s, 0.5, 10.0) * (1.0 - 0.75 * ramp(s, 40.0, 300.0)) * (1.0 - ramp(fx.u, 2.2, 2.6));
    let white = 0.85 * (1.0 - ramp(s, 0.0, 16.0));
    flat_wash(dst, c, (0x7e, 0x76, 0x6e), ash);
    sky_wash(dst, c, (0xff, 0x8c, 0x3c), orange);
    sky_wash(dst, c, (0xff, 0xf6, 0xe8), white);
    // The sun through the ash: a dull red coin with no glare (daytime only).
    let k = ramp(s, 200.0, 900.0) * (1.0 - ramp(fx.u, 2.85, 3.4));
    if k > 0.02 && c.glow < 0.6 {
        let (cx, cy) = fx.sun_px.unwrap_or((c.w as f32 * 0.64, c.sky_h as f32 * 0.36));
        glow(dst, cx, cy, 110.0, 110.0, (190.0, 70.0, 36.0), 0.8 * k);
        ellipse(dst, cx, cy, 26.0, 26.0, col(0x8e, 0x34, 0x20), k, false);
        ellipse(dst, cx - 2.0, cy - 2.0, 20.0, 20.0, col(0xb4, 0x4e, 0x2c), k, false);
    }
}

/// The sky band blended toward `tone` almost evenly (a pall, not a haze).
fn flat_wash(dst: &mut Framebuffer, c: &Ctx, tone: (u8, u8, u8), k: f32) {
    if k <= 0.01 {
        return;
    }
    let clip = dst.clip();
    let target = col(tone.0, tone.1, tone.2);
    for y in clip.y0.max(0)..clip.y1.min(c.sky_h) {
        let cov = (k * (0.82 + 0.18 * (y as f32 / c.sky_h as f32))).clamp(0.0, 1.0);
        for x in clip.x0..clip.x1 {
            let i = dst.index(x, y);
            let p = dst.at(i);
            dst.set_at(i, palette::blend(p, target, cov));
        }
    }
}

// ---------------------------------------------------------------------------
// The world layer
// ---------------------------------------------------------------------------

pub(super) fn draw_world(dst: &mut Framebuffer, c: &Ctx) {
    let fx = c.fx;
    if fx.u < 1.0 {
        roads_out(dst, c);
        return;
    }
    let s = since(fx);
    let site = ground_screen(c, fx.site.0, fx.site.1);
    if !off("wrecks") {
        wrecks(dst, c, s);
    }
    shockwave(dst, c, site, s);
    if !off("cloud") {
        cloud(dst, c, site, s);
    }
    for (x, y, v) in if off("flakes") { Vec::new() } else { flakes(c) } {
        let g = (v * 150.0 + 70.0) as u8;
        let colr = tinted_floor(col(g, g.saturating_sub(4), g.saturating_sub(8)), c.tint, 0.5);
        dst.put_blended(x, y, colr, 0.9);
        dst.put_blended(x + 1, y, colr, 0.7);
        dst.put_blended(x, y + 1, colr, 0.45);
    }
    let f = flash(s);
    if f > 0.004 {
        let clip = dst.clip();
        dst.fill_blended(clip.x0, clip.y0, clip.width(), clip.height(), col(0xff, 0xfc, 0xf4), f);
    }
}

/// The flash: up in under half a second, then one long smooth fade (about
/// seven seconds). Monotonic after the peak: no flicker, no second pulse.
pub(super) fn flash(s: f32) -> f32 {
    if s <= 0.0 {
        return 0.0;
    }
    if s < 0.35 {
        return 0.97 * (s / 0.35);
    }
    0.97 * (1.0 - ramp(s, 0.35, 7.5)).powf(1.6)
}

// --- the warning's roads ------------------------------------------------------

/// The road out (town end, far end), its length and direction, if there is one.
fn road(fx: &Fx) -> Option<((f32, f32), f32, (f32, f32))> {
    let a = (fx.aux[3], fx.aux[4]);
    let b = (fx.aux[5], fx.aux[6]);
    let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    if l < 4.0 {
        return None;
    }
    Some((a, l, ((b.0 - a.0) / l, (b.1 - a.1) / l)))
}

/// What drives on the road out this frame: `(x, y, dir, military, variant)`.
fn road_traffic(c: &Ctx) -> Vec<(f32, f32, (f32, f32), bool, u8)> {
    let fx = c.fx;
    let mut out = Vec::new();
    let Some((a, l, d)) = road(fx) else { return out };
    let perp = (-d.1, d.0);
    // Cars leaving: a steady queue on the outbound side, heaviest late on.
    let leave = ramp(fx.u, 0.45, 0.62) * (1.0 - ramp(fx.u, 0.94, 0.995));
    let n = (l / 1.5 * leave) as i32;
    for i in 0..n {
        let s = (c.t * 1.2 + i as f32 * 1.5 + hash(fx.seed, i, 61) * 0.4).rem_euclid(l);
        let (x, y) = (a.0 + d.0 * s + perp.0 * 0.24, a.1 + d.1 * s + perp.1 * 0.24);
        out.push((x, y, d, false, (hash(fx.seed, i, 62) * 7.0) as u8));
    }
    // The convoy coming in: six trucks nose to tail, passing every so often.
    if (0.72..0.9).contains(&fx.u) {
        let cycle = l + 16.0;
        let lead = l + 2.0 - (c.t * 0.9).rem_euclid(cycle);
        for j in 0..6 {
            let s = lead + j as f32 * 1.9;
            if s < 0.0 || s > l {
                continue;
            }
            let (x, y) = (a.0 + d.0 * s - perp.0 * 0.24, a.1 + d.1 * s - perp.1 * 0.24);
            out.push((x, y, (-d.0, -d.1), true, 0));
        }
    }
    out
}

thread_local! {
    static SPRITES: std::cell::RefCell<std::collections::HashMap<(u8, u8, u8, u8), std::rc::Rc<Sprite>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// A vehicle sprite at the traffic's own size, recoloured: `look` 0 as it is,
/// 1 army olive, 2 scorched upright, 3 scorched and on its roof.
fn vehicle(style: Style, dir: usize, variant: u8, look: u8) -> std::rc::Rc<Sprite> {
    let key = (style.to_u8(), dir as u8, variant, look);
    SPRITES.with(|m| {
        if let Some(s) = m.borrow().get(&key) {
            return s.clone();
        }
        let base = traffic::shrink(&traffic::style_sprite(style, dir, variant), traffic::VEHICLE_SCALE * traffic::car_scale_factor());
        let mut o = Sprite::new(base.w, base.h);
        o.set_anchor(base.ax, base.ay);
        for y in 0..base.h {
            for x in 0..base.w {
                let c = base.px[y * base.w + x];
                if c == crate::palette::TRANSPARENT {
                    continue;
                }
                let (r, g, b) = (palette::r(c) as f32, palette::g(c) as f32, palette::b(c) as f32);
                let l = (0.3 * r + 0.59 * g + 0.11 * b) / 255.0;
                let glass = b > r + 12.0 && l < 0.6;
                let out = match look {
                    1 if !glass && l > 0.16 => {
                        let k = 0.55 + 0.75 * l;
                        col((0x5c as f32 * k) as u8, (0x66 as f32 * k) as u8, (0x3c as f32 * k) as u8)
                    }
                    2 | 3 => {
                        let k = if look == 3 { 0.62 } else { 0.4 };
                        let t = if glass { col(0x16, 0x14, 0x12) } else { col(0x3a, 0x2e, 0x26) };
                        palette::mix(palette::rgb(r as u8, g as u8, b as u8), t, if glass { 0.9 } else { k })
                    }
                    _ => c,
                };
                let (ox, oy) = if look == 3 { (x, base.h - 1 - y) } else { (x, y) };
                o.px[oy * base.w + ox] = palette::with_alpha(out, 0xFF);
            }
        }
        let rc = std::rc::Rc::new(o);
        m.borrow_mut().insert(key, rc.clone());
        rc
    })
}

fn blit_vehicle(dst: &mut Framebuffer, c: &Ctx, x: f32, y: f32, s: &Sprite, flipped: bool) -> Rect {
    let z = c.map.ground_px(x, y);
    let (sx, sy) = c.cam.project(x, y, z);
    let key = crate::actors::actor_key(x.floor() as i32, y.floor() as i32);
    let px = sx as i32 - s.ax;
    // On its roof the sprite's top is now its bottom: it lies on the road.
    let py = if flipped { sy as i32 - s.h as i32 + 2 } else { sy as i32 - s.ay };
    dst.blit_sprite_depth(s, px, py, key, c.depth);
    Rect::new(px - 1, py - 1, px + s.w as i32 + 1, py + s.h as i32 + 1)
}

fn vehicle_box(c: &Ctx, x: f32, y: f32, s: &Sprite, flipped: bool) -> Rect {
    let z = c.map.ground_px(x, y);
    let (sx, sy) = c.cam.project(x, y, z);
    let px = sx as i32 - s.ax;
    let py = if flipped { sy as i32 - s.h as i32 + 2 } else { sy as i32 - s.ay };
    Rect::new(px - 1, py - 1, px + s.w as i32 + 1, py + s.h as i32 + 1)
}

const CARS: [Style; 7] = [Style::Saloon, Style::Hatchback, Style::Estate, Style::Suv, Style::Minivan, Style::CityCar, Style::DeliveryVan];

fn road_sprite(d: (f32, f32), military: bool, v: u8) -> std::rc::Rc<Sprite> {
    let dir = traffic::dir_index(d);
    if military {
        vehicle(Style::BoxTruck, dir, 0, 1)
    } else {
        vehicle(CARS[v as usize % CARS.len()], dir, v, 0)
    }
}

fn roads_out(dst: &mut Framebuffer, c: &Ctx) {
    for (x, y, d, mil, v) in road_traffic(c) {
        let s = road_sprite(d, mil, v);
        blit_vehicle(dst, c, x, y, &s, false);
    }
}

// --- the wrecks -----------------------------------------------------------------

/// Where the cars stood when the flash came: one on about one street tile in
/// ten inside the reach of the damage, `(x, y, style, dir, variant, hit secs)`.
/// A pure function of the plan and the map, cached.
fn wreck_list(c: &Ctx) -> std::rc::Rc<Vec<(f32, f32, u8, u8, u8, f32)>> {
    thread_local! {
        static LIST: std::cell::RefCell<Option<(u64, std::rc::Rc<Vec<(f32, f32, u8, u8, u8, f32)>>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let fx = c.fx;
    let (rad, rmax) = radii(fx);
    let key = fx.seed
        ^ (fx.site.0.to_bits() as u64) << 7
        ^ (fx.site.1.to_bits() as u64) << 29
        ^ (rad.to_bits() as u64) << 3
        ^ ((c.map.w as u64) << 48)
        ^ ((c.map.h as u64) << 56);
    LIST.with(|cell| {
        if let Some((k, v)) = cell.borrow().as_ref() {
            if *k == key {
                return v.clone();
            }
        }
        let mut v = Vec::new();
        let reach = (rad * 1.2).min(rmax);
        let (x0, x1) = (((fx.site.0 - reach) as i32).max(0), ((fx.site.0 + reach) as i32 + 1).min(c.map.w));
        let (y0, y1) = (((fx.site.1 - reach) as i32).max(0), ((fx.site.1 + reach) as i32 + 1).min(c.map.h));
        for y in y0..y1 {
            for x in x0..x1 {
                let t = c.map.at(x, y);
                if !t.kind.is_lane() {
                    continue;
                }
                let d = ((x as f32 + 0.5 - fx.site.0).powi(2) + (y as f32 + 0.5 - fx.site.1).powi(2)).sqrt();
                // None in the heart of it (burnt away), most in the middle band.
                if d > reach || d < rad * 0.12 || hash(fx.seed ^ 0xB246, x, y) > 0.1 {
                    continue;
                }
                let jx = (hash(fx.seed, x, y * 3 + 1) - 0.5) * 0.4;
                let jy = (hash(fx.seed, x * 3 + 1, y) - 0.5) * 0.4;
                let style = (hash(fx.seed, x, y + 77) * CARS.len() as f32) as u8;
                let dir = (hash(fx.seed, x + 99, y) * 4.0) as u8 & 3;
                let variant = (hash(fx.seed, x + 5, y + 5) * 8.0) as u8;
                let hit = map::endgeo::nuke_ring_secs(d, rmax).unwrap_or(1e6);
                v.push((x as f32 + 0.5 + jx, y as f32 + 0.5 + jy, style, dir, variant, hit));
            }
        }
        let rc = std::rc::Rc::new(v);
        *cell.borrow_mut() = Some((key, rc.clone()));
        rc
    })
}

fn wrecks(dst: &mut Framebuffer, c: &Ctx, s: f32) {
    let clip = dst.clip();
    let list = wreck_list(c);
    for &(x, y, st, dir, var, hit) in list.iter() {
        let flipped = s >= hit;
        let spr = vehicle(CARS[st as usize % CARS.len()], dir as usize, var, if flipped { 3 } else { 2 });
        let b = vehicle_box(c, x, y, &spr, flipped);
        if !b.intersects(&clip) {
            continue;
        }
        blit_vehicle(dst, c, x, y, &spr, flipped);
    }
}

// --- the shockwave ----------------------------------------------------------------

fn shockwave(dst: &mut Framebuffer, c: &Ctx, site: (f32, f32), s: f32) {
    let fx = c.fx;
    let (_, rmax) = radii(fx);
    if !(map::endgeo::NUKE_RING_T0..map::endgeo::NUKE_RING_T1).contains(&s) {
        return;
    }
    let r = map::endgeo::nuke_ring(s, rmax);
    let fade = 1.0 - ramp(r, rmax * 0.7, rmax);
    if fade <= 0.01 || r < 0.3 {
        return;
    }
    let clip = dst.clip();
    let (rx, ry) = ring_px(r);
    let circ = std::f32::consts::TAU * ((rx * rx + ry * ry) * 0.5).sqrt();
    // The bright front: a thin line, white at the edge, warm behind.
    let steps = (circ * 0.8) as i32 + 16;
    for k in 0..steps {
        let th = k as f32 / steps as f32 * std::f32::consts::TAU;
        let (x, y) = (site.0 + th.cos() * rx, site.1 + th.sin() * ry);
        if (x as i32) < clip.x0 - 4 || (x as i32) >= clip.x1 + 4 || (y as i32) < clip.y0 - 4 || (y as i32) >= clip.y1 + 4 {
            continue;
        }
        // Past the horizon the ground is not drawn, and nor is the ring.
        if y < horizon(c) {
            continue;
        }
        for w in 0..3 {
            let (xx, yy) = (x - th.cos() * w as f32, y - th.sin() * w as f32 * 0.5);
            let colr = match w {
                0 => col(0xff, 0xf8, 0xea),
                1 => col(0xff, 0xd0, 0x90),
                _ => col(0xc8, 0x9a, 0x6a),
            };
            dst.put_blended(xx as i32, yy as i32, tinted_floor(colr, c.tint, 0.4), fade * (0.95 - w as f32 * 0.22));
        }
    }
    // The wall of dust it lifts, a ragged bank just behind the front, and a
    // thinner one further back settling.
    for row in 0..2 {
        let rr = if row == 0 { r * 0.985 } else { r * 0.93 };
        let (qx, qy) = ring_px(rr);
        let gap = if row == 0 { 26.0 } else { 40.0 };
        let n = (circ / gap) as i32 + 8;
        for k in 0..n {
            let th = (k as f32 + hash(fx.seed, k, 31 + row) * 0.6) / n as f32 * std::f32::consts::TAU;
            let rp = (if row == 0 { 9.0 } else { 7.0 }) + 8.0 * hash(fx.seed, k, 33 + row) + 6.0 * fade;
            let (x, y) = (site.0 + th.cos() * qx, site.1 + th.sin() * qy - rp * 0.7);
            if y + rp * 0.7 < horizon(c) {
                continue;
            }
            if (x + rp * 1.6) < clip.x0 as f32 || (x - rp * 1.6) > clip.x1 as f32 || (y + rp * 1.6) < clip.y0 as f32 || (y - rp * 1.6) > clip.y1 as f32 {
                continue;
            }
            let cov = fade * if row == 0 { 0.9 } else { 0.5 };
            puff(dst, c, x, y, rp, 0.6 + 0.12 * hash(fx.seed, k, 35), cov, fx.seed ^ (k as u64) << 5 ^ row as u64, 0.15);
        }
    }
}

/// The lowest row of the sky band plus the haze belt under it: ground above
/// this is past the horizon.
fn horizon(c: &Ctx) -> f32 {
    c.sky_h as f32 + 12.0
}

/// A ring of `r` tiles as screen radii.
fn ring_px(r: f32) -> (f32, f32) {
    (
        r * map::iso_consts::half_w() as f32 * std::f32::consts::SQRT_2,
        r * map::iso_consts::half_h() as f32 * std::f32::consts::SQRT_2,
    )
}

// --- the cloud ----------------------------------------------------------------------

/// The mushroom cloud's shape at `s` seconds: `(cap centre, cap rx, cap ry,
/// stem top y, cover, heat, inner glow)`.
struct Shape {
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    cover: f32,
    heat: f32,
    inner: f32,
    lean: f32,
    tall: f32,
}

fn shape(c: &Ctx, site: (f32, f32), s: f32) -> Option<Shape> {
    let fx = c.fx;
    let cover = 1.0 - ramp(fx.u, 2.12, 2.6);
    if cover <= 0.01 || s <= 0.05 {
        return None;
    }
    // How tall it gets: from the ground to the upper third of the sky band.
    let tall = (site.1 - c.sky_h as f32 * 0.12).max(260.0);
    let climb = {
        let x = ramp(s, 1.0, 150.0);
        1.0 - (1.0 - x).powi(3)
    };
    let spread = {
        let x = ramp(s, 1.0, 160.0);
        1.0 - (1.0 - x) * (1.0 - x)
    };
    // In the aftermath the cap flattens and spreads into the pall.
    let pall = ramp(fx.u, 2.0, 2.5);
    let rx = tall * (0.07 + 0.33 * spread) * (1.0 + 1.3 * pall);
    let ry = rx * (0.42 - 0.12 * pall);
    // It drifts with the wind, the cap faster than the stem.
    let lean = s.min(CLOUD_STILL) * 0.12;
    let cx = site.0 + lean;
    let cy = site.1 - tall * (0.1 + 0.8 * climb) - 10.0 * pall;
    Some(Shape {
        cx,
        cy,
        rx,
        ry,
        cover,
        heat: 1.0 - ramp(s, 4.0, 70.0),
        inner: (1.0 - ramp(s, 30.0, 420.0)) * (1.0 - pall),
        lean,
        tall,
    })
}

fn cloud(dst: &mut Framebuffer, c: &Ctx, site: (f32, f32), s: f32) {
    let fx = c.fx;
    let Some(sh) = shape(c, site, s) else { return };
    let clip = dst.clip();
    let bb = cloud_box(&sh, site);
    if !bb.intersects(&clip) {
        return;
    }
    // Once it has stopped drifting the pall stands still (it changes with the
    // ending's slow clock only, so the aftermath costs nothing per frame).
    let t = if s < CLOUD_STILL { c.t } else { 0.0 };
    let cov = sh.cover;
    // The base surge: a ring of dust rolling out round the foot of the stem.
    let surge = ramp(s, 1.5, 60.0) * (1.0 - ramp(fx.u, 2.05, 2.4));
    if surge > 0.02 {
        let rsx = sh.tall * (0.08 + 0.28 * ease(ramp(s, 1.5, 150.0)));
        let n = 18;
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU + t * 0.01;
            let (x, y) = (site.0 + a.cos() * rsx, site.1 + a.sin() * rsx * 0.42 - 8.0);
            let rp = 14.0 + 10.0 * hash(fx.seed, k, 71);
            puff(dst, c, x, y, rp, 0.5 + 0.1 * hash(fx.seed, k, 72), 0.85 * surge * cov, fx.seed ^ 0x5u64 << 9 ^ k as u64, 0.1);
        }
    }
    // The stem: a column of puffs from the ground to the underside of the cap,
    // wide at the foot, bending with the drift.
    let top = sh.cy + sh.ry * 0.25;
    let stem_len = (site.1 - top).max(0.0);
    let stem_k = ramp(s, 3.0, 14.0) * (1.0 - ramp(fx.u, 2.0, 2.35));
    if stem_len > 4.0 && stem_k > 0.02 {
        let w_top = (sh.rx * 0.24).max(6.0);
        let w_foot = (sh.rx * 0.42).max(8.0);
        let mut yy = 0.0;
        let mut k = 0;
        while yy < stem_len {
            let f = yy / stem_len; // 0 at the foot .. 1 at the cap
            let w = w_foot + (w_top - w_foot) * f.powf(0.6);
            let rp = (w * 0.62).min(100.0);
            let x = site.0 + sh.lean * f * f;
            let y = site.1 - yy;
            let warm = sh.inner * f * f;
            // Three lumps a row, placed at random across the width, so the
            // column billows instead of stacking.
            for q in 0..3 {
                let off = (hash(fx.seed, k, 74 + q) - 0.5) * w * 0.9 + (t * 0.25 + (k * 3 + q) as f32 * 1.3).sin() * 2.0;
                let tone = 0.4 + 0.14 * f + 0.1 * hash(fx.seed, k, 77 + q);
                let rr = rp * (0.75 + 0.35 * hash(fx.seed, k, 80 + q));
                puff(dst, c, x + off, y - rp * 0.25 * q as f32, rr, tone, cov * stem_k, fx.seed ^ (0x51u64 + q as u64) << 8 ^ k as u64, warm);
            }
            yy += rp * 0.45;
            k += 1;
        }
    }
    // The cap: a rolling torus under a dome. Its back half first, then the
    // condensation ring, then its front half.
    let layers: [(f32, f32, f32, f32); 3] = [
        // (radius fraction, lift in ry, puff size in rx, tone)
        (1.0, 0.35, 0.3, 0.42),
        (0.82, 0.0, 0.32, 0.58),
        (0.45, -0.55, 0.36, 0.72),
    ];
    let cap = |dst: &mut Framebuffer, front: bool| {
        for (j, &(fr, lift, size, tone)) in layers.iter().enumerate() {
            let rp = (sh.rx * size).clamp(3.0, 104.0);
            let ring = (sh.rx * fr).max(1.0);
            let m = ((std::f32::consts::TAU * ring) / (rp * 1.0)).ceil().clamp(5.0, 64.0) as i32;
            // The torus rolls: the underside out and up, slowly.
            let roll = t * 0.025 * if j == 0 { 1.0 } else { -0.6 };
            for k in 0..m {
                let a = k as f32 / m as f32 * std::f32::consts::TAU + roll + hash(fx.seed, k, 80 + j as i32) * 0.3;
                let sa = a.sin();
                if (sa >= 0.0) != front {
                    continue;
                }
                let x = sh.cx + a.cos() * ring;
                let y = sh.cy + sa * sh.ry * 0.5 * fr + lift * sh.ry + (t * 0.4 + k as f32).sin() * 1.5;
                // Lit from inside underneath while it is young; from the sky on top.
                let warm = if j == 0 { sh.inner } else { sh.inner * 0.35 } + sh.heat;
                let tn = tone + 0.06 * hash(fx.seed, k, 90 + j as i32) + 0.25 * sh.heat;
                puff(dst, c, x, y, rp, tn.min(1.0), cov, fx.seed ^ ((j as u64) << 12) ^ k as u64, warm.min(1.0));
            }
        }
    };
    cap(dst, false);
    // The condensation ring: a thin white halo round the stem below the cap,
    // for the first half-minute.
    let wilson = ramp(s, 2.5, 6.0) * (1.0 - ramp(s, 22.0, 48.0));
    if wilson > 0.02 {
        let wr = sh.rx * 1.3;
        let wy = sh.cy + sh.ry * 1.25;
        let n = ((std::f32::consts::TAU * wr) / 9.0).clamp(12.0, 160.0) as i32;
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            let (x, y) = (sh.cx - sh.lean * 0.3 + a.cos() * wr, wy + a.sin() * wr * 0.22);
            puff(dst, c, x, y, 5.0 + 3.0 * hash(fx.seed, k, 95), 0.98, 0.8 * wilson * cov, fx.seed ^ 0x77u64 << 10 ^ k as u64, 0.0);
        }
    }
    cap(dst, true);
    // The top of the dome.
    puff(dst, c, sh.cx, sh.cy - sh.ry * 0.85, (sh.rx * 0.38).clamp(3.0, 104.0), 0.8 + 0.2 * sh.heat, cov, fx.seed ^ 0x99, sh.heat);
    // Lit from inside: the fireball's light under the cap and in the stem.
    let inner = sh.inner.max(sh.heat);
    if inner > 0.02 {
        glow(dst, sh.cx, sh.cy + sh.ry * 0.3, sh.rx * 1.1, sh.ry * 1.2, (255.0, 130.0, 50.0), 0.9 * inner * cov);
        glow(dst, sh.cx, sh.cy + sh.ry * 0.1, sh.rx * 0.6, sh.ry * 0.6, (255.0, 210.0, 140.0), 0.8 * sh.heat * cov);
    }
    // The first seconds: the fireball itself, white at the core.
    if sh.heat > 0.3 {
        let k = ramp(sh.heat, 0.3, 1.0);
        let rb = sh.rx * 0.95;
        ellipse(dst, sh.cx, sh.cy, rb, rb * 0.8, col(0xff, 0x9a, 0x3a), k, true);
        ellipse(dst, sh.cx, sh.cy, rb * 0.7, rb * 0.56, col(0xff, 0xdc, 0x8a), k, true);
        ellipse(dst, sh.cx, sh.cy, rb * 0.42, rb * 0.34, col(0xff, 0xfa, 0xe8), k, false);
    }
}

/// Seconds after the flash when the cloud stops drifting and billowing.
const CLOUD_STILL: f32 = 1500.0;

fn cloud_box(sh: &Shape, site: (f32, f32)) -> Rect {
    let l = (site.0 - sh.rx * 1.5 - 80.0).min(sh.cx - sh.rx * 1.5 - 80.0);
    let r = (site.0 + sh.rx * 1.5 + 80.0).max(sh.cx + sh.rx * 1.5 + 80.0) + sh.tall * 0.4;
    let t = sh.cy - sh.ry * 1.4 - 100.0;
    // The base surge rolls out round the foot (`rsx` up to 0.36 of the
    // height, flattened to 0.42) and its lumps hang below that.
    let surge = sh.tall * 0.36;
    let l = l.min(site.0 - surge - 70.0);
    let r = r.max(site.0 + surge + 70.0);
    let b = site.1 + surge * 0.42 + 60.0;
    Rect::new(l as i32, t as i32, r as i32, b as i32)
}

// --- the ash ------------------------------------------------------------------------

/// The flakes of falling ash this frame, `(x, y, tone)`; the draw and the
/// damage rectangles read the same list.
fn flakes(c: &Ctx) -> Vec<(i32, i32, f32)> {
    let fx = c.fx;
    let s = since(fx);
    let k = ramp(s, 300.0, 1400.0) * (1.0 - ramp(fx.u, 2.8, 3.0));
    let n = (90.0 * k) as i32;
    let mut out = Vec::with_capacity(n as usize);
    let (w, h) = (c.w as f32, c.h as f32);
    for i in 0..n {
        let sp = 9.0 + 12.0 * hash(fx.seed, i, 101);
        let y = (hash(fx.seed, i, 102) * h + c.t * sp).rem_euclid(h);
        let x = (hash(fx.seed, i, 103) * w + (c.t * 0.35 + i as f32).sin() * 4.0 + y * 0.12).rem_euclid(w);
        out.push((x as i32, y as i32, hash(fx.seed, i, 104)));
    }
    out
}

// ---------------------------------------------------------------------------
// Damage: what moves this frame
// ---------------------------------------------------------------------------

pub(super) fn damage(c: &Ctx, v: &mut Vec<Rect>) {
    let fx = c.fx;
    let full = Rect::new(0, 0, c.w, c.h);
    if fx.u < 1.0 {
        for (x, y, d, mil, var) in road_traffic(c) {
            let s = road_sprite(d, mil, var);
            v.push(vehicle_box(c, x, y, &s, false));
        }
        return;
    }
    let s = since(fx);
    if flash(s) > 0.004 {
        v.push(full);
        return;
    }
    let site = ground_screen(c, fx.site.0, fx.site.1);
    let (_, rmax) = radii(fx);
    if (map::endgeo::NUKE_RING_T0..map::endgeo::NUKE_RING_T1 + 1.0).contains(&s) {
        let (rx, ry) = ring_px(map::endgeo::nuke_ring(s, rmax));
        let (th, up) = (34.0, 60.0);
        v.push(rc(site.0, site.1 - ry, rx + th, th + up, rx + th, th));
        v.push(rc(site.0, site.1 + ry, rx + th, th + up, rx + th, th));
        v.push(rc(site.0 - rx, site.1, th, ry + th + up, th, ry + th));
        v.push(rc(site.0 + rx, site.1, th, ry + th + up, th, ry + th));
    }
    if let Some(sh) = shape(c, site, s) {
        if s < CLOUD_STILL {
            v.push(cloud_box(&sh, site));
        }
    }
    for (x, y, _) in flakes(c) {
        v.push(Rect::new(x - 1, y - 1, x + 3, y + 3));
    }
}

// ---------------------------------------------------------------------------
// The ground layer: the trees the shockwave laid flat
// ---------------------------------------------------------------------------

/// The felled trees on the map now (`Prop::Log(100 + dir)`, set by the sim as
/// the ring passes): `(screen x, screen y, dir, tile hash)`. Cached; rebuilt
/// when the ring has moved on.
fn felled(c: &Ctx) -> std::rc::Rc<Vec<(f32, f32, u8, f32)>> {
    thread_local! {
        static LIST: std::cell::RefCell<Option<(u64, std::rc::Rc<Vec<(f32, f32, u8, f32)>>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let fx = c.fx;
    let (rad, rmax) = radii(fx);
    let q = (fx.frac.clamp(0.0, 1.0) * 400.0) as u64;
    let key = fx.seed
        ^ (fx.site.0.to_bits() as u64) << 7
        ^ (fx.site.1.to_bits() as u64) << 29
        ^ q << 50
        ^ (c.cam.ox as i64 as u64) << 17
        ^ (c.cam.oy as i64 as u64) << 37
        ^ ((c.map.w as u64) << 44);
    LIST.with(|cell| {
        if let Some((k, v)) = cell.borrow().as_ref() {
            if *k == key {
                return v.clone();
            }
        }
        let reach = (rad * 1.3).min(rmax) + 1.0;
        let mut v = Vec::new();
        let (x0, x1) = (((fx.site.0 - reach) as i32).max(0), ((fx.site.0 + reach) as i32 + 1).min(c.map.w));
        let (y0, y1) = (((fx.site.1 - reach) as i32).max(0), ((fx.site.1 + reach) as i32 + 1).min(c.map.h));
        for y in y0..y1 {
            for x in x0..x1 {
                if let map::Prop::Log(d) = c.map.at(x, y).prop {
                    if d >= 100 {
                        let (sx, sy) = tile_centre(c, x, y);
                        v.push((sx, sy, (d - 100) % 16, c.map.tile_hash(x, y)));
                    }
                }
            }
        }
        let rc = std::rc::Rc::new(v);
        *cell.borrow_mut() = Some((key, rc.clone()));
        rc
    })
}

/// Debug: `CITYLIVE_NUKE_OFF=wrecks,cloud,felled` leaves those layers out.
fn off(what: &str) -> bool {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| std::env::var("CITYLIVE_NUKE_OFF").unwrap_or_default()).split(',').any(|w| w == what)
}

pub(super) fn draw_ground(dst: &mut Framebuffer, c: &Ctx) {
    if c.fx.u < 1.0 || off("felled") {
        return;
    }
    let clip = dst.clip();
    let k = crate::worldscale::tree_k();
    let reach = (20.0 * k) as i32;
    let hz = horizon(c) as i32;
    for &(cx, cy, dir, jit) in felled(c).iter() {
        // Not every tree lies the same: each sits off its tile's centre.
        let ix = cx as i32 + (((jit * 131.0).fract() - 0.5) * 36.0) as i32;
        let iy = cy as i32 + (((jit * 57.0).fract() - 0.5) * 16.0) as i32;
        if ix + reach < clip.x0 || ix - reach >= clip.x1 || iy + reach < clip.y0 || iy - reach >= clip.y1 || iy < hz {
            continue;
        }
        if (jit * 13.0).fract() < 0.22 {
            stump(dst, c, ix, iy);
        } else {
            felled_tree(dst, c, ix, iy, dir, jit);
        }
    }
}

/// A tree blown flat, lying the way the wind went (`dir` in sixteenths of a
/// turn, tile space): the torn root plate at the base, a charred trunk, the
/// scorched crown flattened on the ground. Only on ground the frame shows, so
/// a building in front hides it.
fn felled_tree(dst: &mut Framebuffer, c: &Ctx, cx: i32, cy: i32, dir: u8, jitter: f32) {
    let a = dir as f32 / 16.0 * std::f32::consts::TAU;
    let (tx, ty) = (a.cos(), a.sin());
    let (hw, hh) = (map::iso_consts::half_w() as f32, map::iso_consts::half_h() as f32);
    let (mut sx, mut sy) = ((tx - ty) * hw, (tx + ty) * hh);
    let l = (sx * sx + sy * sy).sqrt().max(0.001);
    sx /= l;
    sy /= l;
    let k = crate::worldscale::tree_k();
    let len = (11.0 + jitter * 5.0) * k;
    let put = |dst: &mut Framebuffer, x: i32, y: i32, colr: Color| {
        if shown_ground(c, x, y) {
            dst.put_blended(x, y, tinted(colr, c.tint), 1.0);
        }
    };
    // The root plate: a dark clod of earth torn up at the base.
    let rp = (2.0 * k) as i32;
    for dy in -rp..=0 {
        for dx in -rp..=rp {
            if dx * dx + dy * dy * 2 <= rp * rp + 1 {
                put(dst, cx + dx, cy + dy, col(0x4a, 0x3c, 0x2e));
            }
        }
    }
    // The trunk, lit on top, dark underneath.
    let wid = (1.0 * k).round().max(1.0) as i32;
    for i in 0..len as i32 {
        let (x, y) = (cx as f32 + sx * i as f32, cy as f32 + sy * i as f32);
        for w in 0..=wid {
            let colr = if w == wid { col(0x24, 0x1e, 0x1a) } else if w == 0 { col(0x5a, 0x48, 0x38) } else { col(0x40, 0x32, 0x28) };
            put(dst, x as i32, y as i32 + w - wid / 2, colr);
        }
    }
    // The crown, flattened along the trunk at its far end: scorched brown,
    // a few dead leaves still green-grey toward the edge of the damage.
    let (ex, ey) = (cx as f32 + sx * len * 0.85, cy as f32 + sy * len * 0.85);
    let (ra, rb) = ((6.0 + 3.0 * jitter) * k, 3.4 * k);
    let tones = [col(0x6a, 0x54, 0x34), col(0x52, 0x42, 0x2a), col(0x7a, 0x66, 0x40), col(0x34, 0x2a, 0x20)];
    let r = ra as i32 + 1;
    for dy in -r..=r {
        for dx in -r..=r {
            let (fx_, fy_) = (dx as f32, dy as f32);
            let along = fx_ * sx + fy_ * sy;
            let across = -fx_ * sy + fy_ * sx;
            let d = (along / ra).powi(2) + (across / rb).powi(2);
            if d > 1.0 {
                continue;
            }
            let h = hash(dir as u64 ^ 0xFE11, (ex as i32 + dx) >> 1, (ey as i32 + dy) >> 1);
            if d > 0.65 && h < 0.45 {
                continue;
            }
            // Lit from above: the upper half of the crown a tone lighter.
            let t = if h > 0.86 { 3 } else if across < 0.0 { 2 } else if h > 0.5 { 0 } else { 1 };
            put(dst, ex as i32 + dx, ey as i32 + dy, tones[t]);
        }
    }
}

/// Ground the frame actually shows (not the masked land past the horizon).
fn shown_ground(c: &Ctx, x: i32, y: i32) -> bool {
    if !ground_ok(c, x, y) {
        return false;
    }
    let i = (y * c.w + x) as usize;
    y as f32 >= horizon(c) && c.depth.get(i).map(|d| *d != 0).unwrap_or(false)
}

/// A tree snapped off near the ground: a charred stub with a splintered top.
fn stump(dst: &mut Framebuffer, c: &Ctx, cx: i32, cy: i32) {
    let k = crate::worldscale::tree_k();
    let h = (5.0 * k) as i32;
    let w = (1.0 * k).round().max(1.0) as i32;
    for dy in 0..h {
        for dx in 0..=w {
            let (x, y) = (cx + dx, cy - dy);
            // Through the depth plane at the stump's own foot.
            let i = (y * c.w + x) as usize;
            if x < 0 || y < 0 || x >= c.w || y >= c.h {
                continue;
            }
            let foot = (cy * c.w + cx).clamp(0, c.w * c.h - 1) as usize;
            if c.depth.get(i).copied().unwrap_or(u16::MAX) > c.depth.get(foot).copied().unwrap_or(0) + 1 {
                continue;
            }
            let colr = if dx == 0 { col(0x2a, 0x22, 0x1c) } else { col(0x46, 0x38, 0x2c) };
            let top = dy == h - 1 && (dx + cx) % 2 == 0;
            if !top {
                dst.put_blended(x, y, tinted(colr, c.tint), 1.0);
            }
        }
    }
}
