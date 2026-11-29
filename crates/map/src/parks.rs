//! B252 stage B (D209, D205): parks at their real size.
//!
//! A tile is 3.5 m on a side (the person's scale, `render::worldscale`), so a
//! park's contents are laid out in metres and converted: a football pitch is
//! 32 to 100 m long, a tennis court 23.77 x 10.97 m inside its fence, a
//! playground 18 x 14 m. Before this a 3x3-tile "sports" park (10 m) held a
//! whole pitch with goals.
//!
//! A park is one of three sizes, read off the lot's own size, so old saves and
//! the small greens keep their meaning:
//! * **pocket** (under 7 tiles, about 25 m, on its short side): a courtyard
//!   green, a corner playground, a half court; drawn as before.
//! * **neighbourhood** (a whole block or two, 8 x 8 to 17 x 8 tiles, 28 to
//!   60 m): a loop path, gates, a playground, a court or a five-a-side pitch,
//!   a pond, benches and trees.
//! * **central** (three blocks by two or three, 26 x 17 to 26 x 26 tiles, 91 m
//!   a side): a jogging loop, a nine- or seven-a-side pitch, tennis courts, a
//!   pond, a playground, a basketball court.
//!
//! The layout is shared by the sim (where people stand, where the water is,
//! where the gates are) and the renderer (what is drawn), so a body never
//! stands in a pond the art draws, and a gate is where the path meets the
//! street. Everything here is a pure function of the lot's size and kind.

use crate::ParkKind;

/// Metres per tile edge (D205, `render::worldscale`).
pub const TILE_M: f32 = 3.5;

/// Metres to tiles.
#[inline]
pub fn m(metres: f32) -> f32 {
    metres / TILE_M
}

/// How big a park is, by its lot.
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum ParkSize {
    Pocket,
    Neighbourhood,
    Central,
}

impl ParkSize {
    pub fn name(self) -> &'static str {
        match self {
            ParkSize::Pocket => "pocket park",
            ParkSize::Neighbourhood => "neighbourhood park",
            ParkSize::Central => "central park",
        }
    }
}

/// The size class of a park lot.
pub fn park_size(w: i32, h: i32) -> ParkSize {
    let (a, b) = (w.min(h), w.max(h));
    if a >= 16 && b >= 17 {
        ParkSize::Central
    } else if a >= 7 {
        ParkSize::Neighbourhood
    } else {
        ParkSize::Pocket
    }
}

/// An axis-aligned rectangle in lot-local tile units.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(x0: f32, y0: f32, w: f32, h: f32) -> Rect {
        Rect { x0, y0, x1: x0 + w, y1: y0 + h }
    }
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn centre(&self) -> (f32, f32) {
        ((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5)
    }
    /// Is the point inside, grown by `margin` (negative shrinks)?
    pub fn contains(&self, x: f32, y: f32, margin: f32) -> bool {
        x >= self.x0 - margin && x <= self.x1 + margin && y >= self.y0 - margin && y <= self.y1 + margin
    }
    /// Do the two overlap once each is grown by `gap / 2`?
    pub fn overlaps(&self, o: &Rect, gap: f32) -> bool {
        self.x0 < o.x1 + gap && o.x0 < self.x1 + gap && self.y0 < o.y1 + gap && o.y0 < self.y1 + gap
    }
    fn transpose(self) -> Rect {
        Rect { x0: self.y0, y0: self.x0, x1: self.y1, y1: self.x1 }
    }
}

/// What a park holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FeatureKind {
    /// A marked football pitch for `players` a side (5, 7, 9 or 11).
    Pitch { players: u8 },
    /// A fenced tennis court (doubles lines, 23.77 x 10.97 m).
    Tennis,
    /// A full basketball court (28 x 15 m).
    Basketball,
    /// A half court with one hoop (15 x 14 m).
    HalfCourt,
    /// A fenced playground: swings, a slide, a climbing frame, a sand pit.
    Playground,
    /// Community garden beds and a shed.
    Allotments,
    /// A paved square with a statue.
    Square,
}

