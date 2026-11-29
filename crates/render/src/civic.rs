//! Civic art (B52, D67/D75): the government district's dressing, election
//! posters and the rally, a building fire and its engines, a blackout and its
//! crews, industrial smoke and smog, and the small street-life props (a cat on
//! a ridge, a lemonade stand, an angler's rod, a saxophone).
//!
//! Original pixel art in the world's 1x vocabulary (people 9x15, tiles 64x32).
//! The sim decides *what* is on and *where*; this module only paints one of
//! each into a framebuffer, clipped. Static pieces are baked into the scene's
//! static layer (the civic centre's flags and lamps, the rally square); the
//! rest is drawn per composite through the depth plane so a building in front
//! hides it, and nothing paints at all unless the scene asks.

use crate::framebuffer::{Framebuffer, Rect};
use crate::iso::Camera;
use crate::palette::{self, Color, rgb};
use crate::people::Figure;
use map::TileMap;

// ---------------------------------------------------------------------------
// What the scene is told
// ---------------------------------------------------------------------------

/// The part of the civic picture that is baked into the static layer. A change
/// re-bakes, so it only changes when something starts or stops (a rally, a
/// blackout's edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CivicStatic {
    /// The square wears the rally dress (bunting in the two slates' colours,
    /// the stage), from the rally to the end of election night.
    pub rally: bool,
    pub slates: [Color; 2],
    /// The dark zone of a blackout in tile space (centre x, y, radius),
    /// quantised by the glue so the bake does not run every step.
    pub dark: Option<(i32, i32, i32)>,
}

impl Default for CivicStatic {
    fn default() -> Self {
        CivicStatic {
            rally: false,
            slates: [rgb(0xe0, 0xa0, 0x20), rgb(0x28, 0x96, 0xa0)],
            dark: None,
        }
    }
}

impl CivicStatic {
    /// Is this tile inside the blackout? (Its lamps are dark.)
    pub fn is_dark(&self, x: i32, y: i32) -> bool {
        match self.dark {
            Some((cx, cy, r)) => {
                let (dx, dy) = ((x - cx) as f32, (y - cy) as f32);
                dx * dx + dy * dy <= (r * r) as f32
            }
            None => false,
        }
    }
}

/// A small thing standing in the street.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropKind {
    /// An election poster on an A-frame; `v` is the slate (0/1).
    Poster,
    /// A cat on a roof ridge at the lot (`x`,`y` anchor, `w`,`h` size via
    /// `span`); `v` is its coat (0..3).
    Cat,
    /// The children's lemonade stand.
    Lemonade,
    /// An angler's rod and bucket, facing `dir`.
    Rod,
    /// The saxophone, its case and the notes.
    Sax,
    /// The street band's notes drifting over the row.
    Notes,
    /// A fire engine at the scene; `dir` along x (0/2) or y (1/3).
    Engine,
    /// A repair crew's truck (blackout, fire aftermath).
    Truck,
    /// A cone and barrier tape round a repair.
    Barrier,
    /// The results board on election night.
    Board,
    /// A police car parked at the station.
    PoliceCar,
    /// A post van.
    PostVan,
    /// B123 stage 2: the demolition crew's excavator clearing a burnt-out
    /// plot; `dir` the side it works from (0 +x, 1 +y, 2 -x, 3 -y: its arm
    /// reaches the other way, into the rubble), `v` the clearing 0..255.
    Excavator,
    /// B124: the village constable's blue lamp on its bracket by the door,
    /// with the small white POLICE board under it.
    BlueLamp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CivicProp {
    pub x: f32,
    pub y: f32,
    pub kind: PropKind,
    pub v: u8,
    pub dir: u8,
    /// Height above the ground in px (a cat on a roof).
    pub lift: i32,
}

/// A building on fire, in tile space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireLook {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub level: u8,
    /// Wall height in px (from the scene's own object).
    pub wall: i32,
    /// Storeys (B123 stage 2: the windows of a building that recorded no
    /// panes are laid out by them).
    pub storeys: u8,
    /// 0 smoke only, 1 flames, 2 aftermath (the smoke has thinned, crews work),
    /// 3 a burnt-down shell smouldering (`u` 0..1 through its standing).
    pub stage: u8,
    /// 0..1 through the stage.
    pub u: f32,
}

/// An industrial chimney's plume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stack {
    /// The works' own tile (the lot anchor), to find its sprite's true height.
    pub ax: i32,
    pub ay: i32,
    /// The screen point the plume leaves from, once the scene has found the top
    /// of the works' own sprite (set by the scene, `None` from the sim).
    pub at: Option<(f32, f32)>,
    pub x: f32,
    pub y: f32,
    pub level: u8,
    pub wall: i32,
    /// 0..1: how thick the smoke is (the smog; scrubbers thin it).
    pub strength: f32,
    /// Scrubbed: pale steam instead of brown smoke.
    pub scrubbed: bool,
}

/// Everything that is drawn per composite.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CivicDyn {
    pub figures: Vec<Figure>,
    pub props: Vec<CivicProp>,
    pub fires: Vec<FireLook>,
    pub stacks: Vec<Stack>,
    /// Smog over the town, 0 clear .. 1 thick, and the centre of the haze (the
    /// industrial ground) in tiles.
    pub smog: f32,
    pub smog_at: (f32, f32),
}

impl CivicDyn {
    pub fn is_empty(&self) -> bool {
        self.figures.is_empty()
            && self.props.is_empty()
            && self.fires.is_empty()
            && self.stacks.is_empty()
            && self.smog < 0.05
    }

    /// Does anything here move between frames?
    pub fn animated(&self) -> bool {
        !self.fires.is_empty()
            || !self.stacks.is_empty()
            || self.props.iter().any(|p| {
                matches!(p.kind, PropKind::Sax | PropKind::Notes | PropKind::Engine | PropKind::Truck | PropKind::Cat | PropKind::Rod | PropKind::Excavator)
            })
    }
}

/// The whole look, as the glue builds it from the sim.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CivicLook {
    pub stat: CivicStatic,
    pub dynamic: CivicDyn,
}

// ---------------------------------------------------------------------------
// Drawing helpers
// ---------------------------------------------------------------------------

/// A depth-tested pen: a pixel hidden by anything nearer is not drawn.
pub struct Pen<'a> {
    pub fb: &'a mut Framebuffer,
    pub depth: &'a [u16],
    pub key: u16,
}

impl Pen<'_> {
    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: Color) {
        let clip = self.fb.clip();
        if x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
            return;
        }
        let i = y as usize * self.fb.w + x as usize;
        if self.depth.get(i).is_some_and(|d| *d > self.key) {
            return;
        }
        self.fb.put(x, y, c);
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.put(xx, yy, c);
            }
        }
    }

    /// A translucent pixel (smoke, glow).
    pub fn blend(&mut self, x: i32, y: i32, c: Color, cov: f32) {
        let clip = self.fb.clip();
        if x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
            return;
        }
        let i = y as usize * self.fb.w + x as usize;
        if self.depth.get(i).is_some_and(|d| *d > self.key) {
            return;
        }
        self.fb.put_blended(x, y, c, cov);
    }

    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), c: Color) {
        let (mut x, mut y) = a;
        let (dx, dy) = ((b.0 - a.0).abs(), -(b.1 - a.1).abs());
        let (sx, sy) = (if a.0 < b.0 { 1 } else { -1 }, if a.1 < b.1 { 1 } else { -1 });
        let mut err = dx + dy;
        loop {
            self.put(x, y, c);
            if x == b.0 && y == b.1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }
}

/// The ground point of a tile-space position, in framebuffer pixels.
pub fn ground(cam: &Camera, map: &TileMap, x: f32, y: f32) -> (i32, i32) {
    let z = crate::iso::level_px(map.surface_level_at(x, y));
    let p = cam.project(x, y, z);
    (p.0 as i32, p.1 as i32)
}

fn h01(a: i32, b: i32, salt: u32) -> f32 {
    crate::tex::hash2(a, b, salt)
}

// ---------------------------------------------------------------------------
// The government district's dressing (static)
// ---------------------------------------------------------------------------

/// A flagpole with a flag, in screen space at a foot point.
fn flagpole(fb: &mut Framebuffer, foot: (i32, i32), h: i32, flag: Color, trim: Color, wave: i32) {
    let (x, y) = foot;
    let h = h * 3 / 2;
    for k in 0..h {
        fb.put(x, y - k, rgb(0xd8, 0xd8, 0xdc));
    }
    fb.put(x, y - h - 1, rgb(0xf0, 0xd0, 0x50));
    // The flag: 14 x 9, rippling a pixel.
    for i in 0..14 {
        let off = ((i as f32 * 0.7 + wave as f32).sin() * 1.2).round() as i32;
        for j in 0..9 {
            let c = if j == 0 || j == 8 { trim } else { flag };
            fb.put(x + 1 + i, y - h + j + off, c);
        }
    }
    fb.put(x, y, rgb(0x60, 0x60, 0x68));
}

