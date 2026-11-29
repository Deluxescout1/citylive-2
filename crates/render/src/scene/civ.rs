//! B52: the scene's civic layer. The glue hands over one [`CivicLook`] whenever
//! the sim's civic state changes (a new election phase, a fire's stage, the
//! hour's street life); between those the layer only repaints what animates.

use super::*;
use crate::actors::{actor_key, static_key};
use crate::civic::{self, CivicLook, CivicProp, PropKind};

impl Scene {
    /// Replace the civic look. Returns true when the static layer was re-baked
    /// (the rally dress or a blackout's edge changed).
    pub fn set_civic(&mut self, look: CivicLook) -> bool {
        let stat_changed = self.civic.stat != look.stat;
        let same = self.civic.dynamic == look.dynamic;
        // The figures travel with the people (see `set_people`); keep the old
        // list until the next people pass replaces it.
        self.civic = look;
        if stat_changed {
            self.rebuild_static();
            self.retint_static();
            self.mark_full();
        }
        if !same {
            let mut now = self.civic_rects();
            // B66: the smog's veil covers the whole land band, so it is marked
            // when its thickness changes — not on every street prop that moves.
            let level = self.haze_level();
            if level != self.civic_haze {
                self.civic_haze = level;
                now.push(self.haze_rect());
            }
            let old = std::mem::take(&mut self.civic_drawn);
            for r in old.iter().chain(now.iter()) {
                self.mark_rect(*r);
            }
            self.civic_drawn = now;
        }
        stat_changed
    }

    /// Mark the boxes of everything that moves (called once per frame while
    /// [`CivicDyn::animated`]); a still civic layer costs one comparison.
    pub fn civic_tick(&mut self) {
        if !self.civic.dynamic.animated() {
            return;
        }
        // The haze is still air: only its changes (set_civic) damage it. The
        // chimney plumes drift a pixel in several eighths of a second, so they
        // are repainted eight times a second (their motion is smooth at that
        // rate); fires, engines and the like repaint every frame.
        let q = (self.civic_t * 8.0).floor() as i64;
        let stacks_due = q != self.civic_stack_q;
        self.civic_stack_q = q;
        let d = &self.civic.dynamic;
        let mut v: Vec<Rect> = Vec::new();
        for p in d.props.iter().filter(|p| {
            matches!(p.kind, PropKind::Sax | PropKind::Notes | PropKind::Engine | PropKind::Truck | PropKind::Cat | PropKind::Rod | PropKind::Excavator)
        }) {
            v.push(self.civic_prop_bounds(p));
        }
        // D211: a fire's light holds still between the flames' jumps (nine a
        // second, `firelight::light_step`), so the wide box it lights is
        // repainted at those steps only; between them only the flames.
        let step = crate::firelight::light_step(self.civic_t);
        let light_due = step != self.fire_light_step;
        self.fire_light_step = step;
        for f in &d.fires {
            v.push(if light_due { self.fire_box(f) } else { self.fire_flame_box(f) });
        }
        if stacks_due {
            for s in &d.stacks {
                v.push(civic::stack_bounds(&self.cam, &self.resolve_stack(s)));
            }
        }
        for r in v {
            if !r.is_empty() {
                self.mark_rect(r);
            }
        }
    }

    /// The screen boxes of a building's window panes (what a fire burns).
    pub fn window_rects(&self, x: i32, y: i32) -> Vec<Rect> {
        self.windows.rects_of(crate::windows::obj_key(x, y))
    }

    /// A building's window panes with their exact glass pixels (what a fire burns).
    pub fn window_panes(&self, x: i32, y: i32) -> Vec<civic::FirePane> {
        self.windows
            .glass_of(crate::windows::obj_key(x, y))
            .into_iter()
            .map(|(rect, px)| civic::FirePane { rect, px })
            .collect()
    }

    /// B123 stage 2: the panes a fire burns: the building's recorded ones,
    /// else windows laid out on its seen faces ([`synth_panes`]).
    pub fn fire_panes(&self, f: &civic::FireLook) -> Vec<civic::FirePane> {
        let panes = self.window_panes(f.x, f.y);
        if !panes.is_empty() {
            return panes;
        }
        let (w, h) = (self.width(), self.height());
        synth_panes_cached(&self.cam, self.depth(), w, h, f)
    }