impl FeatureKind {
    /// The real playing size in metres (long side, short side), for the tests
    /// and the handback.
    pub fn metres(self) -> (f32, f32) {
        match self {
            FeatureKind::Pitch { players: 11 } => (100.0, 64.0),
            FeatureKind::Pitch { players: 9 } => (73.0, 46.0),
            FeatureKind::Pitch { players: 7 } => (55.0, 37.0),
            FeatureKind::Pitch { .. } => (30.0, 15.0),
            FeatureKind::Tennis => (23.77, 10.97),
            FeatureKind::Basketball => (28.0, 15.0),
            FeatureKind::HalfCourt => (15.0, 14.0),
            FeatureKind::Playground => (18.0, 14.0),
            FeatureKind::Allotments => (17.0, 12.0),
            FeatureKind::Square => (14.0, 14.0),
        }
    }
}

/// One thing in a park: its kind, the ground it takes (fence or run-off
/// included) and the marked area inside it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Feature {
    pub kind: FeatureKind,
    /// The ground it takes, fence included.
    pub rect: Rect,
    /// The marked playing area (lines), inside `rect`.
    pub inner: Rect,
}

/// A whole park, in lot-local tile units (0..w, 0..h).
#[derive(Clone, PartialEq, Debug)]
pub struct ParkLayout {
    pub size: ParkSize,
    pub w: f32,
    pub h: f32,
    /// Where the paths meet the lot's edge: the gates (neighbourhood and
    /// central parks; a pocket park is open on every side).
    pub gates: Vec<(f32, f32)>,
    /// The loop walk's inset from the edge (the path's centre line).
    pub loop_inset: Option<f32>,
    /// Straight path pieces (the loop, the gate spurs, the cross walks).
    pub paths: Vec<((f32, f32), (f32, f32))>,
    pub features: Vec<Feature>,
    /// The pond: centre and radius (bank included in `POND_BANK`).
    pub pond: Option<(f32, f32, f32)>,
    /// A drinking fountain's basin: centre and radius.
    pub fountain: Option<(f32, f32, f32)>,
    /// Trees: position and a variant.
    pub trees: Vec<(f32, f32, u8)>,
    /// Benches: position and whether the bench runs along x.
    pub benches: Vec<(f32, f32, bool)>,
}

/// The sandy bank round a pond, in tiles.
pub const POND_BANK: f32 = 0.18;
/// A park path's width in tiles (2.1 m).
pub const PATH_W: f32 = 0.6;

fn hash(a: i32, b: i32, c: u32) -> f32 {
    crate::rng::hash2(a, b, 0xB252_0000 ^ c as u64)
}

/// The pond a park of this size and kind has (shared by `park_layout` and the
/// cheap water test the people layer runs every frame). Lot-local, in the
/// park's own orientation.
pub fn layout_pond(w: i32, h: i32, kind: ParkKind) -> Option<(f32, f32, f32)> {
    let (wf, hf) = (w as f32, h as f32);
    match park_size(w, h) {
        ParkSize::Pocket => {
            if kind != ParkKind::Pond || wf.min(hf) < 5.5 {
                return None;
            }
            let r = (wf.min(hf) * 0.28).clamp(0.7, 2.0);
            Some((wf * 0.5, hf * 0.5, r))
        }
        ParkSize::Neighbourhood => {
            if kind != ParkKind::Pond {
                return None;
            }
            let (lw, sh) = (wf.max(hf), wf.min(hf));
            // Inside the loop walk, at one end of a long park.
            let inset = neighbourhood_inset();
            let r = ((sh - 2.0 * inset - PATH_W) * 0.5 - 0.45).clamp(1.0, 2.6);
            let along = if lw >= 13.0 { inset + PATH_W * 0.5 + 0.5 + r } else { lw * 0.5 };
            Some(orient(w, h, along, sh * 0.5, r))
        }
        ParkSize::Central => {
            let (lw, sh) = (wf.max(hf), wf.min(hf));
            let r = (sh * 0.11).clamp(2.0, 3.0);
            let inset = CENTRAL_INSET;
            let x = lw - inset - PATH_W * 0.5 - 0.7 - r;
            let y = sh - inset - PATH_W * 0.5 - 0.7 - r;
            Some(orient(w, h, x, y, r))
        }
    }
}

/// A point given along the long side (`a`) and the short side (`b`), in the
/// lot's own axes.
fn orient(w: i32, h: i32, a: f32, b: f32, r: f32) -> (f32, f32, f32) {
    if h > w {
        (b, a, r)
    } else {
        (a, b, r)
    }
}

