//! B72 (D78): the windows follow the people inside.
//!
//! A lit window used to be a function of the building's *use* and the clock: one
//! share per facade, one hash per pane. Nobody switched a light on. Here every
//! window pane is a small record — where it is on screen, how to colour it, and
//! which of its building's 64 light slots it belongs to — and the sim says which
//! slots are lit (a household at home and awake, a cleaner's floor, a night
//! shift). The scene keeps the panes' current state and repaints only the ones
//! that change, so a whole facade never flips in one frame and a light costs a
//! few dozen pixels, not a static rebuild.
//!
//! [`pane_px`] is the single place a window pixel is coloured: the initial bake
//! calls it with `lit = false` (every pane starts dark), the repaint calls it
//! with the state it is switching to, and the colour it computes is also the
//! "old" value the repaint compares against before it writes a pixel — so a
//! nearer building that has been drawn over a further one's wall is never
//! clobbered.

use crate::framebuffer::Rect;
use crate::palette::{self, pal, Color};

/// The key a building's panes are recorded against: its lot's anchor tile.
/// (A lot's footprint does not move, and two lots never share an anchor.)
pub fn obj_key(x: i32, y: i32) -> u32 {
    ((x as u32 & 0xFFFF) << 16) | (y as u32 & 0xFFFF)
}

/// Light slots per building: one bit each in the sim's `u64` plan. A tower's
/// panes share these, so a floor switches as a floor (which is how offices and
/// apartments read at night).
pub const SLOTS: u32 = 64;

/// How one wall face maps screen pixels to wall coordinates. This mirrors
/// `tex::wall_quad_px` exactly (same rounding, same clamping), because a repaint
/// has to land on the same pixels the bake did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceMap {
    /// x of the normalised left edge (the quad's smaller-x corner).
    pub left: f32,
    /// Width of the face in pixels (>0).
    pub dx: f32,
    /// Top edge y at the left and right corners.
    pub top_l: f32,
    pub top_r: f32,
    /// Height of the face in pixels at the left and right corners.
    pub span_l: f32,
    pub span_r: f32,
    /// The quad was given right-to-left.
    pub flip: bool,
    pub wpx: f32,
    pub hpx: f32,
}

impl FaceMap {
    /// The face's own bounds, for a quick reject.
    pub fn bounds(&self) -> Rect {
        let x0 = self.left.floor() as i32 - 1;
        let x1 = (self.left + self.dx).ceil() as i32 + 1;
        let y0 = (self.top_l.min(self.top_r)).floor() as i32 - 1;
        let y1 = (self.top_l.max(self.top_r) + self.span_l.max(self.span_r)).ceil() as i32 + 1;
        Rect::new(x0, y0, x1, y1)
    }

    /// Wall pixel coordinates of screen pixel `(x, y)`, or `None` when the pixel
    /// is outside the face (as `wall_quad_px` would leave it unwritten).
    pub fn at(&self, x: i32, y: i32) -> Option<(f32, f32)> {
        if self.dx.abs() < 0.5 || self.span_l <= 0.0 {
            return None;
        }
        let t = (x as f32 + 0.5 - self.left) / self.dx;
        if !(0.0..=1.0).contains(&t) {
            return None;
        }
        let yt = self.top_l + (self.top_r - self.top_l) * t;
        let yb = yt + self.span_l + (self.span_r - self.span_l) * t;
        if (y as f32) < (yt - 0.5).ceil() || (y as f32) >= (yb - 0.5).ceil() {
            return None;
        }
        let u = if self.flip { 1.0 - t } else { t };
        let v = ((y as f32 + 0.5 - yt) / (yb - yt).max(0.001)).clamp(0.0, 1.0);
        Some((u * self.wpx, v * self.hpx))
    }

    /// Screen bbox of a grid cell, generous by a pixel on each side.
    fn cell_rect(&self, u0: f32, u1: f32, v0: f32, v1: f32) -> Rect {
        let (t0, t1) = if self.flip { (1.0 - u1, 1.0 - u0) } else { (u0, u1) };
        let x0 = (self.left + t0 * self.dx - 0.5).floor() as i32 - 1;
        let x1 = (self.left + t1 * self.dx - 0.5).ceil() as i32 + 1;
        let mut y0 = f32::MAX;
        let mut y1 = f32::MIN;
        for t in [t0, t1] {
            let yt = self.top_l + (self.top_r - self.top_l) * t;
            let span = self.span_l + (self.span_r - self.span_l) * t;
            y0 = y0.min(yt + v0 * span);
            y1 = y1.max(yt + v1 * span);
        }
        Rect::new(x0, (y0 - 1.0).floor() as i32, x1, (y1 + 1.0).ceil() as i32)
    }
}

/// The window grid on a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grid {
    /// Punched windows on a solid wall (houses, shops, offices' stone).
    Punched {
        floor: f32,
        ww: f32,
        wh: f32,
        top: f32,
        n: f32,
    },
    /// Curtain wall: bays across, floors down.
    Glass { bay: f32, floor: f32 },
}

/// One wall face with windows on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub map: FaceMap,
    /// 0 = the sunlit side, 1 = the shaded one.
    pub side: u8,
    pub grid: Grid,
    /// The wall's own colour (curtain mullions and spandrels are shades of it).
    pub wall: Color,
    /// The building's colour seed, so two houses never share a pattern.
    pub seed: u32,
}

/// One switchable pane.
#[derive(Clone, Debug)]
pub struct Pane {
    pub face: u32,
    pub col: i16,
    pub row: i16,
    pub slot: u8,
    /// How dark it has to be before this one comes on (0..1 of full night):
    /// the dusk switch-on is staggered window by window, never a facade flip.
    pub at: u8,
    pub lit: bool,
    /// B170: the sash as drawn (0 shut, 1 swinging, 2 open, 3 open with the
    /// curtain blown out) and the state it is heading for.
    pub open: u8,
    pub open_to: u8,
    /// B249: the room drawn behind the glass (see [`crate::interiors`]); 0 while
    /// dark or too small for a room.
    pub look: u16,
    /// B72 round 2: the pixels this pane's light spills onto, with what was
    /// there before it was lit (so switching it off is exact). Empty while dark.
    pub spill: Vec<(u32, Color)>,
    /// B269: carried over a repaint elsewhere on its building: still on screen as recorded.
    pub kept: bool,
}

/// What one wall pixel is, as far as the window goes.
#[derive(Clone, Copy, Debug)]
pub enum Hit {
    /// Not part of a window: the wall texture shows.
    Wall,
    /// A window colour (frame, mullion, glass — lit or dark).
    Ink(Color),
    /// The ledge under a window.
    Sill,
    /// A shadow line around a window: the caller shades its own wall colour.
    Dim(f32),
}