    /// B123: a fire's damage box: `civic::fire_bounds` (from the lot's coarse
    /// wall estimate) grown to the building's real window panes, with the
    /// roof flames and the smoke column over the highest of them. The smoke
    /// leaves from the burning panes, which on a tall kit building stand far
    /// above the estimate (seed 3: a five-storey shop's wall is guessed at
    /// 48 px), so the plume's top was outside the box and a partial repaint
    /// left it behind.
    fn fire_box(&self, f: &civic::FireLook) -> Rect {
        let b = self.fire_flame_box(f);
        if !self.fire_light {
            return b;
        }
        // D211: the light reaches round the building, every way, and its
        // reflection below it.
        let base = f.level as i32 * crate::iso::height_unit();
        let reach = crate::firelight::reach_px();
        let hh = map::iso_consts::half_h() as f32;
        let l = self.cam.project(f.x as f32, (f.y + f.h) as f32, base);
        let rr = self.cam.project((f.x + f.w) as f32, f.y as f32, base);
        let lo = self.cam.project((f.x + f.w) as f32, (f.y + f.h) as f32, base);
        let down = crate::firelight::REACH_TILES * hh * 2.0;
        // (Up: the light stands as high as the flames, about the wall's
        // height over the ground, and reaches walls up to 0.8 of its reach
        // above that.)
        let up = (l.1.min(rr.1) - (f.wall + 60) as f32 * 2.0 - crate::firelight::REACH_TILES * map::iso_consts::half_w() as f32 * 1.12 * 0.8) as i32;
        b.union(&Rect::new((l.0 - reach) as i32, b.y0.min(up), (rr.0 + reach) as i32, (lo.1 + down) as i32 + 8))
    }

    /// The flames', smoke's and jets' own box (without the light's reach).
    fn fire_flame_box(&self, f: &civic::FireLook) -> Rect {
        let b = civic::fire_bounds(&self.cam, f);
        let mut rects = self.window_rects(f.x, f.y);
        if rects.is_empty() {
            rects = self.fire_panes(f).into_iter().map(|q| q.rect).collect();
        }
        if rects.is_empty() {
            return b;
        }
        let x0 = rects.iter().map(|r| r.x0).min().unwrap_or(b.x0);
        let x1 = rects.iter().map(|r| r.x1).max().unwrap_or(b.x1);
        let y0 = rects.iter().map(|r| r.y0).min().unwrap_or(b.y0);
        b.union(&Rect::new(x0 - 16, y0 - 190, x1 + 70, b.y1))
    }

    /// Set the civic layer's animation clock (seconds since the app started).
    pub fn set_civic_clock(&mut self, t: f32) {
        self.civic_t = t;
    }

    /// Is the civic layer animating (so the wallpaper keeps drawing frames)?
    pub fn civic_live(&self) -> bool {
        self.civic.dynamic.animated()
    }

    /// Screen boxes of every dynamic civic item. The smog veil is not one of
    /// them (B66): it is even air over the whole land, marked by `set_civic`
    /// only when its thickness changes.
    fn civic_rects(&self) -> Vec<Rect> {
        let d = &self.civic.dynamic;
        let mut v: Vec<Rect> = Vec::with_capacity(d.props.len() + d.fires.len() + d.stacks.len() + 1);
        for p in &d.props {
            v.push(self.civic_prop_bounds(p));
        }
        for f in &d.fires {
            v.push(self.fire_box(f));
        }
        for s in &d.stacks {
            v.push(civic::stack_bounds(&self.cam, &self.resolve_stack(s)));
        }
        v.retain(|r| !r.is_empty());
        v
    }

    /// The land band the smog's veil covers: everything below the land line,
    /// across the whole frame (B66: once a disc centred on the works, which read
    /// as a brown blob in whatever corner the industry happened to be).
    fn haze_rect(&self) -> Rect {
        // B269: and the far plain above it, up to the hills.
        let top = self.far_shadow_top.iter().copied().fold(self.sky_h as f32, f32::min) as i32;
        Rect::new(0, top, self.width() as i32, self.height() as i32)
    }