fn lamp_blue(fb: &mut Framebuffer, x: i32, y: i32, lit: bool) {
    let c = if lit { rgb(0x50, 0xa8, 0xff) } else { rgb(0x2c, 0x58, 0x90) };
    fb.fill_rect(x - 1, y - 1, 3, 3, c);
    fb.put(x - 1, y - 1, palette::shade(c, 1.35));
    fb.put(x, y + 2, rgb(0x30, 0x32, 0x3a));
}

/// Dress a civic building (static layer). `o` is the scene's own object; the
/// pieces stand on the forecourt at the front of the lot.
pub fn civic_dressing(fb: &mut Framebuffer, cam: &Camera, o: &crate::city::CityObj, glow: f32) {
    use crate::city::{LandmarkKind as K, ObjKind};
    let kind = match o.kind {
        ObjKind::Hall => 0,
        ObjKind::Landmark(K::Library) => 4,
        ObjKind::Landmark(K::FireStation) => 5,
        _ => return,
    };
    let base = o.level as i32 * crate::iso::height_unit();
    // The two faces the camera sees are +y (front 1) and +x (front 0). Put the
    // forecourt on the +y face unless the street is on +x.
    let on_x = o.front % 4 == 0;
    let (fx, fy) = if on_x {
        ((o.x + o.w) as f32 + 0.35, o.y as f32 + o.h as f32 * 0.5)
    } else {
        (o.x as f32 + o.w as f32 * 0.5, (o.y + o.h) as f32 + 0.35)
    };
    // Along the kerb, perpendicular to the front.
    let (ax, ay) = if on_x { (0.0, 1.0) } else { (1.0, 0.0) };
    let reach = if on_x { o.h as f32 } else { o.w as f32 };
    let at = |t: f32| cam.project(fx + ax * t * reach * 0.5, fy + ay * t * reach * 0.5, base);
    let pole = |fb: &mut Framebuffer, t: f32, h: i32, flag: Color, trim: Color| {
        let p = at(t);
        flagpole(fb, (p.0 as i32, p.1 as i32), h, flag, trim, (t * 3.0) as i32);
    };
    match kind {
        // The hall: three flagpoles, the middle one tallest.
        0 => {
            pole(fb, -0.9, 30, rgb(0x2c, 0x5c, 0xa8), rgb(0xf0, 0xf0, 0xf4));
            pole(fb, 0.0, 38, rgb(0xb8, 0x34, 0x34), rgb(0xf0, 0xf0, 0xf4));
            pole(fb, 0.9, 30, rgb(0xe0, 0xa0, 0x20), rgb(0x30, 0x34, 0x40));
        }
        // The courthouse: two flags and a pair of stone urns at the steps.
        1 => {
            pole(fb, -0.8, 34, rgb(0x2c, 0x5c, 0xa8), rgb(0xf0, 0xf0, 0xf4));
            pole(fb, 0.8, 34, rgb(0xb8, 0x34, 0x34), rgb(0xf0, 0xf0, 0xf4));
            for t in [-0.35, 0.35] {
                let p = at(t);
                let (x, y) = (p.0 as i32, p.1 as i32);
                fb.fill_rect(x - 2, y - 7, 5, 7, rgb(0xb8, 0xb4, 0xa8));
                fb.fill_rect(x - 3, y - 8, 7, 2, rgb(0xcc, 0xc8, 0xbc));
                fb.fill_rect(x - 2, y - 11, 5, 3, rgb(0x4c, 0x7a, 0x44));
            }
        }
        // The police station: a flag and the blue lamps either side of the door.
        2 => {
            pole(fb, -0.9, 30, rgb(0x2c, 0x5c, 0xa8), rgb(0xf0, 0xf0, 0xf4));
            let lit = glow > 0.35;
            for t in [-0.3, 0.3] {
                let p = at(t);
                let (x, y) = (p.0 as i32, p.1 as i32);
                fb.fill_rect(x, y - 13, 1, 13, rgb(0x30, 0x32, 0x3a));
                lamp_blue(fb, x, y - 15, lit);
            }
        }
        // The post office: a flag, and a pillar box at the kerb.
        3 => {
            pole(fb, -0.9, 30, rgb(0xb8, 0x34, 0x34), rgb(0xf0, 0xf0, 0xf4));
            let p = at(0.75);
            let (x, y) = (p.0 as i32, p.1 as i32);
            fb.fill_rect(x - 2, y - 9, 5, 9, rgb(0x2c, 0x5c, 0xa8));
            fb.fill_rect(x - 2, y - 10, 5, 2, rgb(0x3c, 0x70, 0xc4));
            fb.fill_rect(x - 1, y - 7, 3, 1, rgb(0x14, 0x20, 0x38));
            fb.put(x + 2, y - 4, rgb(0xf0, 0xd0, 0x50));
        }
        // The library: a single flag on the lawn.
        4 => pole(fb, -0.9, 26, rgb(0x5a, 0x8a, 0x4a), rgb(0xf0, 0xf0, 0xf4)),
        // The fire station: a flag and the red lamp above the engine doors.
        _ => {
            pole(fb, 0.9, 28, rgb(0xb8, 0x34, 0x34), rgb(0xf0, 0xf0, 0xf4));
            let p = at(-0.2);
            let (x, y) = (p.0 as i32, p.1 as i32);
            fb.fill_rect(x, y - 12, 1, 12, rgb(0x30, 0x32, 0x3a));
            let c = if glow > 0.35 { rgb(0xff, 0x60, 0x50) } else { rgb(0x90, 0x34, 0x30) };
            fb.fill_rect(x - 1, y - 14, 3, 3, c);
        }
    }
}

/// The square dressed for the rally and election night (static layer): bunting
/// in the two slates' colours round the edge and the stage at the back.
pub fn rally_static(fb: &mut Framebuffer, cam: &Camera, sq: &crate::spectacle::Square, slates: [Color; 2]) {
    crate::spectacle::banner_dress(fb, cam, sq, slates, false);
    crate::spectacle::stage(fb, cam, sq.stage_rect(), sq.level);
    // A slate-coloured banner on the stage's back wall, one each side.
    let (x0, y0, x1, _y1) = sq.stage_rect();
    let base = sq.level as i32 * crate::iso::height_unit();
    for (i, c) in slates.iter().enumerate() {
        let xa = if i == 0 { x0 + 0.1 } else { x1 - 0.55 };
        let q = [
            cam.project(xa, y0 + 0.12, base + 18),
            cam.project(xa + 0.45, y0 + 0.12, base + 18),
            cam.project(xa + 0.45, y0 + 0.12, base + 36),
            cam.project(xa, y0 + 0.12, base + 36),
        ];
        fb.fill_poly(&q, *c);
        fb.line(q[0], q[1], palette::shade(*c, 1.3));
    }
}

// ---------------------------------------------------------------------------
// Props (per composite, depth-tested)
// ---------------------------------------------------------------------------

/// An election poster on a stake: the slate's colour on top, a pale board with
/// a candidate's head and shoulders, a bar of print, on two wooden legs that
/// stand on the ground (with their shadow). B161: it was an 18x24 board, taller
/// than the people it was meant to persuade, with two stubs at its corners and
/// nothing under it, so it floated over the square like an icon. At the product
/// view's scale (a person is ~13 px) it is a 9x11 board on 4 px legs.
pub fn poster(p: &mut Pen, sx: i32, sy: i32, slate: Color) {
    let wood = rgb(0x4a, 0x38, 0x28);
    let ink = rgb(0x20, 0x1c, 0x1c);
    // Its shadow on the ground, and the legs standing in it.
    for dx in -5..=5 {
        p.blend(sx + dx + 2, sy, rgb(0x10, 0x18, 0x10), 0.28);
    }
    p.rect(sx - 3, sy - 4, 1, 4, wood);
    p.rect(sx + 2, sy - 4, 1, 4, wood);
    // The board.
    p.rect(sx - 5, sy - 15, 11, 12, ink);
    p.rect(sx - 4, sy - 14, 9, 10, rgb(0xff, 0xfc, 0xf0));
    p.rect(sx - 4, sy - 14, 9, 3, slate);
    p.rect(sx - 4, sy - 14, 9, 1, palette::shade(slate, 1.3));
    p.rect(sx - 1, sy - 10, 3, 3, rgb(0xe0, 0xb4, 0x88));
    p.rect(sx - 1, sy - 10, 3, 1, ink);
    p.rect(sx - 3, sy - 7, 7, 2, palette::shade(slate, 0.75));
    p.rect(sx - 3, sy - 5, 7, 1, rgb(0x70, 0x6c, 0x68));
}