/// B81: someone at a lit window. About one lit pane in five has a person in
/// it: a head and shoulders in the pane's light, drawn dark. The flag is a
/// property of the pane (a hash), so nothing changes while the window is lit
/// and a static facade costs nothing per frame.
///
/// B249: the scene no longer draws these (every lit window shows a room from
/// [`crate::interiors`] instead); kept for the B81 tools and tests.
pub fn has_silhouette(h: u32) -> bool {
    (h >> 17) % 100 < 20
}

/// Is the point `(x, y)` (pixels from the pane's top left corner) of a `w` x `h`
/// pane on the person's head or shoulders? `variant` moves them left, centre or
/// right, so a row of windows is not one stamp. Panes under 4 x 6 px are too
/// small to hold a person and always answer no.
pub fn silhouette_hit(x: f32, y: f32, w: f32, h: f32, variant: u32) -> bool {
    if w < 4.0 || h < 6.0 {
        return false;
    }
    let cx = w * (0.5 + [-0.17, 0.0, 0.17][(variant % 3) as usize]);
    let r = (w * 0.20).clamp(1.0, 4.0);
    let (hx, hy) = (x - cx, y - h * 0.40);
    if hx * hx + hy * hy <= r * r + 0.4 {
        return true;
    }
    // Shoulders: below the head, with a gap of a row for the neck.
    y > h * 0.40 + r * 1.15 && (x - cx).abs() <= (w * 0.34).max(1.6)
}

/// The pane's hash: which slot it belongs to, when it comes on, and nothing the
/// city can drift from — same save, same hour, same windows.
pub fn pane_hash(f: &Face, col: i32, row: i32) -> u32 {
    let mut x = (col as u32).wrapping_mul(0x9E37_79B9)
        ^ (row as u32).wrapping_mul(0x85EB_CA6B)
        ^ (f.side as u32).wrapping_mul(0x1234_5677)
        ^ f.seed.wrapping_mul(0x27D4_EB2F);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2545_F491);
    x ^= x >> 13;
    x
}

/// How many storeys a face has, from its own window grid (B240).
pub fn floors_of(f: &Face) -> u32 {
    let floor = match f.grid {
        Grid::Punched { floor, .. } | Grid::Glass { floor, .. } => floor.max(1.0),
    };
    ((f.map.span_l.max(1.0) / floor).round() as u32).clamp(1, SLOTS)
}

/// Which light slot of its building a pane answers to.
///
/// B240: the sim plans window lights **by floor** — `sim::winlights` lays the
/// slots out one group per storey, lets the lower floors fill first, and turns
/// offices off floor by floor after five (and again for the cleaners at night).
/// The renderer used to give each pane a slot from its own hash, which threw
/// that structure away: at dusk a tower became a scatter of gold rectangles of
/// every size instead of lit floors (the owner, 2026-11-19: "you can't even tell what
/// is a building any more"). A pane now takes the slot group of its own floor,
/// with a little variation inside the group, so a floor reads as a floor.
pub fn slot_of(f: &Face, col: i32, row: i32) -> u8 {
    let floors = floors_of(f);
    let per = (SLOTS / floors).max(1);
    // Rows are counted down from the top of the face; the sim counts floors up
    // from the street (its lower floors are the let ones).
    let from_bottom = (floors as i32 - 1 - row).clamp(0, floors as i32 - 1) as u32;
    let within = pane_hash(f, col, row) % per;
    (from_bottom * per + within).min(SLOTS - 1) as u8
}

/// The night level (0..1) at which a pane's own light comes on: spread over the
/// dusk, with most of the city lit by the time it is properly dark.
pub fn turn_on(f: &Face, col: i32, row: i32) -> u8 {
    ((pane_hash(f, col, row) >> 8) & 0xFF) as u8
}

impl Face {
    /// Is the pane at this wall pixel lit, given the building's lights and the
    /// night's own darkness?
    pub fn pane_lit(&self, lights: u64, night: f32, col: i32, row: i32) -> bool {
        let slot = slot_of(self, col, row);
        if (lights >> slot) & 1 == 0 {
            return false;
        }
        let at = turn_on(self, col, row) as f32 / 255.0;
        night >= 0.02 + 0.62 * at
    }

    /// The screen bbox of one pane's grid cell.
    pub fn cell_rect(&self, col: i32, row: i32) -> Rect {
        let (u0, u1, v0, v1) = self.cell_span(col, row);
        self.map.cell_rect(u0, u1, v0, v1)
    }

    /// Which grid cell a wall pixel belongs to.
    pub fn cell_of(&self, up: f32, vp: f32) -> (i32, i32) {
        self.cell_at(up, vp)
    }

    /// The cell's grid index at a wall pixel.
    fn cell_at(&self, up: f32, vp: f32) -> (i32, i32) {
        match self.grid {
            Grid::Punched { floor, .. } => {
                let col_pitch = self.map.wpx / self.grid_cols();
                ((up / col_pitch).floor() as i32, (vp / floor).floor() as i32)
            }
            Grid::Glass { bay, floor } => ((up / bay).floor() as i32, (vp / floor).floor() as i32),
        }
    }

    fn grid_cols(&self) -> f32 {
        match self.grid {
            Grid::Punched { n, .. } => n.max(1.0),
            Grid::Glass { .. } => 1.0,
        }
    }

    /// The u/v extents of one cell, for the repaint's iteration.
    fn cell_span(&self, col: i32, row: i32) -> (f32, f32, f32, f32) {
        match self.grid {
            Grid::Punched { floor, ww, wh, top, .. } => {
                let col_pitch = self.map.wpx / self.grid_cols();
                let u0 = col as f32 * col_pitch;
                let v0 = row as f32 * floor;
                (u0 / self.map.wpx, (u0 + ww) / self.map.wpx, (v0 + top) / self.map.hpx, (v0 + top + wh) / self.map.hpx)
            }
            Grid::Glass { bay, floor } => {
                let u0 = col as f32 * bay;
                let v0 = row as f32 * floor;
                (u0 / self.map.wpx, (u0 + bay) / self.map.wpx, v0 / self.map.hpx, (v0 + floor) / self.map.hpx)
            }
        }
    }

    /// Every pane on this face.
    pub fn panes(&self) -> Vec<(i16, i16)> {
        let mut out = Vec::new();
        match self.grid {
            Grid::Punched { floor, wh, top, .. } => {
                let cols = self.grid_cols() as i32;
                let rows = (self.map.hpx / floor) as i32;
                for row in 0..rows {
                    // A row whose window starts past the top of the wall is not
                    // drawn at all; one that runs past it is cut by the wall
                    // (which is what the bake does).
                    let v0 = row as f32 * floor + top;
                    if v0 >= self.map.hpx {
                        continue;
                    }
                    for col in 0..cols {
                        if self.map.wpx / self.grid_cols() < 6.0 {
                            continue;
                        }
                        out.push((col as i16, row as i16));
                    }
                }
            }
            Grid::Glass { bay, floor } => {
                let cols = (self.map.wpx / bay) as i32;
                let rows = (self.map.hpx / floor) as i32;
                for row in 0..rows {
                    for col in 0..cols {
                        out.push((col as i16, row as i16));
                    }
                }
            }
        }
        out
    }