    /// How thick the veil is, as a bucket: 0 when there is no smog. The veil is
    /// air, so it only repaints when this bucket changes — the rest of the time
    /// it is already in the framebuffer and only the boxes that move repaint.
    fn haze_level(&self) -> i32 {
        let d = &self.civic.dynamic;
        if d.smog < 0.05 {
            return 0;
        }
        let calm = 1.0 - (self.spec.wind_kmh / 22.0).clamp(0.0, 1.0);
        ((d.smog * (0.55 + 0.45 * calm)) * 8.0).round() as i32
    }

    /// B165: a plume starts at the top of its works' real art: the sprite's own
    /// tallest pixel (the chimney), not a guess from the lot.
    fn resolve_stack(&self, s: &civic::Stack) -> civic::Stack {
        let mut r = *s;
        if let Some(o) = self.city.iter().find(|o| o.x == s.ax && o.y == s.ay) {
            if o.kit > 0 {
                if let Some(k) = self.kit.get(o.kit as usize - 1) {
                    // The sprite's top rows are the stack: the plume leaves from
                    // the middle of the highest opaque pixels.
                    let mut top = None;
                    'rows: for y in 0..k.h {
                        let (mut n, mut sum) = (0usize, 0usize);
                        for x in 0..k.w {
                            if crate::palette::alpha(k.px[y * k.w + x]) != 0 {
                                n += 1;
                                sum += x;
                            }
                        }
                        if n > 0 {
                            top = Some((sum as f32 / n as f32, y as f32));
                            break 'rows;
                        }
                    }
                    if let Some((cx, ty)) = top {
                        let base = o.level as i32 * crate::iso::height_unit();
                        let (sx, sy) = self.cam.project(o.x as f32, o.y as f32, base);
                        r.at = Some((sx as f32 - k.ox as f32 + cx, sy as f32 - k.oy as f32 + ty - 1.0));
                    }
                }
            }
        }
        r
    }

    /// Paint the civic layer over the world, inside `r`.
    pub(crate) fn draw_civic_over(&self, dst: &mut Framebuffer, r: Rect) {
        let d = &self.civic.dynamic;
        if d.props.is_empty() && d.fires.is_empty() && d.stacks.is_empty() && d.smog < 0.05 {
            return;
        }
        let t = self.civic_t;
        let wind = self.spec.wind;
        // Still air thickens the smog; a breeze clears it.
        let calm = 1.0 - (self.spec.wind_kmh / 22.0).clamp(0.0, 1.0);
        if d.smog >= 0.05 {
            let hr = self.haze_rect();
            if hr.intersects(&r) {
                // Cloud cover and night dim the wash with the world's tint.
                let tint = self.tint;
                let clip = dst.clip();
                dst.set_clip(r.intersect(&hr));
                civic::haze_far(dst, r, self.sky_h as i32, &self.far_shadow_top, d.smog * (0.55 + 0.45 * calm), tint);
                civic::haze(dst, r, (self.sky_h as i32, self.height() as i32), d.smog * (0.55 + 0.45 * calm), tint);
                dst.set_clip(clip);
            }
        }
        let depth = self.depth();
        let tint = self.tint;
        let glow = self.glow;
        let clip = dst.clip();
        dst.set_clip(r.intersect(&clip));
        for s in &d.stacks {
            let s = &self.resolve_stack(s);
            if !civic::stack_bounds(&self.cam, s).intersects(&r) {
                continue;
            }
            let key = actor_key(s.x as i32, s.y as i32).saturating_add(8);
            let mut pen = civic::Pen { fb: dst, depth, key };
            civic::stack(&mut pen, &self.cam, s, (t * 8.0).floor() / 8.0, wind);
        }
        let mut lights: Vec<crate::firelight::FireLight> = Vec::new();
        for f in &d.fires {
            if !self.fire_box(f).intersects(&r) {
                continue;
            }
            // Over its own walls, under anything in front of it.
            let key = static_key(f.x + f.w - 1 + f.y + f.h - 1, true).saturating_add(1);
            let panes = self.fire_panes(f);
            let mut pen = civic::Pen { fb: dst, depth, key };
            let lit = civic::fire(&mut pen, &self.cam, f, t, wind, glow, &panes);
            if self.fire_light {
                if let Some(l) = self.fire_light_held(f, &lit, t) {
                    lights.push(l);
                }
            }
        }
        for p in &d.props {
            if !self.civic_prop_bounds(p).intersects(&r) {
                continue;
            }
            self.draw_civic_prop(dst, depth, p, t, tint, glow);
        }
        dst.set_clip(clip);
        // D211: every fire is a light: on the walls, roofs, ground, trees,
        // people and vehicles round it (the engines were just drawn), hidden
        // behind what is in the way, reflected in water and wet streets.
        if !lights.is_empty() {
            let blockers: Vec<crate::firelight::Blocker> = d
                .props
                .iter()
                .filter_map(|p| match p.kind {
                    PropKind::Engine => Some((p, 0.55, 34.0)),
                    PropKind::Truck | PropKind::PoliceCar | PropKind::PostVan => Some((p, 0.35, 22.0)),
                    PropKind::Excavator => Some((p, 0.5, 30.0)),
                    _ => None,
                })
                .map(|(p, r, h)| crate::firelight::Blocker { x: p.x, y: p.y, r, h })
                .collect();
            let env = crate::firelight::Env {
                dark: ((glow - 0.05) / 0.6).clamp(0.0, 1.0),
                wet: self.weather.wet,
                fog: self.weather.fog,
                rain: self.weather.rain,
            };
            let clip = dst.clip();
            dst.set_clip(r.intersect(&clip));
            let ts = crate::firelight::light_step(t) as f32 / crate::firelight::STEPS_PER_S;
            crate::firelight::apply(dst, depth, &self.cam, &self.field, &self.map, &lights, &blockers, env, ts);
            dst.set_clip(clip);
        }
    }

    /// D211: a fire's light, held for its step: the first draw in a step
    /// works it out, every repaint until the next step uses the same light,
    /// so the part of the lit box not repainted between steps stays true.
    fn fire_light_held(&self, f: &civic::FireLook, lit: &crate::firelight::FireGlow, t: f32) -> Option<crate::firelight::FireLight> {
        let step = crate::firelight::light_step(t);
        let key = (f.x, f.y, f.level, self.cam.ox, self.cam.oy, step);
        let mut held = self.fire_lights_held.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, l)) = held.iter().find(|(k, _)| *k == key) {
            return *l;
        }
        let ts = step as f32 / crate::firelight::STEPS_PER_S;
        let l = self.fire_light_of(f, lit, ts);
        held.retain(|(k, _)| k.5 == step);
        held.push((key, l));
        l
    }

    /// D211: a fire's light: just outside the face its flames are on, at
    /// their heat-weighted height, as bright and as far-reaching as how much
    /// of the building is alight, flickering with the flames.
    fn fire_light_of(&self, f: &civic::FireLook, lit: &crate::firelight::FireGlow, t: f32) -> Option<crate::firelight::FireLight> {
        use crate::firelight::{flicker, FireLight, REACH_TILES};
        if lit.heat < 0.02 {
            return None;
        }
        let cam = &self.cam;
        let base = f.level as i32 * crate::iso::height_unit();
        let (hw, hh) = (map::iso_consts::half_w() as f32, map::iso_consts::half_h() as f32);
        let fc = cam.project((f.x + f.w) as f32, (f.y + f.h) as f32, base);
        let a = (lit.sx - cam.ox as f32) / hw;
        let (lx, ly, z) = if lit.sx < fc.0 {
            let yf = (f.y + f.h) as f32;
            let x = (yf + a).clamp(f.x as f32, (f.x + f.w) as f32);
            (x, yf + 0.35, cam.oy as f32 + (x + yf) * hh - lit.sy)
        } else {
            let xf = (f.x + f.w) as f32;
            let y = (xf - a).clamp(f.y as f32, (f.y + f.h) as f32);
            (xf + 0.35, y, cam.oy as f32 + (xf + y) * hh - lit.sy)
        };
        let seed = (f.x * 7 + f.y * 13) as f32 * 0.1;
        let (k, dx, dy, dz) = flicker(t, seed);
        let size = 1.0 - (-lit.heat / 5.0).exp();
        let (lx, ly) = (lx + dx, ly + dy);
        let gz = self.map.ground_px(lx, ly) as f32;
        let lz = z.max(gz + 8.0) + dz;
        let s = cam.project(lx, ly, lz as i32);
        let g = cam.project(lx, ly, gz as i32);
        Some(FireLight {
            lx,
            ly,
            lz,
            gz,
            sx: s.0,
            sy: s.1,
            gsy: g.1,
            i: (0.25 + 0.75 * size) * k,
            r: (2.5 + 4.0 * size).min(REACH_TILES),
            half_w: ((lit.x1 - lit.x0) * 0.5).clamp(3.0, 40.0),
            flame_h: lit.flame_h.max(10.0),
            own: (static_key(f.x + f.y, true), static_key(f.x + f.w - 1 + f.y + f.h - 1, true).saturating_add(2)),
            keep: self.fire_box(f),
        })
    }

    /// Show the fires' light (D211; off only for a before/after frame).
    pub fn set_fire_light(&mut self, on: bool) {
        if self.fire_light != on {
            self.fire_light = on;
            self.mark_full();
        }
    }

    fn civic_prop_bounds(&self, p: &CivicProp) -> crate::framebuffer::Rect {
        let map = if p.kind == PropKind::BlueLamp { &self.actor_map } else { &self.map };
        civic::prop_bounds(&self.cam, map, p)
    }

    /// Where a prop's foot stands on the screen. B124: the blue lamp stands on
    /// the ground as it is drawn (a landform may have cut the street there).
    fn civic_prop_at(&self, p: &CivicProp) -> (i32, i32) {
        let map = if p.kind == PropKind::BlueLamp { &self.actor_map } else { &self.map };
        civic::ground(&self.cam, map, p.x, p.y)
    }

    fn draw_civic_prop(&self, dst: &mut Framebuffer, depth: &[u16], p: &CivicProp, t: f32, tint: [f32; 3], glow: f32) {
        let (sx, sy) = self.civic_prop_at(p);
        let sy = sy - p.lift;
        let (tx, ty) = (p.x.floor() as i32, p.y.floor() as i32);
        let slates = self.civic.stat.slates;
        let mut key = actor_key(tx, ty);
        // B124: the blue lamp stands against its own house's wall.
        if p.kind == PropKind::BlueLamp {
            key = key.saturating_add(4);
        }
        // A cat on a roof belongs to its building's painter key.
        if p.kind == PropKind::Cat {
            key = actor_key(tx + 1, ty + 1).saturating_add(4);
        }
        if matches!(p.kind, PropKind::Engine | PropKind::Truck) {
            key = key.saturating_add(12);
        }
        let mut pen = civic::Pen { fb: dst, depth, key };
        let on_x = matches!(p.dir % 4, 0 | 2);
        match p.kind {
            PropKind::Poster => civic::poster(&mut pen, sx, sy, slates[(p.v & 1) as usize]),
            PropKind::Cat => {
                let blink = (t * 0.7 + p.x).fract() > 0.93;
                civic::cat(&mut pen, sx, sy, p.v, p.dir % 2 == 0, glow, blink);
            }
            PropKind::Lemonade => civic::lemonade(&mut pen, sx, sy),
            PropKind::Rod => civic::rod(&mut pen, sx, sy, p.dir, t),
            PropKind::Sax => civic::sax(&mut pen, sx, sy, t, p.dir % 2 == 0),
            PropKind::Notes => civic::notes(&mut pen, sx, sy, t),
            PropKind::Engine => {
                // The hose runs to the burning building: the glue puts the
                // building's door in `v`/`lift`-free tile space via `dir`.
                let target = (sx + if on_x { 26 } else { -26 }, sy - 18);
                civic::engine(&mut pen, sx, sy, t, target);
            }
            PropKind::Truck => civic::vehicle(&mut pen, sx, sy, 0, on_x, t, glow),
            PropKind::PostVan => civic::vehicle(&mut pen, sx, sy, 1, on_x, t, glow),
            PropKind::PoliceCar => civic::vehicle(&mut pen, sx, sy, 2, on_x, t, glow),
            PropKind::BlueLamp => civic::blue_lamp(&mut pen, sx, sy, glow),
            PropKind::Barrier => civic::barrier(&mut pen, sx, sy),
            PropKind::Board => civic::board(&mut pen, sx, sy, slates, p.v as f32 / 255.0),
            PropKind::Excavator => {
                let inward = match p.dir % 4 {
                    0 => (-1.0, 0.0),
                    1 => (0.0, -1.0),
                    2 => (1.0, 0.0),
                    _ => (0.0, 1.0),
                };
                let z = self.map.ground_px(p.x, p.y) + p.lift;
                drop(pen);
                crate::rigs::Rig::draw_clearing_excavator(dst, depth, key.saturating_add(14), tint, glow, &self.cam, (p.x, p.y), z, inward, (p.x * 131.0 + p.y * 7.0) as u32, t);
                return;
            }
        }
        let _ = tint;
    }
}