/// A cat sitting on a ridge, facing left or right; at night its eyes glow.
pub fn cat(p: &mut Pen, sx: i32, sy: i32, coat: u8, face_right: bool, glow: f32, blink: bool) {
    let fur = [rgb(0x24, 0x22, 0x26), rgb(0x8a, 0x86, 0x84), rgb(0xc8, 0x84, 0x3c), rgb(0xe6, 0xe2, 0xdc)][coat as usize % 4];
    let dark = palette::shade(fur, 0.7);
    let d = if face_right { 1 } else { -1 };
    // Body (a sitting loaf), tail, head with two ears.
    p.rect(sx - 2, sy - 4, 5, 4, fur);
    p.rect(sx - 2 + d, sy - 7, 3, 3, fur);
    p.put(sx - 2 + d, sy - 8, fur);
    p.put(sx + d, sy - 8, fur);
    // The tail curls round the foot, away from the face.
    p.put(sx - 3 * d, sy - 1, dark);
    p.put(sx - 4 * d, sy - 2, dark);
    p.put(sx - 4 * d, sy - 3, dark);
    // Eyes: pale by day, a glow at night.
    let eye = if glow > 0.4 { rgb(0xd8, 0xff, 0x70) } else { rgb(0x80, 0xa0, 0x40) };
    if !blink {
        p.put(sx - 1 + d, sy - 6, eye);
        p.put(sx + 1 + d, sy - 6, eye);
    }
    p.put(sx - 1, sy - 1, dark);
    p.put(sx + 1, sy - 1, dark);
}

/// The children's lemonade stand: a table, a striped awning and a pitcher.
pub fn lemonade(p: &mut Pen, sx: i32, sy: i32) {
    let wood = rgb(0x9a, 0x78, 0x52);
    p.rect(sx - 7, sy - 5, 15, 2, wood);
    p.rect(sx - 6, sy - 3, 2, 3, palette::shade(wood, 0.8));
    p.rect(sx + 5, sy - 3, 2, 3, palette::shade(wood, 0.8));
    // Awning stripes, yellow and white.
    for i in 0..15 {
        let c = if (i / 2) % 2 == 0 { rgb(0xf0, 0xd8, 0x40) } else { rgb(0xf4, 0xf0, 0xe4) };
        p.put(sx - 7 + i, sy - 13, c);
        p.put(sx - 7 + i, sy - 12, c);
        p.put(sx - 7 + i, sy - 11, palette::shade(c, 0.85));
    }
    p.rect(sx - 7, sy - 13, 1, 9, rgb(0xd8, 0xd4, 0xc8));
    p.rect(sx + 7, sy - 13, 1, 9, rgb(0xd8, 0xd4, 0xc8));
    // Pitcher and cups.
    p.rect(sx - 2, sy - 9, 3, 4, rgb(0xf0, 0xe0, 0x58));
    p.put(sx - 2, sy - 9, rgb(0xf8, 0xf4, 0xe0));
    p.rect(sx + 2, sy - 7, 2, 2, rgb(0xf0, 0xe0, 0x58));
    // The sign: a lemon on a card.
    p.rect(sx + 9, sy - 7, 5, 5, rgb(0xf4, 0xf0, 0xe4));
    p.rect(sx + 10, sy - 6, 3, 3, rgb(0xf0, 0xd8, 0x40));
    p.put(sx + 11, sy - 7, rgb(0x4c, 0x8a, 0x44));
    p.rect(sx + 11, sy - 2, 1, 2, wood);
}

/// An angler's rod and line, and the bucket. The angler stands at `(sx, sy)`,
/// facing `dir` (toward the water).
pub fn rod(p: &mut Pen, sx: i32, sy: i32, dir: u8, t: f32) {
    // Screen direction of each tile direction: +x down-right, +y down-left.
    let (dx, dy): (i32, i32) = match dir % 4 {
        0 => (1, 1),
        1 => (-1, 1),
        2 => (-1, -1),
        _ => (1, -1),
    };
    let hand = (sx + dx, sy - 7);
    let tip = (sx + dx * 11, sy - 15 + dy);
    p.line(hand, tip, rgb(0x6a, 0x52, 0x38));
    // The line drops to the water, the float bobbing.
    let bob = ((t * 2.2).sin() * 0.6).round() as i32;
    let fl = (tip.0 + dx * 3, sy - 1 + dy * 2 + bob);
    p.line(tip, fl, rgb(0xe8, 0xe8, 0xf0));
    p.put(fl.0, fl.1, rgb(0xe0, 0x40, 0x30));
    // A bucket behind.
    let (bx, by) = (sx - dx * 5, sy);
    p.rect(bx - 2, by - 3, 4, 3, rgb(0x70, 0x76, 0x80));
    p.put(bx - 2, by - 4, rgb(0x90, 0x96, 0xa0));
}

/// The saxophone across the player, and the open case.
pub fn sax(p: &mut Pen, sx: i32, sy: i32, t: f32, face_right: bool) {
    let d = if face_right { 1 } else { -1 };
    let brass = rgb(0xe0, 0xb0, 0x38);
    let hi = rgb(0xff, 0xe0, 0x80);
    // Neck at the mouth, the body down the chest, the bell turned up.
    p.line((sx + d, sy - 10), (sx + d * 3, sy - 8), brass);
    p.line((sx + d * 3, sy - 8), (sx + d * 3, sy - 3), brass);
    p.put(sx + d * 4, sy - 3, brass);
    p.put(sx + d * 4, sy - 4, hi);
    p.put(sx + d * 5, sy - 4, brass);
    p.put(sx + d * 3, sy - 6, hi);
    // The open case.
    p.rect(sx - d * 8, sy - 1, 6, 2, rgb(0x2c, 0x2a, 0x30));
    p.put(sx - d * 7, sy - 1, rgb(0x8a, 0x20, 0x30));
    p.put(sx - d * 5, sy - 1, rgb(0xe8, 0xc8, 0x50));
    notes(p, sx + d * 4, sy - 12, t);
}

/// Music notes drifting up and away.
pub fn notes(p: &mut Pen, x: i32, y: i32, t: f32) {
    for k in 0..3 {
        let ph = (t * 0.55 + k as f32 / 3.0).fract();
        let nx = x + (k as f32 * 5.0 - 5.0 + (ph * 6.0).sin() * 2.0) as i32;
        let ny = y - (ph * 18.0) as i32;
        let c = rgb(0xf8, 0xf0, 0xd0);
        let a = (1.0 - ph).clamp(0.0, 1.0);
        p.blend(nx, ny, c, a);
        p.blend(nx, ny + 1, c, a);
        p.blend(nx - 1, ny + 2, c, a);
        p.blend(nx, ny + 2, c, a);
        p.blend(nx + 1, ny - 1, c, a * 0.8);
    }
}

/// The results board on election night: two columns of the slates' colours.
pub fn board(p: &mut Pen, sx: i32, sy: i32, slates: [Color; 2], lead: f32) {
    let wood = rgb(0x4a, 0x3c, 0x30);
    p.rect(sx - 8, sy - 3, 2, 3, wood);
    p.rect(sx + 6, sy - 3, 2, 3, wood);
    p.rect(sx - 9, sy - 21, 18, 18, rgb(0x24, 0x28, 0x34));
    p.rect(sx - 9, sy - 21, 18, 1, rgb(0x70, 0x78, 0x90));
    // Two bars growing with the count.
    let a = (6.0 + 8.0 * lead.clamp(0.0, 1.0)) as i32;
    let b = (14.0 - 6.0 * lead.clamp(0.0, 1.0)) as i32;
    p.rect(sx - 7, sy - 6 - a, 5, a, slates[0]);
    p.rect(sx + 2, sy - 6 - b, 5, b, slates[1]);
    p.rect(sx - 7, sy - 6 - a, 5, 1, palette::shade(slates[0], 1.3));
    p.rect(sx + 2, sy - 6 - b, 5, 1, palette::shade(slates[1], 1.3));
}

/// A traffic cone with tape (repair works).
pub fn barrier(p: &mut Pen, sx: i32, sy: i32) {
    for dx in [-7, 7] {
        p.rect(sx + dx - 1, sy - 5, 3, 5, rgb(0xf0, 0x70, 0x20));
        p.put(sx + dx, sy - 3, rgb(0xf4, 0xf0, 0xe4));
        p.put(sx + dx, sy - 6, rgb(0xf0, 0x70, 0x20));
    }
    // Hazard tape between the cones.
    for i in -6..=6 {
        let c = if (i / 2) % 2 == 0 { rgb(0xf0, 0xd0, 0x30) } else { rgb(0x30, 0x2c, 0x28) };
        p.put(sx + i, sy - 4, c);
    }
}