    /// Repaint one pane: `put` is called for every screen pixel the pane owns,
    /// with the colour it should have. Returns the pane's screen bounds.
    pub fn paint_pane<F>(&self, col: i32, row: i32, lit: bool, mut put: F) -> Rect
    where
        F: FnMut(i32, i32, Color),
    {
        let (u0, u1, v0, v1) = self.cell_span(col, row);
        let r = self.map.cell_rect(u0, u1, v0, v1).intersect(&self.map.bounds());
        if r.is_empty() {
            return r;
        }
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let Some((up, vp)) = self.map.at(x, y) else {
                    continue;
                };
                if self.cell_at(up, vp) != (col, row) {
                    continue;
                }
                if let Hit::Ink(c) = self.pane_px_at(up, vp, lit, col, row) {
                    put(x, y, c);
                }
            }
        }
        r
    }

    /// B81: where a wall point lies inside its window glass (pixels from the
    /// glass's top left, and the glass's size), for a punched-window face.
    fn window_local(&self, up: f32, vp: f32, col: i32) -> Option<(f32, f32, f32, f32)> {
        if let Grid::Punched { floor, ww, wh, top, .. } = self.grid {
            let col_pitch = self.map.wpx / self.grid_cols();
            let x0 = col as f32 * col_pitch + (col_pitch - ww) * 0.5;
            let row = (vp / floor).floor();
            let y0 = row * floor + top;
            // Inside the frame (one pixel of it all round).
            let (fx, fy) = (up - x0 - 1.0, vp - y0 - 1.0);
            if fx >= 0.0 && fy >= 0.0 {
                return Some((fx, fy, ww - 2.0, wh - 2.0));
            }
        }
        None
    }

    /// `pane_px` for the pane at `(col, row)`: a lit pane may have a person in it
    /// (B81), drawn as a dark head and shoulders in the glass.
    pub fn pane_px_at(&self, up: f32, vp: f32, lit: bool, col: i32, row: i32) -> Hit {
        self.pane_px_state(up, vp, lit, 0, 0, col, row)
    }

    /// B249: the glass of one pane for its room: screen x of its cell, and the
    /// glass's width and height in pixels.
    pub fn glass_size(&self, col: i32, row: i32) -> (i32, i32, i32) {
        let x0 = self.cell_rect(col, row).x0 + 1;
        match self.grid {
            Grid::Punched { ww, wh, .. } => (x0, (ww - 2.0).floor() as i32, (wh - 2.0).floor() as i32),
            Grid::Glass { bay, floor } => (x0, (bay - 1.6).floor() as i32, (floor - 3.0).floor() as i32),
        }
    }

    /// B249: where a wall point lies in its pane's glass, for either grid.
    fn glass_local(&self, up: f32, vp: f32, col: i32) -> Option<(i32, i32, i32, i32)> {
        match self.grid {
            Grid::Punched { .. } => self
                .window_local(up, vp, col)
                .map(|(fx, fy, w, h)| (fx.floor() as i32, fy.floor() as i32, w.floor() as i32, h.floor() as i32)),
            Grid::Glass { bay, floor } => {
                let cu = up % bay - 1.6;
                let cv = vp % floor - 2.0;
                if cu < 0.0 || cv < 0.0 {
                    return None;
                }
                Some((cu.floor() as i32, cv.floor() as i32, (bay - 1.6).floor() as i32, (floor - 3.0).floor() as i32))
            }
        }
    }

    /// B170: `pane_px_at` with the sash's state (0 shut, 1 swinging, 2 open,
    /// 3 open with the curtain blown out). Only a punched window can open.
    pub fn pane_px_state(&self, up: f32, vp: f32, lit: bool, open: u8, look: u16, col: i32, row: i32) -> Hit {
        let hit = self.pane_px(up, vp, lit);
        if open > 0 {
            if let (Hit::Ink(_), Some((fx, fy, w, h))) = (hit, self.window_local(up, vp, col)) {
                if fx < w && fy < h && w >= 3.0 && h >= 4.0 {
                    let ph = pane_hash(self, col, row);
                    let shade = if self.side == 0 { 0.98 } else { 0.74 };
                    let base = if lit {
                        lit_px(ph, (fy + 1.0) / (h + 2.0))
                    } else {
                        palette::shade(pal::WINDOW_DARK, shade + 0.06)
                    };
                    return Hit::Ink(open_glass_px(fx, fy, w, h, ph, open, lit, base));
                }
            }
        }
        if !lit {
            return hit;
        }
        // B249: the room behind the glass (B81's one standing figure is gone).
        if let (Hit::Ink(c), true) = (hit, look != 0) {
            if let Some((fx, fy, ww, wh)) = self.glass_local(up, vp, col) {
                let ph = pane_hash(self, col, row);
                // Only the glass itself: a mullion or a reveal stays in front of the room.
                if fx < ww && fy < wh && c == lit_px(ph, 0.0) {
                    return Hit::Ink(crate::interiors::px(look, fx, fy, ww, wh, c, ph));
                }
            }
        }
        hit
    }

    /// One window pixel: the single source of truth for a pane's colour.
    pub fn pane_px(&self, up: f32, vp: f32, lit: bool) -> Hit {
        let shade = if self.side == 0 { 0.98 } else { 0.74 };
        match self.grid {
            Grid::Punched { floor, ww, wh, top, .. } => {
                let col_pitch = self.map.wpx / self.grid_cols();
                let col = (up / col_pitch).floor();
                let cu = up - col * col_pitch;
                let x0 = (col_pitch - ww) * 0.5;
                let row = (vp / floor).floor();
                let cv = vp - row * floor;
                let in_x = cu >= x0 && cu < x0 + ww;
                let in_y = cv >= top && cv < top + wh;
                if in_x && in_y {
                    let fx = cu - x0;
                    let fy = cv - top;
                    let frame = fx < 1.0 || fx > ww - 2.0 || fy < 1.0 || fy > wh - 2.0;
                    if frame {
                        return Hit::Ink(palette::shade(pal::DOOR, shade * 0.9));
                    }
                    if (fx - ww * 0.5).abs() < 0.6 {
                        return Hit::Ink(palette::shade(pal::DOOR, shade * 0.85));
                    }
                    let c = if lit {
                        lit_px(pane_hash(self, col as i32, row as i32), fy / wh)
                    } else if fy < wh * 0.35 && fx > ww * 0.25 {
                        palette::mix(pal::WINDOW_DARK, pal::STYLE_GLASS, 0.55)
                    } else {
                        palette::shade(pal::WINDOW_DARK, shade + 0.06)
                    };
                    return Hit::Ink(c);
                }
                if in_x {
                    if (cv - (top + wh)).abs() < 1.0 {
                        return Hit::Sill;
                    }
                    if (cv - (top + wh + 1.0)).abs() < 0.6 {
                        return Hit::Dim(0.80);
                    }
                    if (cv - (top - 1.0)).abs() < 0.6 {
                        return Hit::Dim(0.86);
                    }
                }
                Hit::Wall
            }
            Grid::Glass { bay, floor } => {
                let cu = up % bay;
                let cv = vp % floor;
                let base = self.wall;
                if cu < 1.0 || cv < 1.0 {
                    return Hit::Ink(palette::shade(base, 0.62));
                }
                if cv > floor - 2.0 {
                    return Hit::Ink(palette::shade(base, 0.80));
                }
                let t = cv / floor;
                let streak = ((up * 0.5 + vp * 1.6) % 34.0) < 3.0;
                let mut pane = palette::mix(
                    palette::shade(base, 0.92),
                    palette::mix(palette::shade(base, 1.12), pal::SKY_HORIZON, 0.26),
                    t * 0.9,
                );
                if streak {
                    pane = palette::mix(pane, pal::SKY_HORIZON, 0.22);
                }
                if lit {
                    let bay_i = (up / bay).floor() as i32;
                    let floor_i = (vp / floor).floor() as i32;
                    // A pane off the corner of the bay (a reveal) is a touch dimmer.
                    let reveal = cu < 1.6 || cv < 2.0;
                    let c = lit_px(pane_hash(self, bay_i, floor_i), cv / floor);
                    return Hit::Ink(if reveal { palette::shade(c, 0.88) } else { c });
                }
                Hit::Ink(pane)
            }
        }
    }
}