fn neighbourhood_inset() -> f32 {
    0.85
}
const CENTRAL_INSET: f32 = 1.0;

/// The fountain basin (lawn kinds), lot-local.
pub fn layout_fountain(w: i32, h: i32, kind: ParkKind) -> Option<(f32, f32, f32)> {
    let (wf, hf) = (w as f32, h as f32);
    match park_size(w, h) {
        ParkSize::Pocket => (kind == ParkKind::Lawn).then_some((wf * 0.5, hf * 0.5, 0.35)),
        ParkSize::Neighbourhood => {
            matches!(kind, ParkKind::Lawn | ParkKind::Plaza).then_some((wf * 0.5, hf * 0.5, 0.6))
        }
        ParkSize::Central => None,
    }
}

/// The wish list: what a park of this size and kind would like to hold, most
/// important first, with the run-off or fence each needs (metres).
fn wishes(size: ParkSize, kind: ParkKind, long: f32, short: f32) -> Vec<FeatureKind> {
    use FeatureKind as F;
    match size {
        ParkSize::Pocket => Vec::new(),
        ParkSize::Neighbourhood => {
            let two = long >= 13.0;
            let mut v = match kind {
                ParkKind::Sports => {
                    if two {
                        vec![F::Pitch { players: 5 }, F::HalfCourt]
                    } else {
                        vec![F::HalfCourt]
                    }
                }
                ParkKind::Playground => vec![F::Playground, F::HalfCourt],
                ParkKind::Garden => vec![F::Allotments],
                ParkKind::Plaza => vec![F::Square],
                ParkKind::Lawn | ParkKind::Pond => vec![],
            };
            if kind != ParkKind::Playground {
                v.push(F::Playground);
            }
            if two && kind != ParkKind::Sports {
                v.push(F::Tennis);
            }
            let _ = short;
            v
        }
        ParkSize::Central => {
            let mut v = vec![F::Pitch { players: 9 }, F::Playground, F::Tennis, F::Tennis, F::Basketball];
            if kind == ParkKind::Garden {
                v.push(F::Allotments);
            }
            v.push(F::Square);
            v
        }
    }
}

/// The ground a feature takes (fence or run-off included) and its marked
/// area, both in tiles, long side along x. `None` when it cannot be made to
/// fit `room` (the space the park has for it).
fn footprint(k: FeatureKind, room: (f32, f32)) -> Option<(FeatureKind, (f32, f32), (f32, f32))> {
    use FeatureKind as F;
    let fits = |a: f32, b: f32| a <= room.0 + 1e-3 && b <= room.1 + 1e-3;
    match k {
        F::Pitch { .. } => {
            // The biggest pitch the park has room for, with 3 m of run-off
            // round it (a metre in a five-a-side cage); nothing smaller than the cage.
            for players in [11u8, 9, 7, 5] {
                let (l, b) = F::Pitch { players }.metres();
                // A five-a-side cage has its fence a metre off the lines.
                let run = if players == 5 { 2.0 } else { 6.0 };
                let (ol, ob) = (m(l + run), m(b + run));
                if fits(ol, ob) {
                    return Some((F::Pitch { players }, (ol, ob), (m(l), m(b))));
                }
            }
            None
        }
        F::Tennis => {
            // Fenced: 3 m behind the baselines, 1.5 m at the sides (a park
            // court, a little tighter than a club's).
            let (l, b) = k.metres();
            let (ol, ob) = (m(l + 6.0), m(b + 3.0));
            fits(ol, ob).then_some((k, (ol, ob), (m(l), m(b))))
        }
        F::Basketball | F::HalfCourt | F::Square | F::Allotments | F::Playground => {
            let (l, b) = k.metres();
            let pad = if matches!(k, F::Basketball | F::HalfCourt) { 2.0 } else { 0.0 };
            let (ol, ob) = (m(l + pad), m(b + pad));
            if fits(ol, ob) {
                return Some((k, (ol, ob), (m(l), m(b))));
            }
            // A playground or a garden shrinks to fit a small park (no less
            // than 10 m on a side); courts do not.
            if matches!(k, F::Playground | F::Allotments) && room.0 >= m(10.0) && room.1 >= m(10.0) {
                let (ol, ob) = (ol.min(room.0), ob.min(room.1));
                return Some((k, (ol, ob), (ol, ob)));
            }
            None
        }
    }
}