/// B124: the constable's office: a blue lamp on a post by the door (lit from
/// dusk), a white board with a navy band under it. About 2.4 m tall at the
/// person's ratio.
pub fn blue_lamp(p: &mut Pen, sx: i32, sy: i32, glow: f32) {
    let post = rgb(0x2a, 0x2c, 0x34);
    p.rect(sx, sy - 22, 1, 22, post);
    p.rect(sx - 1, sy - 1, 3, 1, post);
    // The lamp: a blue box with a white cap.
    let lit = glow > 0.3;
    let lamp = if lit { rgb(0x6c, 0xb4, 0xff) } else { rgb(0x2c, 0x5c, 0xb8) };
    p.rect(sx - 2, sy - 27, 5, 5, lamp);
    p.rect(sx - 1, sy - 26, 3, 3, palette::shade(lamp, 1.25));
    p.rect(sx - 2, sy - 28, 5, 1, rgb(0xf0, 0xf0, 0xf4));
    if lit {
        // The glow: a soft blue disc on the wall and the step behind it.
        for dy in -9..=9i32 {
            for dx in -9..=9i32 {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if d > 2.5 && d < 9.0 {
                    p.blend(sx + dx, sy - 25 + dy, lamp, 0.42 * (1.0 - d / 9.0));
                }
            }
        }
    }
    // The board.
    p.rect(sx - 5, sy - 18, 11, 5, rgb(0xf4, 0xf4, 0xf8));
    p.rect(sx - 5, sy - 16, 11, 1, rgb(0x22, 0x36, 0x6e));
    p.rect(sx - 4, sy - 17, 9, 1, rgb(0x22, 0x36, 0x6e));
}

/// A truck on the road: `kind` 0 repair crew (yellow, amber beacon), 1 post
/// van (white with a red band), 2 police car (white, blue lights).
pub fn vehicle(p: &mut Pen, sx: i32, sy: i32, kind: u8, along_x: bool, t: f32, glow: f32) {
    let (body, accent) = match kind {
        0 => (rgb(0xf0, 0xc0, 0x28), rgb(0x30, 0x34, 0x3c)),
        1 => (rgb(0xf0, 0xee, 0xe6), rgb(0xc0, 0x38, 0x34)),
        _ => (rgb(0xf0, 0xee, 0xe6), rgb(0x2c, 0x5c, 0xa8)),
    };
    // A 16 x 7 box on the road, seen from the front-left; mirrored by axis.
    let (bx, by) = (sx - 8, sy - 9);
    let flip = !along_x;
    p.rect(bx, by + 2, 16, 6, body);
    p.rect(bx, by + 2, 16, 1, palette::shade(body, 1.12));
    p.rect(bx, by + 7, 16, 1, palette::shade(body, 0.75));
    p.rect(bx + 3, by, 10, 3, palette::shade(body, 0.92));
    p.rect(bx + 4, by + 1, 3, 2, rgb(0x6a, 0x7a, 0x90));
    p.rect(bx + 9, by + 1, 3, 2, rgb(0x6a, 0x7a, 0x90));
    p.rect(bx, by + 5, 16, 1, accent);
    // Wheels.
    p.rect(bx + 2, by + 8, 3, 2, rgb(0x1c, 0x1c, 0x20));
    p.rect(bx + 11, by + 8, 3, 2, rgb(0x1c, 0x1c, 0x20));
    // The beacon.
    let on = ((t * 3.0) as i32) % 2 == 0;
    let (bc_a, bc_b) = if kind == 2 {
        (rgb(0x50, 0x90, 0xff), rgb(0xff, 0x50, 0x40))
    } else {
        (rgb(0xff, 0xb0, 0x30), rgb(0xff, 0xb0, 0x30))
    };
    let (la, lb) = if flip { (bx + 11, bx + 3) } else { (bx + 3, bx + 11) };
    p.put(la, by - 1, if on { bc_a } else { palette::shade(bc_a, 0.5) });
    p.put(lb, by - 1, if on { palette::shade(bc_b, 0.5) } else { bc_b });
    let _ = glow;
}

/// A fire engine: a red body with a white stripe, a ladder on the roof, two
/// flashing lights, and a hose to the building with a water arc.
pub fn engine(p: &mut Pen, sx: i32, sy: i32, t: f32, toward: (i32, i32)) {
    let red = rgb(0xc8, 0x28, 0x2c);
    let (bx, by) = (sx - 12, sy - 11);
    p.rect(bx, by + 3, 24, 7, red);
    p.rect(bx, by + 3, 24, 1, palette::shade(red, 1.25));
    p.rect(bx, by + 9, 24, 1, palette::shade(red, 0.7));
    // The cab and the locker doors.
    p.rect(bx + 1, by, 8, 4, palette::shade(red, 0.95));
    p.rect(bx + 2, by + 1, 6, 2, rgb(0x78, 0x8c, 0xa4));
    p.rect(bx, by + 6, 24, 1, rgb(0xf4, 0xf0, 0xe4));
    for k in 0..4 {
        p.rect(bx + 11 + k * 3, by + 4, 2, 2, palette::shade(red, 0.8));
    }
    // The ladder along the roof.
    p.rect(bx + 10, by + 1, 13, 1, rgb(0xd8, 0xd4, 0xc8));
    for k in 0..6 {
        p.put(bx + 11 + k * 2, by + 2, rgb(0xd8, 0xd4, 0xc8));
    }
    // Wheels.
    for wx in [3, 17] {
        p.rect(bx + wx, by + 10, 4, 3, rgb(0x1c, 0x1c, 0x20));
        p.put(bx + wx + 1, by + 11, rgb(0x90, 0x92, 0x98));
    }
    // Lights, alternating.
    let on = ((t * 4.0) as i32) % 2 == 0;
    p.put(bx + 2, by - 1, if on { rgb(0xff, 0x50, 0x40) } else { rgb(0x80, 0x30, 0x2c) });
    p.put(bx + 6, by - 1, if on { rgb(0x80, 0x30, 0x2c) } else { rgb(0xff, 0x50, 0x40) });
    // The hose: a sagging line to the wall, and the jet arcing over.
    let (tx, ty) = toward;
    p.line((sx + 6, sy - 2), (tx, ty + 4), rgb(0xd8, 0xc0, 0x40));
    for k in 0..14 {
        let f = (k as f32 + (t * 9.0).fract()) / 14.0;
        let x = sx as f32 + 10.0 + (tx - sx - 10) as f32 * f;
        let y = sy as f32 - 14.0 + (ty - sy + 6) as f32 * f - (f * (1.0 - f) * 4.0 * 14.0);
        p.blend(x as i32, y as i32, rgb(0xb0, 0xd8, 0xff), 0.85);
    }
}

// ---------------------------------------------------------------------------
// Fire, smoke, haze
// ---------------------------------------------------------------------------

/// A puff of smoke: a clean pixel-art blob, two tones (lit upper left, shaded
/// lower right), a hard edge and no dither (D151). It fades by being thinner
/// (`alpha`), never by speckle.
fn puff(p: &mut Pen, cx: f32, cy: f32, r: f32, col: Color, alpha: f32) {
    let (x0, x1) = ((cx - r).floor() as i32, (cx + r).ceil() as i32);
    let (y0, y1) = ((cy - r).floor() as i32, (cy + r).ceil() as i32);
    let a = (alpha * 1.3).clamp(0.0, 0.8);
    if a < 0.05 {
        return;
    }
    let lit = palette::shade(col, 1.25);
    let shade = palette::shade(col, 0.8);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            if dx * dx + dy * dy > r * r {
                continue;
            }
            let c = if dx + dy < -r * 0.35 { lit } else if dx + dy > r * 0.45 { shade } else { col };
            p.blend(x, y, c, a);
        }
    }
}

/// D211: a smoke puff lit from below by the fire: its lower half warms toward
/// a dull orange by `under` (0..1), most at the bottom edge.
fn puff_lit(p: &mut Pen, cx: f32, cy: f32, r: f32, col: Color, alpha: f32, under: f32) {
    if under < 0.03 {
        puff(p, cx, cy, r, col, alpha);
        return;
    }
    let (x0, x1) = ((cx - r).floor() as i32, (cx + r).ceil() as i32);
    let (y0, y1) = ((cy - r).floor() as i32, (cy + r).ceil() as i32);
    let a = (alpha * 1.3).clamp(0.0, 0.8);
    if a < 0.05 {
        return;
    }
    let lit = palette::shade(col, 1.25);
    let shade = palette::shade(col, 0.8);
    let glow = rgb(0xc8, 0x5a, 0x22);
    let under = under.min(1.0);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            if dx * dx + dy * dy > r * r {
                continue;
            }
            let c = if dx + dy < -r * 0.35 { lit } else if dx + dy > r * 0.45 { shade } else { col };
            let low = (dy / r.max(0.5)).clamp(0.0, 1.0);
            let c = palette::mix(c, glow, under * (0.25 + 0.75 * low) * 0.85);
            p.blend(x, y, c, a);
        }
    }
}