/// B170: one pixel of an open window's glass, `(fx, fy)` from the glass's top
/// left in a `w` x `h` pane. `base` is the colour a shut pane shows there (dark
/// glass by day, the room's light at night).
///
/// A casement window is swung in: its sash is a pale sliver down the hinge side
/// (state 1: wide, the pane still turning), the rest is a dark gap into the room
/// with a curtain hung down the far side. In a wind (state 3) the curtain is
/// pushed out into the gap and lifts at its hem. At night the gap is the room's
/// own light and the curtain is lit by it.
pub fn open_glass_px(fx: f32, fy: f32, w: f32, h: f32, hash: u32, state: u8, lit: bool, base: Color) -> Color {
    let hinge_left = (hash >> 5) & 1 == 0;
    let u = if hinge_left { fx } else { w - 1.0 - fx };
    // B240 (T142): by day an open window is a *subtle* change to the shut one, never
    // a pale block: the swung leaf is the same glass catching a little more light,
    // the opening is the glass a shade darker (the room behind), and the curtain is
    // a muted strip of its colour in that shadow. At a window or two pixels wide a
    // cream sash and a pastel curtain used to read as a gold patch on the facade.
    if !lit {
        let sash = if state == 1 { (w * 0.5).round().max(2.0) } else { 1.0 };
        if u < sash {
            return if state == 1 {
                palette::shade(base, 1.10)
            } else {
                palette::mix(base, palette::rgb(0xDC, 0xD4, 0xC0), 0.30)
            };
        }
        if state == 1 {
            return base;
        }
        let gap = palette::shade(base, 0.62);
        let from_far = if hinge_left { w - 1.0 - fx } else { fx };
        let blown = state >= 3;
        let t = (fy / (h * 0.8)).clamp(0.0, 1.0);
        let cw = (w * 0.30).round().max(1.0) + if blown { (w * 0.22 * t * t).ceil() } else { 0.0 };
        let hem = h * if blown { 0.74 } else { 0.84 };
        if from_far < cw && fy < hem {
            const CURT: [(u8, u8, u8); 4] = [(0xE6, 0xDA, 0xBE), (0xA8, 0xC2, 0xDA), (0xD8, 0xA6, 0xA4), (0xB4, 0xC8, 0xA6)];
            let (r, g, b) = CURT[((hash >> 9) & 3) as usize];
            return palette::mix(palette::rgb(r, g, b), gap, 0.62);
        }
        return gap;
    }
    let sash = if state == 1 { (w * 0.5).round().max(2.0) } else { (w * 0.22).round().max(1.0) };
    // By night the leaf is the dark frame against the lit room.
    let sash_c = palette::shade(pal::DOOR, 0.9);
    if u < sash {
        // The swung leaf: its outer edge a touch lighter than the rest.
        return if u >= sash - 1.0 && state != 1 { palette::shade(sash_c, 1.15) } else { sash_c };
    }
    if state == 1 {
        // Still turning: the glass beyond the leaf is the shut pane's.
        return base;
    }
    let gap = palette::shade(base, 0.82);
    // The curtain hangs on the side away from the hinge.
    let from_far = if hinge_left { w - 1.0 - fx } else { fx };
    let blown = state >= 3;
    let t = (fy / (h * 0.8)).clamp(0.0, 1.0);
    let cw = (w * 0.38).round().max(1.0) + if blown { (w * 0.30 * t * t).ceil() } else { 0.0 };
    let hem = h * if blown { 0.74 } else { 0.84 };
    if from_far < cw && fy < hem {
        const CURT: [(u8, u8, u8); 4] = [(0xE6, 0xDA, 0xBE), (0xA8, 0xC2, 0xDA), (0xD8, 0xA6, 0xA4), (0xB4, 0xC8, 0xA6)];
        let (r, g, b) = CURT[((hash >> 9) & 3) as usize];
        let c = palette::mix(palette::rgb(r, g, b), base, 0.45);
        // A fold: the edge toward the room is a shade darker; the hem a shade more.
        let fold = from_far >= cw - 1.0 && cw >= 2.0;
        let c = if fold { palette::shade(c, 0.86) } else { c };
        return if fy >= hem - 1.0 { palette::shade(c, 0.84) } else { c };
    }
    gap
}