/// The park's layout (cheap enough to call when drawing a lot; the people
/// layer caches what it needs per sync).
pub fn park_layout(w: i32, h: i32, kind: ParkKind) -> ParkLayout {
    let size = park_size(w, h);
    let (wf, hf) = (w as f32, h as f32);
    let mut out = ParkLayout {
        size,
        w: wf,
        h: hf,
        gates: Vec::new(),
        loop_inset: None,
        paths: Vec::new(),
        features: Vec::new(),
        pond: layout_pond(w, h, kind),
        fountain: layout_fountain(w, h, kind),
        trees: Vec::new(),
        benches: Vec::new(),
    };
    if size == ParkSize::Pocket {
        return out;
    }
    // Work in the long-along-x frame, transpose at the end.
    let tr = h > w;
    let (lw, sh) = if tr { (hf, wf) } else { (wf, hf) };
    let back = |p: (f32, f32)| if tr { (p.1, p.0) } else { p };
    let inset = if size == ParkSize::Central { CENTRAL_INSET } else { neighbourhood_inset() };
    out.loop_inset = Some(inset);
    // The loop walk and the gates: the middle of every side, and the thirds of
    // a long side.
    let (a0, b0, a1, b1) = (inset, inset, lw - inset, sh - inset);
    let loop_pts = [(a0, b0), (a1, b0), (a1, b1), (a0, b1)];
    let mut paths: Vec<((f32, f32), (f32, f32))> = Vec::new();
    for k in 0..4 {
        paths.push((loop_pts[k], loop_pts[(k + 1) % 4]));
    }
    let mut gates_l: Vec<(f32, f32)> = Vec::new();
    let along: Vec<f32> = if lw >= 17.0 { vec![lw / 3.0, lw * 2.0 / 3.0] } else { vec![lw * 0.5] };
    for &a in &along {
        gates_l.push((a, 0.0));
        gates_l.push((a, sh));
        paths.push(((a, 0.0), (a, b0)));
        paths.push(((a, sh), (a, b1)));
    }
    gates_l.push((0.0, sh * 0.5));
    gates_l.push((lw, sh * 0.5));
    paths.push(((0.0, sh * 0.5), (a0, sh * 0.5)));
    paths.push(((lw, sh * 0.5), (a1, sh * 0.5)));

    // The room inside the loop.
    let gap = 0.35;
    let ix0 = a0 + PATH_W * 0.5 + gap;
    let iy0 = b0 + PATH_W * 0.5 + gap;
    let ix1 = a1 - PATH_W * 0.5 - gap;
    let iy1 = b1 - PATH_W * 0.5 - gap;
    let mut taken: Vec<Rect> = Vec::new();
    let pond_l = out.pond.map(|(x, y, r)| {
        let (a, b) = if tr { (y, x) } else { (x, y) };
        (a, b, r)
    });
    if let Some((a, b, r)) = pond_l {
        let rr = r + POND_BANK + 0.3;
        taken.push(Rect { x0: a - rr, y0: b - rr, x1: a + rr, y1: b + rr });
    }
    let fountain_l = out.fountain.map(|(x, y, r)| {
        let (a, b) = if tr { (y, x) } else { (x, y) };
        (a, b, r)
    });
    if let Some((a, b, r)) = fountain_l {
        let rr = r + 0.5;
        taken.push(Rect { x0: a - rr, y0: b - rr, x1: a + rr, y1: b + rr });
    }
    let room = (ix1 - ix0, iy1 - iy0);
    let mut feats: Vec<Feature> = Vec::new();
    for (n, want) in wishes(size, kind, lw, sh).into_iter().enumerate() {
        let mut room_now = room;
        // A second tennis court sits beside the first, sharing its fence.
        let Some((fk, (fw, fh), (iw, ih))) = footprint(want, room_now) else { continue };
        room_now = (fw, fh);
        let _ = room_now;
        // Try both orientations; scan from a corner chosen per feature so a
        // park's things spread out instead of stacking in one corner.
        let corner = (n + (w * 7 + h * 3) as usize) % 4;
        let mut placed: Option<Feature> = None;
        'orient: for (rw, rh, riw, rih) in [(fw, fh, iw, ih), (fh, fw, ih, iw)] {
            if rw > room.0 + 1e-3 || rh > room.1 + 1e-3 {
                continue;
            }
            let step = 0.25;
            let nx = ((room.0 - rw) / step).floor() as i32;
            let ny = ((room.1 - rh) / step).floor() as i32;
            for j in 0..=ny {
                for i in 0..=nx {
                    let (ii, jj) = match corner {
                        0 => (i, j),
                        1 => (nx - i, j),
                        2 => (i, ny - j),
                        _ => (nx - i, ny - j),
                    };
                    let r = Rect::new(ix0 + ii as f32 * step, iy0 + jj as f32 * step, rw, rh);
                    if taken.iter().any(|t| t.overlaps(&r, 0.4)) {
                        continue;
                    }
                    let (cx, cy) = r.centre();
                    let inner = Rect::new(cx - riw * 0.5, cy - rih * 0.5, riw, rih);
                    placed = Some(Feature { kind: fk, rect: r, inner });
                    break 'orient;
                }
            }
        }
        if let Some(f) = placed {
            taken.push(f.rect);
            feats.push(f);
        }
    }
    // Benches along the loop, on the inner side, every ~4 tiles, clear of the
    // gate spurs and the features.
    let mut benches: Vec<(f32, f32, bool)> = Vec::new();
    let bi = PATH_W * 0.5 + 0.25;
    let mut a = a0 + 1.6;
    while a < a1 - 1.2 {
        for (b, along_x) in [(b0 + bi, true), (b1 - bi, true)] {
            let near_gate = along.iter().any(|&g| (g - a).abs() < 0.9);
            let hit = taken.iter().any(|t| t.contains(a, b, 0.3));
            if !near_gate && !hit {
                benches.push((a, b, along_x));
            }
        }
        a += 4.0;
    }
    // Trees: a jittered grid over the lawn, clear of paths, features, water
    // and the gates; a row along the inside of the fence. Full-grown trees
    // (a crown of 8-12 m) about 11 m apart, a third of them planted, so the
    // lawns stay open and the visitors on them are seen (the first spacing,
    // 5 m, was a closed canopy once the trees were drawn at their real size).
    let mut trees: Vec<(f32, f32, u8)> = Vec::new();
    let spacing = if size == ParkSize::Central { 3.4 } else { 3.0 };
    let near_path = |x: f32, y: f32, d: f32| {
        paths.iter().any(|&((ax, ay), (bx, by))| {
            let (dx, dy) = (bx - ax, by - ay);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 { (((x - ax) * dx + (y - ay) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let (px, py) = (ax + dx * t - x, ay + dy * t - y);
            px * px + py * py < d * d
        })
    };
    // Candidates: a staggered grid inside the loop, and a row along the
    // fence outside it.
    let mut cand: Vec<(f32, f32, bool)> = Vec::new();
    let mut gy = b0 + 0.9;
    let mut row = 0;
    while gy < b1 - 0.5 {
        let mut gx = a0 + 0.9 + if row % 2 == 1 { spacing * 0.5 } else { 0.0 };
        while gx < a1 - 0.5 {
            cand.push((gx, gy, false));
            gx += spacing;
        }
        gy += spacing * 0.87;
        row += 1;
    }
    let e = 0.4;
    let mut t = 0.9;
    while t < lw - 0.6 {
        cand.push((t, e, true));
        cand.push((t, sh - e, true));
        t += 2.6;
    }
    let mut t = 1.6;
    while t < sh - 1.2 {
        cand.push((e, t, true));
        cand.push((lw - e, t, true));
        t += 2.6;
    }
    for (k, &(gx, gy, edge)) in cand.iter().enumerate() {
        let jx = (hash(k as i32, w * 31 + h, 1) - 0.5) * if edge { 0.3 } else { 1.4 };
        let jy = (hash(k as i32, w * 17 + h, 2) - 0.5) * if edge { 0.1 } else { 1.4 };
        let (x, y) = ((gx + jx).clamp(0.38, lw - 0.38), (gy + jy).clamp(0.38, sh - 0.38));
        // Leave lawns open: only about a third of the free grid points get a
        // tree, most of the fence row does.
        let keep = hash(k as i32, w * 41 + h, 3) < if edge { 0.8 } else { 0.35 };
        let clear = !near_path(x, y, PATH_W * 0.5 + 0.05)
            && !taken.iter().any(|t| t.contains(x, y, 0.45))
            && !gates_l.iter().any(|&(gx2, gy2)| (gx2 - x).abs() + (gy2 - y).abs() < 1.2)
            && !benches.iter().any(|&(bx, by, _)| (bx - x).abs() + (by - y).abs() < 0.7);
        if keep && clear {
            trees.push((x, y, (k % 9) as u8 + 1));
        }
    }
    // Back to the lot's own axes.
    let tp = |p: (f32, f32)| back(p);
    out.gates = gates_l.into_iter().map(tp).collect();
    out.paths = paths.into_iter().map(|(a, b)| (tp(a), tp(b))).collect();
    out.features = feats
        .into_iter()
        .map(|f| if tr { Feature { kind: f.kind, rect: f.rect.transpose(), inner: f.inner.transpose() } } else { f })
        .collect();
    out.trees = trees.into_iter().map(|(x, y, v)| { let (a, b) = tp((x, y)); (a, b, v) }).collect();
    out.benches = benches.into_iter().map(|(x, y, ax)| { let (a, b) = tp((x, y)); (a, b, if tr { !ax } else { ax }) }).collect();
    out
}

/// B252 stage C: where a playground's kit stands (lot-local): the swing
/// frame's middle and whether its bar runs along x, the two seats under it,
/// the slide's deck and where its run comes down, and the climbing frame.
/// Shared by the renderer (which draws them) and the sim (which puts the
/// children on them).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PlayKit {
    pub swing_frame: (f32, f32),
    pub swing_along_x: bool,
    pub seats: [(f32, f32); 2],
    pub slide_deck: (f32, f32),
    pub slide_along_x: bool,
    pub slide_foot: (f32, f32),
    pub climber: (f32, f32),
}

/// The swing frame's half width (1.8 m) and the slide's run (3.2 m), in tiles.
pub const SWING_HALF_M: f32 = 1.8;
pub const SLIDE_RUN_M: f32 = 3.2;

pub fn play_kit(r: &Rect) -> PlayKit {
    let along = r.w() >= r.h();
    let q = (r.x0 + r.w() * 0.28, r.y0 + r.h() * 0.3);
    let half = m(SWING_HALF_M);
    let (a, b) = if along { ((q.0 - half, q.1), (q.0 + half, q.1)) } else { ((q.0, q.1 - half), (q.0, q.1 + half)) };
    let seat = |t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let deck = (r.x0 + r.w() * 0.62, r.y0 + r.h() * 0.25);
    let s_along = !along;
    let run = m(SLIDE_RUN_M);
    let foot = if s_along { (deck.0 + run, deck.1) } else { (deck.0, deck.1 + run) };
    PlayKit {
        swing_frame: q,
        swing_along_x: along,
        seats: [seat(0.3), seat(0.7)],
        slide_deck: deck,
        slide_along_x: s_along,
        slide_foot: foot,
        climber: (r.x0 + r.w() * 0.25, r.y0 + r.h() * 0.72),
    }
}

/// Is a lot-local point on open lawn or path where a visitor may stand (not
/// in water, not on a marked pitch or court, not inside a fenced playground's
/// equipment, not on a tree)?
pub fn standable(l: &ParkLayout, x: f32, y: f32) -> bool {
    if x < 0.3 || y < 0.3 || x > l.w - 0.3 || y > l.h - 0.3 {
        return false;
    }
    if let Some((cx, cy, r)) = l.pond {
        let rr = r + POND_BANK + 0.25;
        if (x - cx).powi(2) + (y - cy).powi(2) <= rr * rr {
            return false;
        }
    }
    if let Some((cx, cy, r)) = l.fountain {
        let rr = r + 0.25;
        if (x - cx).powi(2) + (y - cy).powi(2) <= rr * rr {
            return false;
        }
    }
    if l.features.iter().any(|f| f.rect.contains(x, y, 0.1)) {
        return false;
    }
    !l.trees.iter().any(|&(tx, ty, _)| (tx - x).abs() < 0.35 && (ty - y).abs() < 0.35)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_kinds() -> [ParkKind; 6] {
        ParkKind::ALL
    }

    /// Every feature fits inside the lot, inside the loop walk, and no two
    /// features (or a feature and the pond) overlap.
    #[test]
    fn features_fit_and_do_not_overlap() {
        for (w, h) in [(8, 8), (17, 8), (8, 17), (26, 17), (17, 26), (26, 26), (10, 7), (12, 12)] {
            for kind in all_kinds() {
                let l = park_layout(w, h, kind);
                for (i, f) in l.features.iter().enumerate() {
                    assert!(f.rect.x0 >= 0.5 && f.rect.y0 >= 0.5 && f.rect.x1 <= w as f32 - 0.5 && f.rect.y1 <= h as f32 - 0.5, "{w}x{h} {kind:?}: {f:?} leaves the park");
                    assert!(f.rect.contains(f.inner.x0, f.inner.y0, 1e-3) && f.rect.contains(f.inner.x1, f.inner.y1, 1e-3), "{f:?}: lines outside the fence");
                    for g in &l.features[i + 1..] {
                        assert!(!f.rect.overlaps(&g.rect, 0.0), "{w}x{h} {kind:?}: {f:?} overlaps {g:?}");
                    }
                    if let Some((cx, cy, r)) = l.pond {
                        let (nx, ny) = (cx.clamp(f.rect.x0, f.rect.x1), cy.clamp(f.rect.y0, f.rect.y1));
                        assert!((nx - cx).powi(2) + (ny - cy).powi(2) > (r + POND_BANK).powi(2), "{w}x{h} {kind:?}: {f:?} in the pond");
                    }
                }
                for &(gx, gy) in &l.gates {
                    let on_edge = gx.abs() < 1e-3 || gy.abs() < 1e-3 || (gx - w as f32).abs() < 1e-3 || (gy - h as f32).abs() < 1e-3;
                    assert!(on_edge, "{w}x{h}: gate ({gx},{gy}) not on the edge");
                }
                assert!(l.gates.len() >= 4, "{w}x{h}: a park has a gate on every side");
            }
        }
    }

    /// D205: what is in a park is its real size: a tennis court's lines are
    /// 23.77 x 10.97 m, a pitch is a real pitch for its side, and the central
    /// park has a nine-a-side pitch (73 x 46 m) or a seven-a-side one.
    #[test]
    fn features_are_their_real_size() {
        let l = park_layout(26, 26, ParkKind::Lawn);
        let pitch = l.features.iter().find(|f| matches!(f.kind, FeatureKind::Pitch { .. })).expect("a central park has a pitch");
        let (pl, pb) = (pitch.inner.w().max(pitch.inner.h()) * TILE_M, pitch.inner.w().min(pitch.inner.h()) * TILE_M);
        assert_eq!(pitch.kind, FeatureKind::Pitch { players: 9 });
        assert!((pl - 73.0).abs() < 0.5 && (pb - 46.0).abs() < 0.5, "pitch {pl} x {pb} m");
        let t = l.features.iter().find(|f| f.kind == FeatureKind::Tennis).expect("a central park has tennis");
        let (tl, tb) = (t.inner.w().max(t.inner.h()) * TILE_M, t.inner.w().min(t.inner.h()) * TILE_M);
        assert!((tl - 23.77).abs() < 0.05 && (tb - 10.97).abs() < 0.05);
        assert!(l.features.iter().any(|f| f.kind == FeatureKind::Playground));
        assert!(l.pond.is_some(), "a central park has a pond");
        let l = park_layout(26, 17, ParkKind::Lawn);
        let p = l.features.iter().find(|f| matches!(f.kind, FeatureKind::Pitch { .. })).expect("pitch");
        assert!(matches!(p.kind, FeatureKind::Pitch { players: 7 | 9 }), "{:?}", p.kind);
        // A two-block neighbourhood park takes a five-a-side cage.
        let l = park_layout(17, 8, ParkKind::Sports);
        assert!(l.features.iter().any(|f| f.kind == FeatureKind::Pitch { players: 5 }), "{:?}", l.features);
        // A one-block park has room for no pitch: a half court and a playground.
        let l = park_layout(8, 8, ParkKind::Sports);
        assert!(!l.features.iter().any(|f| matches!(f.kind, FeatureKind::Pitch { .. })));
        assert!(l.features.iter().any(|f| f.kind == FeatureKind::HalfCourt), "{:?}", l.features);
    }

    /// The pond the cheap water test uses is the layout's pond.
    #[test]
    fn pond_is_shared() {
        for (w, h) in [(6, 6), (8, 8), (17, 8), (8, 17), (26, 17), (26, 26)] {
            for kind in all_kinds() {
                assert_eq!(park_layout(w, h, kind).pond, layout_pond(w, h, kind));
            }
        }
    }

    /// A pocket park is the old small green: no layout beyond its pond.
    #[test]
    fn pocket_parks_are_unchanged() {
        assert_eq!(park_size(6, 6), ParkSize::Pocket);
        assert_eq!(park_size(8, 8), ParkSize::Neighbourhood);
        assert_eq!(park_size(26, 17), ParkSize::Central);
        assert_eq!(layout_pond(6, 6, ParkKind::Pond), Some((3.0, 3.0, 6.0f32 * 0.28)));
        assert!(park_layout(4, 4, ParkKind::Lawn).features.is_empty());
    }

    /// Visitors have lawn to stand on in every big park.
    #[test]
    fn a_big_park_has_lawn() {
        for (w, h) in [(8, 8), (17, 8), (26, 17), (26, 26)] {
            for kind in all_kinds() {
                let l = park_layout(w, h, kind);
                let mut free = 0;
                for j in 0..h * 2 {
                    for i in 0..w * 2 {
                        if standable(&l, i as f32 * 0.5 + 0.25, j as f32 * 0.5 + 0.25) {
                            free += 1;
                        }
                    }
                }
                assert!(free * 5 >= w * h * 4 / 2, "{w}x{h} {kind:?}: only {free} quarter-tiles of lawn");
            }
        }
    }
}

#[cfg(test)]
mod ascii {
    use super::*;
    /// `cargo test -p map park_ascii -- --ignored --nocapture`: each layout as
    /// text, two characters a tile.
    #[test]
    #[ignore]
    fn park_ascii() {
        for (w, h, k) in [(8, 8, ParkKind::Lawn), (8, 8, ParkKind::Sports), (8, 8, ParkKind::Pond), (17, 8, ParkKind::Sports), (17, 8, ParkKind::Garden), (26, 17, ParkKind::Lawn), (26, 26, ParkKind::Playground)] {
            let l = park_layout(w, h, k);
            println!("{w}x{h} {k:?}: {:?}", l.features.iter().map(|f| f.kind).collect::<Vec<_>>());
            for j in 0..h * 2 {
                let mut s = String::new();
                for i in 0..w * 2 {
                    let (x, y) = (i as f32 * 0.5 + 0.25, j as f32 * 0.5 + 0.25);
                    let c = if let Some(f) = l.features.iter().find(|f| f.rect.contains(x, y, 0.0)) {
                        match f.kind { FeatureKind::Pitch { .. } => 'F', FeatureKind::Tennis => 'T', FeatureKind::Basketball => 'B', FeatureKind::HalfCourt => 'b', FeatureKind::Playground => 'P', FeatureKind::Allotments => 'A', FeatureKind::Square => 'S' }
                    } else if l.pond.map(|(cx, cy, r)| (x - cx).powi(2) + (y - cy).powi(2) <= r * r).unwrap_or(false) {
                        '~'
                    } else if l.fountain.map(|(cx, cy, r)| (x - cx).powi(2) + (y - cy).powi(2) <= (r + 0.2) * (r + 0.2)).unwrap_or(false) {
                        'o'
                    } else if l.trees.iter().any(|&(tx, ty, _)| (tx - x).abs() < 0.26 && (ty - y).abs() < 0.26) {
                        '*'
                    } else if l.benches.iter().any(|&(bx, by, _)| (bx - x).abs() < 0.26 && (by - y).abs() < 0.26) {
                        'h'
                    } else if l.paths.iter().any(|&((ax, ay), (bx, by))| x >= ax.min(bx) - 0.3 && x <= ax.max(bx) + 0.3 && y >= ay.min(by) - 0.3 && y <= ay.max(by) + 0.3) {
                        ':'
                    } else {
                        '.'
                    };
                    s.push(c);
                }
                println!("  {s}");
            }
        }
    }
}