/// How far through a blaze the roof falls in. The same moment the sim swaps
/// the standing building for the burnt shell (`sim::ending_fx::FIRE_COLLAPSE`).
const COLLAPSE: f32 = 0.5;

/// One flame: a licking tongue, red at the base, orange, then a yellow tip.
/// Its height and lean are re-rolled about nine times a second, the way flame
/// jumps, with a smooth sway between; `lean` is the wind bending the tip.
fn flame(p: &mut Pen, x: i32, y: i32, size: f32, t: f32, seed: f32, lean: f32, max_h: i32) {
    let w = (6.0 * size).max(3.0);
    let h = ((13.0 * size) as i32).min(max_h).max(3);
    lick(p, x as f32 - w * 0.5, x as f32 + w * 0.5, y, h, t, seed, lean, 1.0);
}

/// B123 stage 2: a sheet of flame rolling out of an opening `x0..x1` at
/// `base` and up the wall, `h` px at full height. Not a sticker: the edge is
/// ragged and re-rolled about nine times a second, the sheet splits into two
/// or three licks above its middle, a lick sometimes tears off and floats a
/// few px above the tip, and the whole sheet sways and bends downwind. The
/// colours run white-yellow at the root, orange, red at the edges and the
/// tips; `heat` (0..1) cools it (a fire getting going or dying back).
fn lick(p: &mut Pen, x0: f32, x1: f32, base: i32, h: i32, t: f32, seed: f32, lean: f32, heat: f32) {
    if h < 2 || x1 - x0 < 1.0 {
        return;
    }
    let tq = (t * 9.0 + seed * 13.0).floor() as i32;
    let sd = (seed * 977.0) as i32;
    let jump = h01(tq, sd, 0x51);
    let flick = 0.72 + 0.4 * jump + 0.18 * (t * 5.3 + seed * 7.0).sin();
    // (The flicker only ever shortens a tongue: callers cap the height.)
    let h = ((h as f32) * flick.min(1.0)).round().max(2.0) as i32;
    let mid = (x0 + x1) * 0.5;
    let half0 = (x1 - x0) * 0.5;
    // Where the sheet splits: two licks, sometimes three.
    let licks = 2 + (h01(tq, sd, 0x55) > 0.6) as i32;
    let sway_ph = t * 6.0 + seed * 3.0;
    let hot = heat.clamp(0.0, 1.0);
    let white = rgb(0xff, 0xf4, 0xb8);
    let yellow = rgb(0xff, 0xd8, 0x48);
    let orange = rgb(0xff, 0x8c, 0x1c);
    let red = rgb(0xd8, 0x38, 0x14);
    let deep = rgb(0x9c, 0x20, 0x10);
    for k in 0..h {
        let f = k as f32 / h as f32;
        // The sheet narrows upward, bulging a little just above the opening.
        let bulge = 1.0 + 0.25 * (std::f32::consts::PI * (f * 1.6).min(1.0)).sin();
        let ragged = 0.75 + 0.5 * h01(tq * 7 + k, sd, 0x52);
        let half = half0 * bulge * (1.0 - f).powf(0.8) * ragged + 0.5;
        let off = lean * f * f * 4.0 + (sway_ph + f * 3.5).sin() * f * 1.8 + (jump - 0.5) * f * 3.0;
        let cx = mid + off;
        let (lo, hi) = ((cx - half).round() as i32, (cx + half).round() as i32);
        for x in lo..=hi {
            let rel = (x as f32 - cx) / half.max(0.5);
            // Above the middle the sheet tears into licks: gaps between them.
            if f > 0.45 {
                let lane = ((rel + 1.0) * 0.5 * licks as f32).fract();
                let gap = (f - 0.45) / 0.55 * 0.9;
                if (lane - 0.5).abs() > 0.5 - gap * 0.5 {
                    continue;
                }
            }
            let edge = rel.abs();
            let c = if f < 0.18 && edge < 0.55 {
                if hot > 0.6 { white } else { yellow }
            } else if f < 0.45 {
                if edge < 0.45 { yellow } else if edge < 0.8 { orange } else { red }
            } else if f < 0.8 {
                if edge < 0.35 { orange } else { red }
            } else if edge < 0.5 {
                red
            } else {
                deep
            };
            let c = if hot < 0.45 && c == white { yellow } else if hot < 0.3 && c == yellow { orange } else { c };
            p.put(x, base - k, c);
        }
    }
    // A torn-off lick floating above the tip now and then.
    if h01(tq, sd, 0x57) > 0.55 && h > 6 {
        let lift = 2 + (h01(tq, sd, 0x58) * 4.0) as i32;
        let x = (mid + lean * 4.0 + (h01(tq, sd, 0x59) - 0.5) * half0) as i32;
        let y = base - h - lift;
        p.put(x, y, red);
        p.put(x, y - 1, deep);
        if half0 > 3.0 {
            p.put(x + 1, y, orange);
        }
    }
}

/// One window pane of the building on fire: its screen box and its exact glass
/// pixels (the art's own, so a blown-out window matches the glass).
#[derive(Clone, Debug)]
pub struct FirePane {
    pub rect: Rect,
    pub px: Vec<(i32, i32)>,
}

/// One window's fire: when it catches, how hot it gets, when it dies.
struct PaneFire {
    ignite: f32,
    out: f32,
    /// 0.6..1.3: how big this window's flames run.
    vigour: f32,
    /// Floors above the first window that caught (negative below it).
    floor: i32,
}