/// A window pane on a pre-rendered kit sprite, in screen space.
#[derive(Clone, Debug, Default)]
pub struct KitPane {
    /// Index into the scene's sprite list (to restore the dark pane).
    pub spr: u32,
    /// Where the sprite's pixel (0, 0) sits on screen.
    pub ox: i16,
    pub oy: i16,
    /// The pane's glass pixels, in sprite coordinates.
    pub px: Vec<(i16, i16)>,
    /// Warm tungsten or cool LED.
    pub warm: bool,
    pub slot: u8,
    /// Night level at which it comes on (0..255).
    pub at: u8,
    pub lit: bool,
    /// B240: the storey this window is on and the building's storey count (1 =
    /// the painter did not say).
    pub floor: u8,
    pub floors: u8,
    /// B240 r2: the painter keys its building was drawn with, by screen column
    /// (`x0..x1`, key): a lot is painted in column slices, each at its own
    /// diagonal (B100). A screen pixel is still this pane's only while the
    /// static depth there holds its column's key: a nearer building drawn over
    /// it writes its own. The colour test alone let a farther tower's light onto
    /// the nearer tower's dark wall (the same navy). Empty = no test.
    pub zcols: std::sync::Arc<[(i32, i32, u16)]>,
    /// B170: one kit pane is a column of windows. `segs` lists the window-sized
    /// runs in it (y0, y1, x0, x1 in sprite pixels, at most 8); each may stand
    /// open on its own. `open` / `open_to` hold a 4-bit sash state per run (see
    /// [`Pane::open`]).
    pub segs: Vec<Seg>,
    /// Which window each glass pixel belongs to (255 = none).
    pub seg_of: Vec<u8>,
    pub open: u32,
    pub open_to: u32,
    /// B249: the windows as rooms (see [`rooms_of`]), which glass pixel is in
    /// which (255 = none), and the room drawn behind each (see [`Pane::look`]).
    pub rooms: Vec<Seg>,
    pub room_of: Vec<u8>,
    pub looks: [u16; 8],
    /// See [`Pane::spill`].
    pub spill: Vec<(u32, Color)>,
    /// Its place in the sprite's list (B269).
    pub idx: u16,
    /// See [`Pane::kept`].
    pub kept: bool,
}

impl KitPane {
    /// The pane's screen bounds.
    pub fn rect(&self) -> Rect {
        let mut r = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for (x, y) in &self.px {
            let sx = self.ox as i32 + *x as i32;
            let sy = self.oy as i32 + *y as i32;
            r = r.union(&Rect::new(sx, sy, sx + 1, sy + 1));
        }
        if r.x1 <= r.x0 {
            Rect::new(0, 0, 0, 0)
        } else {
            r
        }
    }

    /// B240 r2: the painter key this pane's building left at screen column
    /// `x`, or `None` when the pane carries no keys (no test).
    #[inline]
    pub fn zkey_at(&self, x: i32) -> Option<u16> {
        self.zcols.iter().find(|c| x >= c.0 && x < c.1).map(|c| c.2)
    }

    /// B240 r2: is the static pixel `(x, y)` still this pane's (see `zcols`)?
    #[inline]
    pub fn owns(&self, depth: Option<&[u16]>, w: usize, x: i32, y: i32) -> bool {
        let Some(d) = depth else { return true };
        if self.zcols.is_empty() {
            return true;
        }
        if x < 0 || y < 0 || x as usize >= w {
            return false;
        }
        let i = y as usize * w + x as usize;
        i < d.len() && self.zkey_at(x) == Some(d[i])
    }

    /// B170: can any window in this pane open?
    pub fn can_open(&self) -> bool {
        !self.segs.is_empty()
    }

    /// B170: the bit of the building's slot mask that decides run `k`.
    pub fn open_slot(&self, k: usize) -> u32 {
        (self.slot as u32 + 23 * k as u32 + 3) & (SLOTS - 1)
    }

    /// Is it lit now? `lights` is its building's slot mask, `night` the sky's
    /// own darkness.
    pub fn want(&self, lights: u64, night: f32) -> bool {
        if (lights >> self.slot) & 1 == 0 {
            return false;
        }
        night >= 0.02 + 0.62 * (self.at as f32 / 255.0)
    }
}

/// One building's windows: the faces (engine art), the panes on them, and the
/// panes of its kit sprite.
#[derive(Default, Debug)]
pub struct ObjWin {
    pub key: u32,
    /// Which of the 64 slots are lit (from the people inside).
    pub lights: u64,
    /// B170: which of the slots stand open (from the sim and the weather).
    pub open_mask: u64,
    pub faces: Vec<Face>,
    pub panes: Vec<Pane>,
    pub kit: Vec<KitPane>,
    /// Repaint every pane of this building on the next refresh (its art was
    /// just re-drawn and the panes' recorded state cannot be trusted).
    pub force: bool,
    /// B269: every pane has been painted once since its building was recorded (a full raster leaves unlit
    /// panes as the sprite has them): only then may panes be carried over a repaint elsewhere.
    pub painted: bool,
    /// Did the sim send lights for this building? (The horizon belt has no lots,
    /// so it gets a synthetic plan instead.)
    pub planned: bool,
    /// B249: what the building is used for, as its windows' rooms read it, and
    /// whether that has been looked up yet.
    pub use_: crate::interiors::Use,
    pub use_known: bool,
}

/// A building's windows before its art was repainted (B269).
#[derive(Default, Debug)]
pub struct Old {
    faces: Vec<Face>,
    panes: Vec<Pane>,
    pub kit: Vec<KitPane>,
    /// The panes are on screen as recorded.
    pub painted: bool,
}

/// Does `r`, with its spill of light (3 rows) and a pixel around it, miss every rectangle?
pub fn clear_of(r: &Rect, rects: &[Rect]) -> bool {
    let r = r.expanded(6);
    !rects.iter().any(|q| q.intersects(&r))
}

/// Every building's windows, keyed by lot anchor.
#[derive(Default, Debug)]
pub struct Field {
    pub objs: Vec<ObjWin>,
    index: std::collections::HashMap<u32, u32>,
    /// B72: panes actually switched since the scene was built (tools).
    pub switches: u64,
}

impl Field {
    /// B84: the bytes this field holds (its buildings, their faces, panes and
    /// kit panes, and the key index).
    pub fn bytes(&self) -> usize {
        let mut n = self.objs.capacity() * std::mem::size_of::<ObjWin>();
        n += self.index.capacity() * (std::mem::size_of::<u32>() * 2 + 1);
        for o in &self.objs {
            n += o.faces.capacity() * std::mem::size_of::<Face>()
                + o.panes.capacity() * std::mem::size_of::<Pane>()
                + o.kit.capacity() * std::mem::size_of::<KitPane>();
            for p in &o.panes {
                n += p.spill.capacity() * std::mem::size_of::<(u32, Color)>();
            }
            for k in &o.kit {
                n += k.room_of.capacity() + k.rooms.iter().map(|r| std::mem::size_of::<Seg>() + (r.top.capacity() + r.bot.capacity()) * 2).sum::<usize>();
                n += k.px.capacity() * std::mem::size_of::<(i16, i16)>()
                    + k.spill.capacity() * std::mem::size_of::<(u32, Color)>();
            }
        }
        n
    }

    pub fn clear(&mut self) {
        self.objs.clear();
        self.index.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.objs.is_empty()
    }

    fn slot_for(&mut self, key: u32) -> usize {
        if let Some(&i) = self.index.get(&key) {
            return i as usize;
        }
        let i = self.objs.len() as u32;
        self.objs.push(ObjWin {
            key,
            ..Default::default()
        });
        self.index.insert(key, i);
        i as usize
    }