/// B123 stage 2: the windows of a burning building that recorded no panes
/// (most kit buildings record none, H123 §7.1, so a fire that spread to them
/// showed nothing). The building's own pixels are found in the depth plane
/// (its painter keys, inside its screen columns); its two faces the camera
/// sees get a window per bay and storey, as parallelograms that follow the
/// face, and only the pixels that are the building's own are kept.
pub(crate) fn synth_panes(cam: &Camera, depth: &[u16], fw: usize, fh: usize, f: &civic::FireLook) -> Vec<civic::FirePane> {
    if depth.len() < fw * fh || fw == 0 {
        return Vec::new();
    }
    let base = f.level as i32 * crate::iso::height_unit();
    let (x0, y0, x1, y1) = (f.x as f32, f.y as f32, (f.x + f.w) as f32, (f.y + f.h) as f32);
    let left = cam.project(x0, y1, base);
    let front = cam.project(x1, y1, base);
    let right = cam.project(x1, y0, base);
    let (kmin, kmax) = (static_key(f.x + f.y, true), static_key(f.x + f.w - 1 + f.y + f.h - 1, true));
    let own = |x: i32, y: i32| -> bool {
        if x < 0 || y < 0 || x >= fw as i32 || y >= fh as i32 {
            return false;
        }
        let d = depth[y as usize * fw + x as usize];
        d >= kmin && d <= kmax && d % 2 == 0
    };
    // The bottom of the walls along a column (the faces' ground lines).
    let ground = |x: f32| -> f32 {
        if x <= front.0 {
            left.1 + (front.1 - left.1) * ((x - left.0) / (front.0 - left.0).max(1.0))
        } else {
            front.1 + (right.1 - front.1) * ((x - front.0) / (right.0 - front.0).max(1.0))
        }
    };
    // The top of the building's own pixels per column.
    let (cx0, cx1) = (left.0.round() as i32, right.0.round() as i32);
    let mut top = vec![i32::MAX; (cx1 - cx0 + 1).max(0) as usize];
    let y_lo = (front.1 as i32 - 900).max(0);
    for (k, x) in (cx0..=cx1).enumerate() {
        let g = ground(x as f32) as i32;
        let mut y = y_lo;
        while y < g {
            if own(x, y) {
                top[k] = y;
                break;
            }
            y += 1;
        }
    }
    let wall_at = |x: i32| -> i32 {
        let k = (x - cx0) as usize;
        let t = top.get(k).copied().unwrap_or(i32::MAX);
        if t == i32::MAX { 0 } else { (ground(x as f32) as i32 - t).max(0) }
    };
    let tallest = (cx0..=cx1).map(wall_at).max().unwrap_or(0);
    if tallest < 12 {
        return Vec::new();
    }
    let storeys = f.storeys.max(1) as f32;
    // The roof takes a share of the silhouette; the walls the rest.
    let storey = ((tallest as f32 * 0.82) / storeys).clamp(12.0, 44.0);
    let floors = ((tallest as f32 * 0.85 / storey).floor() as i32).clamp(1, f.storeys.max(1) as i32);
    let (ww, wh) = ((storey * 0.34).round().max(3.0), (storey * 0.46).round().max(4.0));
    let mut out = Vec::new();
    // The columns the building really covers (it stands inset in its lot).
    let covered: Vec<i32> = (cx0..=cx1).filter(|&x| top[(x - cx0) as usize] != i32::MAX).collect();
    let (bx0, bx1) = (covered.first().copied().unwrap_or(cx0) as f32, covered.last().copied().unwrap_or(cx1) as f32);
    // Each face: from one corner to the next (inside the building's own
    // columns, a window's width in from each end), bays about a window and a
    // half apart.
    for (a, b) in [(left, front), (front, right)] {
        let (fa, fb) = (a.0.max(bx0) + ww, b.0.min(bx1) - ww);
        let (a, b) = ((fa, a.1 + (b.1 - a.1) * ((fa - a.0) / (b.0 - a.0).max(1.0))), (fb, a.1 + (b.1 - a.1) * ((fb - a.0) / (b.0 - a.0).max(1.0))));
        let span = b.0 - a.0;
        if span < ww * 1.5 {
            continue;
        }
        let slope = (b.1 - a.1) / (b.0 - a.0);
        let bays = ((span / (ww * 2.6)).floor() as i32).max(1);
        for bay in 0..bays {
            let cx = a.0 + span * (bay as f32 + 0.5) / bays as f32;
            for fl in 0..floors {
                let cy = ground(cx) - storey * (fl as f32 + 0.5);
                let (rx0, rx1) = ((cx - ww * 0.5).round() as i32, (cx + ww * 0.5).round() as i32);
                let mut px = Vec::new();
                let (mut ry0, mut ry1) = (i32::MAX, i32::MIN);
                for x in rx0..rx1 {
                    let yc = cy + slope * (x as f32 - cx);
                    let (ya, yb) = ((yc - wh * 0.5).round() as i32, (yc + wh * 0.5).round() as i32);
                    for y in ya..yb {
                        // On the building, with a storey of wall above it
                        // (not in the roof).
                        if own(x, y) && own(x, y - (storey * 0.5) as i32) {
                            px.push((x, y));
                            ry0 = ry0.min(y);
                            ry1 = ry1.max(y + 1);
                        }
                    }
                }
                if px.len() as f32 >= ww * wh * 0.6 {
                    out.push(civic::FirePane { rect: Rect::new(rx0, ry0, rx1, ry1), px });
                }
            }
        }
    }
    out
}