/// A building on fire. Everything is a function of the sim's fire state:
/// `stage` 0 the first smoke, 1 the blaze with `u` the sim's progress through
/// it, 2 the aftermath (the shell smoulders, the last licks die, crews work),
/// 3 a burnt-down shell standing (smoke, a few embers).
///
/// B123 stage 2: the fire starts in **one window** low on the building and
/// **climbs floor by floor** (a fire spreads up: the floor above catches long
/// before the next bay along, the floor below hardly at all). Each window
/// first seeps smoke at its top, then its glass goes and **flame rolls out of
/// the top of the opening and up the wall** — a ragged sheet that splits into
/// licks, its own size and rhythm per window — reaching into the window above
/// once the room is fully alight. **Soot chars the wall above** each window,
/// spreading and darkening the longer it burns, and stays when the window is
/// out. **Smoke pours** from the burning windows up the face and from the roof
/// once the top floor goes, joining a dark column that leans downwind; the
/// roof itself catches and falls in at [`COLLAPSE`]. The fire dies back where
/// it started first.
pub fn fire(p: &mut Pen, cam: &Camera, f: &FireLook, t: f32, wind: (f32, f32), glow: f32, panes: &[FirePane]) -> crate::firelight::FireGlow {
    let _ = cam;
    // D211: what is alight, for the fire's light.
    let mut lit = crate::firelight::FireGlow::default();
    let wall_key = p.key;
    // How far through the whole fire we are, 0..1: the blaze is the middle.
    let p01 = match f.stage {
        0 => f.u * 0.05,
        1 => f.u,
        _ => 1.0,
    };
    let after = if f.stage == 2 { f.u } else if f.stage == 3 { 0.5 + 0.5 * f.u } else { 0.0 };
    let lean = (wind.0 * 2.0).clamp(-3.0, 3.0);
    let tq = (t * 9.0).floor() as i32;
    let soot = rgb(0x14, 0x10, 0x0e);
    let smoke_dark = rgb(0x2c, 0x29, 0x27);
    let (mut sx_sum, mut sx_n, mut sy_min) = (0i32, 0i32, i32::MAX);
    let mut puffs: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut roof_smoke = false;
    if !panes.is_empty() {
        let (mut bx0, mut by0, mut bx1, mut by1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for q in panes {
            bx0 = bx0.min(q.rect.x0);
            bx1 = bx1.max(q.rect.x1);
            by0 = by0.min(q.rect.y0);
            by1 = by1.max(q.rect.y1);
        }
        let bw = (bx1 - bx0).max(1) as f32;
        let rects: Vec<Rect> = panes.iter().map(|q| q.rect).collect();
        let storey = crate::emergency::storey_px(&rects).unwrap_or(30.0).clamp(12.0, 60.0);
        // The first window: low on the building, picked from the lowest third.
        let mut low: Vec<usize> = (0..panes.len()).collect();
        low.sort_by_key(|&i| -(panes[i].rect.y0 + panes[i].rect.y1));
        let pick = low[((h01(f.x, f.y, 0xA1) * (low.len() as f32 / 3.0).max(1.0)) as usize).min(low.len() - 1)];
        let (ox, oy) = (
            (panes[pick].rect.x0 + panes[pick].rect.x1) as f32 * 0.5,
            (panes[pick].rect.y0 + panes[pick].rect.y1) as f32 * 0.5,
        );
        // Each window's timing: floors up first, then along, down last.
        let plan: Vec<PaneFire> = panes
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let r = q.rect;
                let (pcx, pcy) = ((r.x0 + r.x1) as f32 * 0.5, (r.y0 + r.y1) as f32 * 0.5);
                let floor = ((oy - pcy) / storey).round() as i32;
                let along = (pcx - ox).abs() / bw;
                let hs = h01(i as i32, f.x * 7 + f.y, 0xA3);
                // A building fire takes a few floors above the room it
                // started in, one below, and half the face along: never the
                // whole of a tall facade.
                let reach_x = (bw * 0.55).max(36.0);
                if (pcx - ox).abs() > reach_x || floor > 3 || floor < -1 {
                    return PaneFire { ignite: 9.0, out: 9.0, vigour: 0.0, floor };
                }
                // Up first (a floor every ~0.07), along the floor a little
                // slower, each room in its own time.
                let ignite = if floor >= 0 {
                    0.015 + 0.07 * floor as f32 + 0.17 * along + 0.1 * hs
                } else if hs < 0.45 {
                    0.4 + 0.12 * (-floor) as f32 + 0.2 * along
                } else {
                    9.0
                };
                let ignite = if i == pick { 0.0 } else { ignite };
                let out = (ignite + 0.42 + 0.18 * h01(i as i32, f.y, 0xA4)).min(0.96);
                PaneFire { ignite, out, vigour: 0.6 + 0.7 * h01(i as i32, f.x + 3 * f.y, 0xA6), floor }
            })
            .collect();
        let top_floor = plan.iter().filter(|q| q.ignite < 2.0).map(|q| q.floor).max().unwrap_or(0);
        let top_limit = by0 - (storey * 1.3) as i32;
        let mut tx = (i32::MAX, i32::MIN);
        // Soot and char first (on the wall), then the openings, then the flames
        // on top, so a lick from below passes over the soot of the window above.
        for pass in 0..3 {
            for (i, q) in panes.iter().enumerate() {
                let pf = &plan[i];
                let r = q.rect;
                let (pw, ph) = (r.x1 - r.x0, r.y1 - r.y0);
                let cxp = (r.x0 + r.x1) / 2;
                let seeping = p01 >= pf.ignite - 0.05 && p01 < pf.ignite;
                if p01 < pf.ignite - 0.05 {
                    continue;
                }
                let age = (p01 - pf.ignite).max(0.0);
                let burning = p01 >= pf.ignite && p01 < pf.out && f.stage < 2;
                // 0..1: getting going, full, dying back.
                let heat = ((age / 0.07).clamp(0.0, 1.0) * ((pf.out - p01) / 0.08).clamp(0.0, 1.0)).max(0.0);
                match pass {
                    0 if !seeping => {
                        // Soot: a fan up the wall, wider and darker the longer
                        // the window burned (it stays when the window is out).
                        let burnt = (p01.min(pf.out) - pf.ignite).max(0.0) + if f.stage >= 2 { 0.2 } else { 0.0 };
                        let tall = ((burnt / 0.25).clamp(0.15, 1.0) * storey * 1.05) as i32;
                        let dark = (0.35 + burnt * 1.4).min(0.85);
                        for k in 0..tall {
                            let fk = k as f32 / tall.max(1) as f32;
                            let half = (pw as f32 * (0.5 + 0.45 * fk)) as i32;
                            let a = dark * (1.0 - fk).powf(1.3);
                            for dx in -half..=half {
                                let edge = (dx.abs() as f32 / half.max(1) as f32).powi(2);
                                let ragged = h01(cxp + dx, r.y0 - k, 0xC5) * 0.35;
                                p.blend(cxp + dx, r.y0 - 1 - k, soot, (a * (1.0 - edge) - ragged).max(0.0));
                            }
                        }
                        // Charred frame round the opening.
                        for x in r.x0 - 1..=r.x1 {
                            p.blend(x, r.y0 - 1, soot, dark);
                            p.blend(x, r.y1, soot, dark * 0.6);
                        }
                    }
                    1 => {
                        if seeping {
                            // Smoke from the top of a window not yet alight;
                            // the glass glows dull orange behind it.
                            let gl = ((p01 - (pf.ignite - 0.05)) / 0.05).clamp(0.0, 1.0);
                            for &(x, y) in &q.px {
                                if h01(x, y + tq, 0xD3) < 0.25 * gl {
                                    p.blend(x, y, rgb(0xc0, 0x50, 0x18), 0.5 * gl);
                                }
                            }
                            puffs.push((cxp as f32, r.y0 as f32, 0.5 * gl * pf.vigour, i as f32));
                            lit.add(cxp as f32, r.y0 as f32, 0.08 * gl, 0.0);
                            continue;
                        }
                        // The glass is gone: the room behind is black, and in a
                        // burning room the fire fills it from the floor up.
                        for &(x, y) in &q.px {
                            p.put(x, y, rgb(0x14, 0x0e, 0x0c));
                        }
                        if burning {
                            for &(x, y) in &q.px {
                                let col_h = (0.35 + 0.65 * heat * (0.6 + 0.4 * h01(x + tq * 3, r.y0 + r.x0, 0xD1))) * ph as f32;
                                let from_sill = (r.y1 - 1 - y) as f32;
                                if from_sill > col_h {
                                    continue;
                                }
                                let fr = from_sill / col_h.max(1.0);
                                let c = if fr < 0.35 { rgb(0xff, 0xe8, 0x90) } else if fr < 0.7 { rgb(0xff, 0x9c, 0x28) } else { rgb(0xd8, 0x44, 0x1c) };
                                p.put(x, y, c);
                            }
                        } else {
                            // Burnt out: the glow dying at the sill.
                            let ember = ((1.0 - after * 2.2).max(0.0) * 0.6 + 0.15 * (1.0 - p01).max(0.0)) * (0.7 + 0.3 * (t * 3.0 + i as f32).sin());
                            if ember > 0.05 {
                                lit.add(cxp as f32, r.y1 as f32, 0.06 * ember, 0.0);
                                for &(x, y) in &q.px {
                                    if y >= r.y1 - 2 && h01(x, y, 0xD7) < 0.7 {
                                        p.put(x, y, rgb((0x50 as f32 + 0x90 as f32 * ember) as u8, (0x18 as f32 + 0x40 as f32 * ember) as u8, 0x10));
                                    }
                                }
                            }
                        }
                        sx_sum += cxp;
                        sx_n += 1;
                        sy_min = sy_min.min(r.y0);
                    }
                    2 if burning => {
                        // The flame out of the top of the window and up the
                        // wall: the window's own size and rhythm; a room fully
                        // alight reaches the window above.
                        let reach = storey * (0.45 + 0.75 * heat) * pf.vigour;
                        let max_h = (r.y0 + 2 - top_limit).max(0) as f32;
                        let h = reach.min(max_h).min(storey * 1.35) as i32;
                        let widen = 0.5 + 0.25 * heat;
                        lick(
                            p,
                            r.x0 as f32 - pw as f32 * (widen - 0.5),
                            r.x1 as f32 + pw as f32 * (widen - 0.5),
                            r.y0 + 1,
                            h,
                            t,
                            i as f32 * 1.7 + pf.vigour * 5.0,
                            lean,
                            heat,
                        );
                        lit.add(cxp as f32, r.y0 as f32 - h as f32 * 0.3, heat * pf.vigour, h as f32);
                        if heat > 0.25 {
                            puffs.push((cxp as f32 + lean * 2.0, (r.y0 - h) as f32, heat * pf.vigour, i as f32));
                        }
                        if pf.floor == top_floor {
                            tx = (tx.0.min(r.x0), tx.1.max(r.x1));
                            roof_smoke = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        // The roof catches once the top floor is alight, burns along the
        // eaves and falls in at `COLLAPSE` in a burst.
        let roof_in = ((p01 - 0.28) / 0.12).clamp(0.0, 1.0);
        let roof_out = ((0.9 - p01) / 0.14).clamp(0.0, 1.0);
        if tx.1 > tx.0 && roof_in > 0.0 && roof_out > 0.0 && f.stage < 2 {
            let burst = 1.0 + 0.7 * (1.0 - ((p01 - COLLAPSE - 0.03).abs() / 0.07)).clamp(0.0, 1.0);
            let sink = if p01 > COLLAPSE { 4 } else { -2 };
            let span = (tx.1 - tx.0) as f32;
            // Separate tongues along the eaves, never a flat sheet.
            let n = ((span / 11.0) as i32 + 1).clamp(1, 7);
            for k in 0..n {
                let hs = h01(k, f.x + f.y, 0xB3);
                let cx = tx.0 as f32 + span * (k as f32 + 0.5) / n as f32 + (hs - 0.5) * 4.0;
                let half = (span / n as f32 * 0.42).clamp(2.5, 6.0);
                let h = ((storey * (0.6 + 0.6 * hs) * burst * (0.4 + 0.6 * roof_in) * roof_out) as i32).min((by0 + sink - top_limit).max(0));
                if h >= (half * 1.6) as i32 {
                    lit.add(cx, (by0 + sink) as f32 - h as f32 * 0.3, 0.5 * roof_out * roof_in, h as f32);
                    lick(p, cx - half, cx + half, by0 + sink, h, t, hs * 9.0 + k as f32, lean, 1.0);
                }
            }
        }
        if f.stage >= 2 {
            roof_smoke = true;
        }
        let _ = by1;
    }
    let (rx, ry) = if sx_n > 0 { (sx_sum / sx_n, sy_min) } else { (0, 0) };
    // Smoke from the windows themselves: small dark puffs rolling up the face
    // from each burning window, drifting downwind as they climb.
    p.key = u16::MAX;
    let lean_px = (wind.0 * 4.0 + 1.0).clamp(-6.0, 9.0);
    // D211: the underside of the smoke takes the fire's light: orange just
    // over the flames, strongest at night, fading as the smoke climbs.
    let under = (lit.heat / 6.0).min(1.0) * (0.3 + 0.7 * glow.clamp(0.0, 1.0)) * if f.stage < 2 { 1.0 } else { 0.35 };
    puffs.sort_by(|a, b| b.2.total_cmp(&a.2));
    for &(x, y, s, seed) in puffs.iter().take(10) {
        for k in 0..3 {
            let ph = ((t * 0.35) + k as f32 / 3.0 + seed * 0.37).fract();
            let rise = ph * (14.0 + 18.0 * s);
            let r = 1.5 + ph * (3.0 + 2.5 * s);
            let a = (1.0 - ph) * (0.35 + 0.35 * s.min(1.0));
            puff_lit(p, x + ph * ph * lean_px * 2.5 + ((t * 1.3 + seed).sin()), y - 2.0 - rise, r, smoke_dark, a, under * (1.0 - ph) * s.min(1.0));
        }
    }
    // The column: from the roof once the top floor is alight (else from the
    // burning windows), dark and thick, leaning away downwind.
    let strength = match f.stage {
        0 => 0.2 + 0.5 * f.u,
        1 => {
            let up = (p01 / 0.2).clamp(0.0, 1.0);
            let down = 1.0 - ((p01 - 0.75).max(0.0) / 0.25) * 0.55;
            0.35 + 0.6 * up * down
        }
        2 => 0.45 * (1.0 - f.u),
        _ => 0.3 * (1.0 - f.u) + 0.08,
    };
    if strength > 0.03 && sx_n > 0 {
        let top = if roof_smoke { ry.min(sy_min) - 6 } else { ry };
        let n = (9.0 + 9.0 * strength) as i32;
        for k in 0..n {
            let ph = ((t * 0.12) + k as f32 / n as f32).fract();
            let rise = 4.0 + ph * (60.0 + 80.0 * strength);
            let drift = ph * ph * lean_px * 8.0 + ((t * 0.9 + k as f32).sin() * 2.0);
            let r = 3.0 + ph * (9.0 + 8.0 * strength);
            // Near-black where it leaves the fire, greying and thinning as it
            // climbs and spreads; each puff rolls a little on its own.
            let g = 0x26 as f32 + ph * 0x5c as f32;
            let col = rgb(g as u8, (g * 0.97) as u8, (g * 0.94) as u8);
            let a = (1.0 - ph).powf(1.2) * (0.32 + 0.4 * strength);
            let wob = (h01(k, tq / 3, 0xE1) - 0.5) * (2.0 + 6.0 * ph);
            let warm = under * (1.0 - ph).powi(2);
            puff_lit(p, rx as f32 + drift + wob, top as f32 - rise, r, col, a, warm);
            if ph > 0.3 {
                // The billow beside it.
                let side = if k % 2 == 0 { 1.0 } else { -1.0 };
                puff_lit(p, rx as f32 + drift + wob + side * r * 0.7, top as f32 - rise + r * 0.35, r * 0.7, col, a * 0.8, warm);
            }
        }
    }
    p.key = wall_key;
    lit
}

/// A chimney plume from a works.
pub fn stack(p: &mut Pen, cam: &Camera, s: &Stack, t: f32, wind: (f32, f32)) {
    p.key = u16::MAX;
    let base = s.level as i32 * crate::iso::height_unit();
    let q = s.at.unwrap_or_else(|| {
        let q = cam.project(s.x, s.y, base + s.wall + 12);
        (q.0 as f32, q.1 as f32)
    });
    let (sx, sy) = (q.0, q.1);
    // B165: a few soft puffs, spaced up the column and drifting with the wind, each
    // small at the lip, growing and thinning as it rises: a plume, not a blob.
    let n = 6 + (3.0 * s.strength) as i32;
    let lean = (wind.0 * 3.0 + 1.0).clamp(-5.0, 7.0);
    let rise = 30.0 + 26.0 * s.strength;
    for k in 0..n {
        let ph = ((t * 0.045) + k as f32 / n as f32).fract();
        let r = 2.2 + ph * (4.2 + 4.0 * s.strength);
        let col = if s.scrubbed { rgb(0xe8, 0xea, 0xee) } else { rgb(0x84, 0x80, 0x7c) };
        let a = (1.0 - ph) * (1.0 - ph * 0.5) * if s.scrubbed { 0.42 } else { 0.40 + 0.22 * s.strength };
        let wob = ((t * 0.6 + k as f32 * 2.1).sin()) * (0.6 + ph * 1.6);
        puff(p, sx as f32 + ph * ph * lean * 7.0 + wob, sy as f32 - ph * rise, r, col, a);
    }
}

/// The smog's veil over the land (B52, reshaped by B66): an **even** wash over
/// everything the air stands over, faded a little toward the near ground so it
/// still reads as depth, and dithered so it reads as air rather than a gradient
/// fill.
///
/// It used to be a brown-grey disc centred on the industrial ground, which on
/// any coast or plain with the works in a corner of the frame read as a blob
/// floating in that corner. Air is not a disc: it lies over the whole land.
///
/// `r` is the box being composited, `band` the land band `(top, bottom)` on
/// screen (the veil stops at the land line — the sky has its own haze), and
/// `strength` 0..1 the weather's and the sim's smog.
pub fn haze(fb: &mut Framebuffer, r: Rect, band: (i32, i32), strength: f32, tint: [f32; 3]) {
    if strength < 0.03 {
        return;
    }
    let r = r.intersect(&fb.clip()).intersect(&Rect::new(0, band.0, fb.w as i32, band.1));
    if r.is_empty() {
        return;
    }
    let col = rgb(
        (0x9c as f32 * tint[0]).min(255.0) as u8,
        (0x8a as f32 * tint[1]).min(255.0) as u8,
        (0x66 as f32 * tint[2]).min(255.0) as u8,
    );
    let (top, bottom) = band;
    let span = (bottom - top).max(1) as f32;
    // B261: the wash used to blend every pixel in floats (three lerps and clamps
    // a pixel, ~10 ns). In a row the coverage takes only four values (the dither
    // repeats every four columns), and a blended channel is a function of the
    // channel under it, so a wide row builds four 256-entry tables per channel
    // with the very same arithmetic as `palette::blend` and looks pixels up.
    // A narrow row is not worth the tables and blends directly.
    let mut lut: Vec<[u8; 256]> = Vec::new();
    let (cr, cg, cb) = (palette::r(col), palette::g(col), palette::b(col));
    for y in r.y0..r.y1 {
        // 0 at the near ground under your feet, 1 up at the land line: the air
        // is thickest looking across the city, thinnest straight down.
        let far = (((bottom - y) as f32) / span).clamp(0.0, 1.0);
        let a = strength * (0.28 + 0.26 * far);
        let cov_at = |x: i32| -> f32 {
            // A quarter-step dither breaks the banding a flat wash would show.
            let dith = (((x & 3) * 4 + (y & 3)) as f32 / 16.0 - 0.5) * 0.03;
            (a + dith).clamp(0.0, 0.7)
        };
        if r.x1 - r.x0 < 96 || crate::b261_off("haze") {
            for x in r.x0..r.x1 {
                fb.put_blended(x, y, col, cov_at(x));
            }
            continue;
        }
        // lut[phase * 3 + channel][channel value] for the four dither phases.
        lut.clear();
        lut.resize(12, [0u8; 256]);
        for ph in 0..4i32 {
            let cov = cov_at(ph);
            for (ci, cs) in [cr, cg, cb].into_iter().enumerate() {
                let t = &mut lut[ph as usize * 3 + ci];
                for v in 0..256usize {
                    t[v] = if cov <= 0.0 {
                        v as u8
                    } else {
                        palette::clamp_u8(v as f32 + (cs as f32 - v as f32) * cov)
                    };
                }
            }
        }
        let x0 = r.x0.max(fb.bounds().x0);
        let x1 = r.x1.min(fb.bounds().x1);
        let row = fb.row_mut(y, x0, x1);
        for (k, px) in row.iter_mut().enumerate() {
            let ph = ((x0 + k as i32) & 3) as usize * 3;
            let d = *px;
            *px = (d & 0xFF00_0000)
                | ((lut[ph][palette::r(d) as usize] as u32) << 16)
                | ((lut[ph + 1][palette::g(d) as usize] as u32) << 8)
                | lut[ph + 2][palette::b(d) as usize] as u32;
        }
    }
}

/// The veil over the far plain above the land line (B269): whole at the line, where it meets
/// [`haze`]'s thickest row, and gone by the hills' upper edge (`far_top`, a row per column). It used
/// to stop dead at the line: a straight step across every head at night, when the veil's colour is
/// not the land's.
pub fn haze_far(fb: &mut Framebuffer, r: Rect, line: i32, far_top: &[f32], strength: f32, tint: [f32; 3]) {
    if strength < 0.03 || far_top.len() != fb.w {
        return;
    }
    let r = r.intersect(&fb.clip()).intersect(&Rect::new(0, 0, fb.w as i32, line));
    let lowest = far_top.iter().copied().fold(f32::MAX, f32::min) as i32;
    let col = rgb(
        (0x9c as f32 * tint[0]).min(255.0) as u8,
        (0x8a as f32 * tint[1]).min(255.0) as u8,
        (0x66 as f32 * tint[2]).min(255.0) as u8,
    );
    for y in r.y0.max(lowest)..r.y1 {
        for x in r.x0..r.x1 {
            let top = far_top[x as usize];
            if y as f32 <= top {
                continue;
            }
            let t = ((y as f32 + 1.0 - top) / (line as f32 - top).max(1.0)).clamp(0.0, 1.0);
            let dith = (((x & 3) * 4 + (y & 3)) as f32 / 16.0 - 0.5) * 0.03;
            let cov = strength * (0.28 + 0.26) * t * t * (3.0 - 2.0 * t) + dith * t;
            if cov > 0.0 {
                fb.put_blended(x, y, col, cov.min(0.7));
            }
        }
    }
}

/// `(1 - d2) ^ 1.3` for d2 in 0..1, tabulated once (B61d).
fn falloff_table() -> &'static [f32; 1024] {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[f32; 1024]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0f32; 1024];
        for (i, slot) in t.iter_mut().enumerate() {
            let d2 = i as f32 / 1023.0;
            *slot = (1.0 - d2).powf(1.3);
        }
        t
    })
}

/// The bounds a prop may touch, for damage.
pub fn prop_bounds(cam: &Camera, map: &TileMap, pr: &CivicProp) -> Rect {
    let (sx, sy) = ground(cam, map, pr.x, pr.y);
    let sy = sy - pr.lift;
    match pr.kind {
        PropKind::Engine => Rect::new(sx - 30, sy - 60, sx + 60, sy + 12),
        PropKind::Excavator => Rect::new(sx - 46, sy - 56, sx + 46, sy + 18),
        PropKind::Truck | PropKind::PoliceCar | PropKind::PostVan => Rect::new(sx - 12, sy - 14, sx + 12, sy + 6),
        PropKind::Sax | PropKind::Notes => Rect::new(sx - 14, sy - 34, sx + 16, sy + 6),
        PropKind::Rod => Rect::new(sx - 12, sy - 22, sx + 24, sy + 6),
        PropKind::Lemonade => Rect::new(sx - 10, sy - 16, sx + 18, sy + 4),
        PropKind::Board => Rect::new(sx - 11, sy - 24, sx + 11, sy + 2),
        PropKind::BlueLamp => Rect::new(sx - 10, sy - 36, sx + 11, sy + 2),
        _ => Rect::new(sx - 10, sy - 16, sx + 10, sy + 4),
    }
}

pub fn fire_bounds(cam: &Camera, f: &FireLook) -> Rect {
    let base = f.level as i32 * crate::iso::height_unit();
    let top = base + f.wall.max(16);
    let roof = cam.project(f.x as f32 + f.w as f32 * 0.5, f.y as f32 + f.h as f32 * 0.5, top);
    let lo = cam.project((f.x + f.w) as f32, (f.y + f.h) as f32, base);
    let left = cam.project(f.x as f32, (f.y + f.h) as f32, base);
    let right = cam.project((f.x + f.w) as f32, f.y as f32, base);
    // The walls, the roof flames (up to ~45 px above the roof) and the smoke
    // column (up to ~165 px) leaning downwind.
    let body = Rect::new(left.0 as i32 - 16, roof.1 as i32 - 190, right.0 as i32 + 70, lo.1 as i32 + 8);
    // B93: after dark the flames light the walls and the street round them with
    // a glow; it flickers every frame and must be repainted away when the fire
    // goes out.
    let c = cam.project(f.x as f32 + f.w as f32 * 0.5, (f.y + f.h) as f32, base + 10);
    let glow = crate::spectacle::Light { x: c.0, y: c.1, r: 110.0, rgb: [0.0; 3], k: 1.0 }.bounds();
    body.union(&glow)
}

pub fn stack_bounds(cam: &Camera, s: &Stack) -> Rect {
    let base = s.level as i32 * crate::iso::height_unit();
    let q = s.at.unwrap_or_else(|| {
        let q = cam.project(s.x, s.y, base + s.wall + 12);
        (q.0 as f32, q.1 as f32)
    });
    Rect::new(q.0 as i32 - 26, q.1 as i32 - 110, q.0 as i32 + 60, q.1 as i32 + 6)
}

#[cfg(test)]
mod b261_haze_tests {
    use super::*;

    /// B261: the table-driven wash must equal the per-pixel float blend it replaced, bit for bit.
    #[test]
    fn haze_with_tables_equals_the_float_blend() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut rnd = move |m: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as u32 % m.max(1)
        };
        for case in 0..60 {
            let (w, h) = (300usize, 120usize);
            let mut a = Framebuffer::new(w, h);
            for p in a.px_mut().iter_mut() {
                *p = (rnd(256) << 24) | (rnd(256) << 16) | (rnd(256) << 8) | rnd(256);
            }
            let mut b = a.clone();
            let x0 = rnd(150) as i32;
            let r = Rect::new(x0, rnd(40) as i32, x0 + 1 + rnd(150) as i32, 40 + rnd(80) as i32);
            let strength = [0.03f32, 0.05, 0.2, 0.55, 1.0][case % 5];
            let tint = [0.4 + rnd(60) as f32 / 100.0, 0.5, 1.0 + rnd(20) as f32 / 100.0];
            let band = (10, 110);
            a.set_clip(Rect::new(rnd(40) as i32, 0, 260, 120));
            b.set_clip(a.clip());
            haze(&mut a, r, band, strength, tint);
            // The reference: the loop as it was.
            let rr = r.intersect(&b.clip()).intersect(&Rect::new(0, band.0, b.w as i32, band.1));
            let col = rgb(
                (0x9c as f32 * tint[0]).min(255.0) as u8,
                (0x8a as f32 * tint[1]).min(255.0) as u8,
                (0x66 as f32 * tint[2]).min(255.0) as u8,
            );
            let span = (band.1 - band.0).max(1) as f32;
            if strength >= 0.03 && !rr.is_empty() {
                for y in rr.y0..rr.y1 {
                    let far = (((band.1 - y) as f32) / span).clamp(0.0, 1.0);
                    let al = strength * (0.28 + 0.26 * far);
                    for x in rr.x0..rr.x1 {
                        let dith = (((x & 3) * 4 + (y & 3)) as f32 / 16.0 - 0.5) * 0.03;
                        b.put_blended(x, y, col, (al + dith).clamp(0.0, 0.7));
                    }
                }
            }
            assert!(a.px() == b.px(), "case {case}: rect {r:?} strength {strength}");
        }
    }
}