    /// Forget one building's windows (its art is about to be redrawn).
    pub fn forget(&mut self, key: u32) {
        let Some(&i) = self.index.get(&key) else {
            return;
        };
        let o = &mut self.objs[i as usize];
        o.faces.clear();
        o.panes.clear();
        o.kit.clear();
        o.force = true;
    }

    /// B269: forget a building whose art was repainted in part. The panes it had are returned for
    /// [`Field::keep`].
    pub fn forget_for_repaint(&mut self, key: u32) -> Option<Old> {
        let &i = self.index.get(&key)?;
        let o = &mut self.objs[i as usize];
        // (a building still waiting for its repaint has panes that were never painted as recorded)
        let waiting = std::mem::replace(&mut o.force, true);
        Some(Old {
            faces: std::mem::take(&mut o.faces),
            panes: std::mem::take(&mut o.panes),
            kit: std::mem::take(&mut o.kit),
            painted: !waiting && o.painted,
        })
    }

    /// B269: the engine panes of `key` clear of the repainted `rects` are still on screen as they were
    /// in `old`: they need no repaint.
    pub fn keep(&mut self, key: u32, old: &Old, rects: &[Rect]) {
        let Some(&i) = self.index.get(&key) else { return };
        if !old.painted {
            return;
        }
        let o = &mut self.objs[i as usize];
        let was: std::collections::HashMap<(u32, i16, i16), usize> = old.panes.iter().enumerate().map(|(n, p)| ((p.face, p.col, p.row), n)).collect();
        for p in o.panes.iter_mut() {
            let face = &o.faces[p.face as usize];
            if old.faces.get(p.face as usize) != Some(face) {
                continue;
            }
            if clear_of(&face.cell_rect(p.col as i32, p.row as i32), rects) {
                if let Some(&n) = was.get(&(p.face, p.col, p.row)) {
                    let q = &old.panes[n];
                    (p.lit, p.open, p.open_to, p.kept) = (q.lit, q.open, q.open_to, true);
                    // B249: and the room it shows (or the kept pane repaints).
                    p.look = q.look;
                    p.spill = q.spill.clone();
                }
            }
        }
    }

    /// B161: the screen box of every window pane of one building (the fire
    /// layer burns the building's own windows).
    pub fn rects_of(&self, key: u32) -> Vec<Rect> {
        self.glass_of(key).into_iter().map(|(r, _)| r).collect()
    }

    /// B161: each window pane of one building as screen pixels (the fire
    /// burns the exact glass). A building drawn from a kit sprite gives its
    /// sprite's panes. B247: one the engine drew (its walls and windows
    /// painted face by face: most of the bigger lots) gives its faces' panes,
    /// each its window cell on the wall. Only kit panes were read before, so
    /// such a building had no windows to burn or light (seed 7: 955 panes for
    /// about 690 lots; 1 of 72 3x3 lots had any).
    pub fn glass_of(&self, key: u32) -> Vec<(Rect, Vec<(i32, i32)>)> {
        let Some(&i) = self.index.get(&key) else { return Vec::new() };
        let o = &self.objs[i as usize];
        let kit: Vec<(Rect, Vec<(i32, i32)>)> = o
            .kit
            .iter()
            .filter(|k| !k.px.is_empty())
            .map(|k| {
                let px: Vec<(i32, i32)> = k.px.iter().map(|&(x, y)| (k.ox as i32 + x as i32, k.oy as i32 + y as i32)).collect();
                (k.rect(), px)
            })
            .filter(|(r, _)| !r.is_empty())
            .collect();
        if !kit.is_empty() {
            return kit;
        }
        o.panes
            .iter()
            .filter_map(|p| {
                let face = o.faces.get(p.face as usize)?;
                let r = face.cell_rect(p.col as i32, p.row as i32);
                if r.is_empty() {
                    return None;
                }
                let px: Vec<(i32, i32)> = (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| (x, y))).collect();
                Some((r, px))
            })
            .collect()
    }

    pub fn lights(&self, key: u32) -> u64 {
        self.index
            .get(&key)
            .map(|&i| self.objs[i as usize].lights)
            .unwrap_or(0)
    }

    /// Add the faces a redraw recorded, with one pane per window.
    ///
    /// The slot is the pane's **position in the face's grid**, not a hash of it:
    /// panes are walked row by row, so consecutive slots are a row of windows —
    /// a storey. The sim's offices and flats let whole floors, and this is what
    /// makes that read as a floor of light rather than confetti.
    pub fn add_faces(&mut self, faces: Vec<(u32, Face)>) {
        for (key, face) in faces {
            let i = self.slot_for(key);
            let o = &mut self.objs[i];
            let fi = o.faces.len() as u32;
            for (col, row) in face.panes() {
                let (c, r) = (col as i32, row as i32);
                let n = o.panes.len() as u32;
                o.panes.push(Pane {
                    face: fi,
                    col,
                    row,
                    slot: (n % SLOTS) as u8,
                    at: turn_on(&face, c, r),
                    lit: false,
                    open: 0,
                    open_to: 0,
                    look: 0,
                    spill: Vec::new(),
                    kept: false,
                });
            }
            o.faces.push(face);
        }
    }

    /// Record one kit pane against its building.
    pub fn add_kit(&mut self, key: u32, p: KitPane) {
        let i = self.slot_for(key);
        self.objs[i].kit.push(p);
    }

    /// Set a building's lights; true when they changed (a building that was
    /// running on the belt's synthetic plan counts as changed even when the sim
    /// says "nobody in": it has to stop pretending to be lit).
    pub fn set_lights(&mut self, key: u32, lights: u64) -> bool {
        let i = self.slot_for(key);
        let o = &mut self.objs[i];
        let changed = !o.planned || o.lights != lights;
        o.planned = true;
        o.lights = lights;
        changed
    }

    /// B170: set a building's open-window mask; true when it changed.
    pub fn set_open(&mut self, key: u32, mask: u64) -> bool {
        let i = self.slot_for(key);
        let o = &mut self.objs[i];
        let changed = o.open_mask != mask;
        o.open_mask = mask;
        changed
    }

    /// Number of switchable panes (tools, handbacks).
    /// One more pane switched (a light on or off).
    pub fn count_switch(&mut self) {
        self.switches += 1;
    }

    pub fn pane_count(&self) -> usize {
        self.objs
            .iter()
            .map(|o| o.panes.len() + o.kit.len())
            .sum()
    }

    /// Pixels a pane's cell covers, for the handbacks' "cheap" claim.
    pub fn lit_count(&self) -> usize {
        self.objs
            .iter()
            .map(|o| {
                o.panes.iter().filter(|p| p.lit).count() + o.kit.iter().filter(|p| p.lit).count()
            })
            .sum()
    }
}