thread_local! {
    /// B123 stage 2: the laid-out panes per burning lot, with the signature
    /// of the depth plane they were found in (a fire repaints every frame and
    /// asks twice, for its box and its draw; the static layer rarely changes).
    static SYNTH: std::cell::RefCell<std::collections::HashMap<(i32, i32, i32, i32, u8), (u64, Vec<civic::FirePane>)>> = Default::default();
}

/// [`synth_panes`], kept while the building's pixels in the depth plane (64
/// samples over its box) and the camera are unchanged.
fn synth_panes_cached(cam: &Camera, depth: &[u16], fw: usize, fh: usize, f: &civic::FireLook) -> Vec<civic::FirePane> {
    let base = f.level as i32 * crate::iso::height_unit();
    let l = cam.project(f.x as f32, (f.y + f.h) as f32, base);
    let r = cam.project((f.x + f.w) as f32, f.y as f32, base);
    let fr = cam.project((f.x + f.w) as f32, (f.y + f.h) as f32, base);
    let mut sig: u64 = 0xcbf2_9ce4_8422_2325 ^ ((cam.ox as u64) << 32 | cam.oy as u32 as u64) ^ (fw as u64) << 48;
    for j in 0..8 {
        for i in 0..8 {
            let x = (l.0 + (r.0 - l.0) * (i as f32 + 0.5) / 8.0) as i32;
            let y = (fr.1 - 400.0 + 400.0 * (j as f32 + 0.5) / 8.0) as i32;
            let d = if x >= 0 && y >= 0 && (x as usize) < fw && (y as usize) < fh { depth.get(y as usize * fw + x as usize).copied().unwrap_or(0) } else { 0 };
            sig = (sig ^ d as u64).wrapping_mul(0x1000_0000_01b3);
        }
    }
    let key = (f.x, f.y, f.w, f.h, f.storeys);
    if let Some(v) = SYNTH.with(|c| c.borrow().get(&key).filter(|e| e.0 == sig).map(|e| e.1.clone())) {
        return v;
    }
    let v = synth_panes(cam, depth, fw, fh, f);
    SYNTH.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 64 {
            c.clear();
        }
        c.insert(key, (sig, v.clone()));
    });
    v
}