/// B165: what a lit pane looks like at night. Every pane has its own light: a
/// tone out of a small believable family (tungsten amber, warm white, a dim
/// orange lamp, and now and then the cool flicker of a TV or an office
/// panel), its own level, and often a blind or curtain drawn over the top of
/// the glass. The same hash always gives the same pane, so nothing shimmers.
pub fn lit_tone(h: u32) -> (Color, f32, bool) {
    let r = ((h >> 4) & 0xFF) as f32 / 255.0;
    let base = if r < 0.30 {
        palette::rgb(0xF0, 0xAA, 0x55)
    } else if r < 0.62 {
        palette::rgb(0xF6, 0xC8, 0x77)
    } else if r < 0.78 {
        palette::rgb(0xEE, 0xCF, 0x92)
    } else if r < 0.97 {
        palette::rgb(0xD4, 0x88, 0x42)
    } else {
        palette::rgb(0x86, 0xAE, 0xDA)
    };
    let level = 0.52 + 0.30 * ((h >> 12) & 0xFF) as f32 / 255.0;
    let blind = (h >> 20) & 3 == 0;
    (base, level, blind)
}

/// B165: one lit-glass pixel for `lit_tone`'s pane; `v` is how far down the
/// glass it is (0 top, 1 sill).
pub fn lit_px(h: u32, _v: f32) -> Color {
    // B165 r2: one flat colour per pane. A lit window is a clean rectangle in
    // the facade's own grid; a gradient or a blind drawn over its top made it
    // read as a ragged patch.
    let (base, level, _blind) = lit_tone(h);
    palette::shade(base, level)
}

/// B72 round 2: the horizon belt's own lights. The far towers are not lots and
/// have nobody in them, but a city's edge still glows in the evening and thins
/// out overnight — so each of their slots comes on at its own hour after work
/// and goes off at its own hour after that, a few panes at a time.
pub fn belt_lights(key: u32, hour: f32) -> u64 {
    let h = if hour < 12.0 { hour + 24.0 } else { hour };
    let mut bits = 0u64;
    for j in 0..SLOTS {
        let a = hash01(key ^ 0x51FE, j);
        let on = 16.4 + 4.2 * a;
        let len = 1.4 + 6.0 * hash01(key ^ 0x9A31, j);
        if (h as f64) >= on as f64 && (h as f64) < (on + len) as f64 {
            bits |= 1 << j;
        }
    }
    bits
}

fn hash01(a: u32, b: u32) -> f32 {
    let mut x = a ^ b.wrapping_mul(0x9E37_79B9);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2545_F491);
    x ^= x >> 13;
    (x & 0xFFFF) as f32 / 65535.0
}

/// The sky's own darkness as a 0..1 switch-on scale.
///
/// B240 (T142): the sky's `window_glow` is already 0.3 with the sun 18 degrees
/// up (a November mid-afternoon), and the old curve (from 0.10) had four panes
/// in ten of every occupied room lit in broad daylight: gold blocks over the
/// glass towers. A room light shows from outside only once the day is dim, so
/// the first windows come on with the sun about 7 degrees up (glow 0.60), half
/// the eligible ones by sunset's last degrees, all of them by dusk (glow 0.94).
pub const WINDOW_GLOW_ON: f32 = 0.60;

pub fn night_of(glow: f32) -> f32 {
    ((glow - WINDOW_GLOW_ON) / 0.34).clamp(0.0, 1.0)
}

/// The slot a kit pane answers to: its position in the sprite's pane list, which
/// is the order the art paints them in (row by row), so a row of windows shares
/// a slot — a storey, as the sim's own floors are.
pub fn kit_slot(index: u32, _key: u32) -> u8 {
    (index % SLOTS) as u8
}

/// B240: the light slot of a kit pane, laid out the way the sim plans its
/// lights — one group of slots per storey, the lower floors first — so a floor
/// comes on as a floor instead of a scatter of gold panes. `floors <= 1` means
/// the painter did not say which storey the window is on, and the pane keeps the
/// old list order.
pub fn kit_slot_floor(floor: u8, floors: u8, index: u32, key: u32, x: i32, y: i32) -> u8 {
    if floors <= 1 {
        return kit_slot(index, key);
    }
    let floors = floors as u32;
    let per = (SLOTS / floors).max(1);
    let f = (floor as u32).min(floors - 1);
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9)
        ^ (y as u32).wrapping_mul(0x85EB_CA6B)
        ^ key.wrapping_mul(0x27D4_EB2F);
    h ^= h >> 15;
    (f * per + h % per).min(SLOTS - 1) as u8
}

/// When a kit pane comes on, in the same 0..255 scale as an engine pane.
pub fn kit_at(key: u32, x: i32, y: i32) -> u8 {
    let mut h = (x as u32).wrapping_mul(0x85EB_CA6B)
        ^ (y as u32).wrapping_mul(0x27D4_EB2F)
        ^ key.wrapping_mul(0x9E37_79B9);
    h ^= h >> 13;
    h = h.wrapping_mul(0x2545_F491);
    h ^= h >> 15;
    ((h >> 8) & 0xFF) as u8
}

#[cfg(test)]
mod b165_tests {
    use super::*;

    #[test]
    fn lit_windows_are_a_warm_mix_not_a_cream_slab() {
        let (mut cool, mut dim, mut n) = (0, 0, 0);
        let mut distinct = std::collections::HashSet::new();
        for h in 0..4000u32 {
            let h = h.wrapping_mul(0x9E37_79B1) ^ (h >> 7);
            let c = lit_px(h, 0.3);
            n += 1;
            let (r, b) = (palette::r(c) as i32, palette::b(c) as i32);
            if b > r {
                cool += 1;
            }
            if r < 0xE0 {
                dim += 1;
            }
            assert!(r <= 0xF2, "no pane is the old full-bright cream: {r:#x}");
            distinct.insert(c);
        }
        assert!(cool * 100 / n <= 12, "cool TV lights are rare: {cool}/{n}");
        assert!(dim * 100 / n >= 50, "most panes are below full glare: {dim}/{n}");
        assert!(distinct.len() > 40, "panes differ: {}", distinct.len());
    }
}

#[cfg(test)]
mod b269_tests {
    use super::*;

    #[test]
    fn panes_are_carried_over_only_after_a_whole_repaint_and_only_clear_of_the_rectangles() {
        let mut f = Field::default();
        f.add_kit(7, KitPane { lit: true, ..Default::default() });
        assert!(!f.forget_for_repaint(7).expect("known").painted, "never painted");
        f.add_kit(7, KitPane::default());
        let o = &mut f.objs[0];
        assert!(o.force);
        (o.force, o.painted) = (false, true);
        let old = f.forget_for_repaint(7).expect("known");
        assert!(old.painted);
        assert_eq!(old.kit.len(), 1);
        assert!(f.objs[0].force && f.objs[0].kit.is_empty());
        assert!(!f.forget_for_repaint(7).expect("known").painted, "its repaint is still to come");
        assert!(f.forget_for_repaint(8).is_none());
        let r = Rect::new(10, 10, 20, 20);
        assert!(!clear_of(&r, &[Rect::new(25, 10, 40, 20)]), "within its spill");
        assert!(clear_of(&r, &[Rect::new(40, 10, 50, 20)]));
    }
}

/// One window inside a kit pane: its screen-skewed glass is a run of columns, each
/// with its own top and bottom row.
#[derive(Clone, Debug)]
pub struct Seg {
    pub x0: i16,
    pub x1: i16,
    pub top: Vec<i16>,
    pub bot: Vec<i16>,
}

/// B170: the windows of a kit pane. A kit pane is a whole wall's glass (an
/// isometric slab, its rows overlapping), so the windows in it are the connected
/// pieces of glass. A window is 3 to 10 px wide and 4 to 14 tall (a curtain wall's
/// merged cell is sealed glazing, not a sash). At most 8; the second return gives
/// each glass pixel its window (255 = none; empty when the pane has no window).
pub fn segments_of(px: &[(i16, i16)]) -> (Vec<Seg>, Vec<u8>) {
    segments_within(px, 10, 14, 1)
}

/// B249: the rooms of a kit pane: its windows as [`segments_of`] finds them, but
/// up to `14` px wide and `40` tall (a tower's floor-to-ceiling glass holds a
/// room too, though it is not a sash that opens), and reaching over a one-pixel
/// mullion (the two lights of a window are one room).
pub fn rooms_of(px: &[(i16, i16)]) -> (Vec<Seg>, Vec<u8>) {
    segments_within(px, 14, 40, 2)
}

fn segments_within(px: &[(i16, i16)], wmax: i16, hmax_lim: i16, reach_x: i32) -> (Vec<Seg>, Vec<u8>) {
    if px.len() < 8 {
        return (Vec::new(), Vec::new());
    }
    let (mut x0, mut y0, mut x1, mut y1) = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
    for &(x, y) in px {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let (w, h) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    if w * h > 4096 {
        return (Vec::new(), Vec::new());
    }
    // Label the glass: flood fill (8-connected, bridging one-pixel gaps between rows) on the bounding grid.
    let mut grid = vec![false; w * h];
    for &(x, y) in px {
        grid[(y - y0) as usize * w + (x - x0) as usize] = true;
    }
    let mut label = vec![0u8; w * h];
    let mut n = 0u8;
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if !grid[start] || label[start] != 0 {
            continue;
        }
        if n == 254 {
            break;
        }
        n += 1;
        label[start] = n;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (cx, cy) = ((i % w) as i32, (i / w) as i32);
            // (reach two rows up and down: a blind's slats leave one-pixel gaps in a window)
            for dy in -2..=2i32 {
                for dx in -reach_x..=reach_x {
                    let (nx, ny) = (cx + dx, cy + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if grid[j] && label[j] == 0 {
                        label[j] = n;
                        stack.push(j);
                    }
                }
            }
        }
    }
    let mut segs: Vec<Seg> = Vec::new();
    let mut map = vec![255u8; n as usize + 1];
    for l in 1..=n {
        let (mut sx0, mut sx1) = (i16::MAX, i16::MIN);
        for i in 0..w * h {
            if label[i] == l {
                let x = (i % w) as i16 + x0;
                sx0 = sx0.min(x);
                sx1 = sx1.max(x);
            }
        }
        let sw = (sx1 - sx0 + 1) as usize;
        let (mut top, mut bot) = (vec![i16::MAX; sw], vec![i16::MIN; sw]);
        for i in 0..w * h {
            if label[i] == l {
                let (x, y) = ((i % w) as i16 + x0, (i / w) as i16 + y0);
                let c = (x - sx0) as usize;
                top[c] = top[c].min(y);
                bot[c] = bot[c].max(y);
            }
        }
        // B249: a column with no glass (a mullion inside a room) takes its
        // neighbour's span, so every column has a real top and bottom.
        for c in 0..sw {
            if top[c] > bot[c] {
                let n = if c > 0 { c - 1 } else { (1..sw).find(|&k| top[k] <= bot[k]).unwrap_or(0) };
                top[c] = top[n];
                bot[c] = bot[n];
            }
        }
        let hmax = (0..sw).filter(|&c| top[c] <= bot[c]).map(|c| bot[c] - top[c] + 1).max().unwrap_or(0);
        if (3..=wmax).contains(&(sw as i16)) && (4..=hmax_lim).contains(&hmax) && segs.len() < 8 {
            map[l as usize] = segs.len() as u8;
            segs.push(Seg { x0: sx0, x1: sx1, top, bot });
        }
    }
    if segs.is_empty() {
        return (segs, Vec::new());
    }
    let of: Vec<u8> = px
        .iter()
        .map(|&(x, y)| map[label[(y - y0) as usize * w + (x - x0) as usize] as usize])
        .collect();
    (segs, of)
}

/// B170: `step_open` for the (up to 8) runs of a kit pane.
pub fn step_open_kit(open: u32, open_to: &mut u32, want: u32, anim: bool) -> (u32, bool) {
    let (mut new, mut to, mut timer) = (0u32, 0u32, false);
    for k in 0..8 {
        let mut t = 0u8;
        let (n, tm) = step_open(((open >> (4 * k)) & 15) as u8, &mut t, ((want >> (4 * k)) & 15) as u8, anim);
        new |= (n as u32) << (4 * k);
        to |= (t as u32) << (4 * k);
        timer |= tm;
    }
    *open_to = to;
    (new, timer)
}

/// B170: take one step of a sash towards the state it should be in. Returns the
/// state to draw now and whether a swing timer is needed. A window going shut
/// or open passes through the half-open state (1) for a moment when `anim`;
/// a curtain going from still to blown (2 <-> 3) just changes.
pub fn step_open(open: u8, open_to: &mut u8, want: u8, anim: bool) -> (u8, bool) {
    *open_to = want;
    if open == want || open == 1 {
        // (a sash already swinging lands on `open_to` when its timer ends)
        return (open, false);
    }
    if (open == 0 || want == 0) && anim {
        return (1, true);
    }
    (want, false)
}

/// B170: how long a sash swings, 0.7 to 1.4 s, its own for each window.
pub fn swing_secs(f: &Face, n: u32) -> f32 {
    0.7 + 0.7 * hash01(f.seed ^ n.wrapping_mul(0x9E37_79B1), 0x5A)
}

pub fn swing_secs_kit(n: u32) -> f32 {
    0.7 + 0.7 * hash01(n.wrapping_mul(0x9E37_79B1), 0xA5)
}
