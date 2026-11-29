//! B245 (H238 problem 2): the city under the desktop icons on XFCE and MATE.
//!
//! xfdesktop (XFCE) and caja (MATE) draw the backdrop *and* the icons into one
//! opaque, 24-bit desktop window, so a wallpaper window is either under it
//! (invisible) or over it (icons hidden). Neither can be made transparent
//! (xfdesktop 4.20's window is depth 24 even with the compositor on).
//!
//! What this does instead, with the reader's window kept *above* the desktop
//! window (clicks already pass through it to the icons below):
//!
//! 1. sets the desktop's backdrop to one solid **key colour** (xfconf for
//!    xfdesktop, gsettings for caja), after saving the user's values to
//!    `$XDG_STATE_HOME/citylive-2/desktop-backdrop.saved`; they are put back when
//!    the reader stops, at the next start after a crash, and by
//!    `citylive-iso-x11 --restore-desktop` (uninstall);
//! 2. reads the desktop window's own rendering through XComposite (automatic
//!    redirection, so it works with or without a compositing manager) and keeps
//!    it current with XDamage: hover, selection, renames, new files, drags;
//! 3. turns it into an icon layer (key colour = transparent, a soft edge for the
//!    anti-aliased label pixels) and draws that over the city in the reader's
//!    image, for the rectangles either side changed.
//!
//! `--no-icons` / `CITYLIVE_X11_ICONS=off` turn it off (the city then covers the
//! icons, the pre-B245 behaviour).

use std::path::PathBuf;
use std::process::Command;

use render::Rect;
use x11rb::connection::Connection;
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::damage::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, ConnectionExt as _};

/// The backdrop colour the icons are keyed against: a dusky blue-grey close to
/// the city's own evening colours, so a label's anti-aliased edge (part icon,
/// part key) blends into the city instead of leaving a bright halo.
pub const KEY: [u8; 3] = [43, 51, 69];
/// Channel distance at or below which a pixel is the key (transparent).
const KEY_TOL: i32 = 6;
/// Distance over which an edge pixel fades from transparent to opaque.
const KEY_RAMP: i32 = 24;
/// A layer more opaque than this is not keyed any more (the user picked a new
/// backdrop in the settings): key it again.
const LOST_KEY_PERCENT: u64 = 45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKind {
    Xfdesktop,
    Caja,
}

impl HostKind {
    pub fn from_class(class: &str) -> Option<Self> {
        let c = class.to_ascii_lowercase();
        if c.contains("xfdesktop") {
            Some(Self::Xfdesktop)
        } else if c.contains("caja") || c == "desktop_window" {
            Some(Self::Caja)
        } else {
            None
        }
    }
}

/// Is the feature on? (`CITYLIVE_X11_ICONS=off` turns it off.)
pub fn enabled_by_env() -> bool {
    !matches!(
        std::env::var("CITYLIVE_X11_ICONS").unwrap_or_default().to_ascii_lowercase().as_str(),
        "off" | "0" | "no" | "false"
    )
}

// ---------------------------------------------------------------------------
// Saving, keying and restoring the backdrop settings.

/// One setting as it was before we keyed it: `None` value = it did not exist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saved {
    /// xfconf: property path, then `xfconf-query -s` arguments (`-t T -s V` pairs).
    Xfconf { prop: String, value: Option<Vec<(String, String)>> },
    /// gsettings: schema, key, the printed value.
    Gsettings { schema: String, key: String, value: String },
}

pub fn state_file() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    base.join("citylive-2/desktop-backdrop.saved")
}

/// The state file's text: one setting per line, fields separated by tabs.
pub fn format_saved(list: &[Saved]) -> String {
    let mut s = String::from("# CityLive keyed the desktop backdrop; these are the values to put back (B245)\n");
    for it in list {
        match it {
            Saved::Xfconf { prop, value: None } => s.push_str(&format!("xfconf\t{prop}\t-\n")),
            Saved::Xfconf { prop, value: Some(v) } => {
                let parts: Vec<String> = v.iter().map(|(t, x)| format!("{t}={x}")).collect();
                s.push_str(&format!("xfconf\t{prop}\t{}\n", parts.join(",")));
            }
            Saved::Gsettings { schema, key, value } => s.push_str(&format!("gsettings\t{schema}\t{key}\t{value}\n")),
        }
    }
    s
}

pub fn parse_saved(text: &str) -> Vec<Saved> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["xfconf", prop, "-"] => out.push(Saved::Xfconf { prop: prop.to_string(), value: None }),
            ["xfconf", prop, v] => {
                let pairs = v
                    .split(',')
                    .filter_map(|p| p.split_once('=').map(|(t, x)| (t.to_string(), x.to_string())))
                    .collect();
                out.push(Saved::Xfconf { prop: prop.to_string(), value: Some(pairs) });
            }
            ["gsettings", schema, key, value] => out.push(Saved::Gsettings {
                schema: schema.to_string(),
                key: key.to_string(),
                value: value.to_string(),
            }),
            _ => {}
        }
    }
    out
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What `xfconf-query -p P` prints, as `-t T -s V` pairs (None = unset).
/// Scalars print the value; arrays "Value is an array with N items:" then one
/// value per line. The types are what xfdesktop uses for these keys.
pub fn parse_xfconf_value(prop: &str, out: &str) -> Vec<(String, String)> {
    let ty = if prop.ends_with("/rgba1") || prop.ends_with("/rgba2") {
        "double"
    } else if prop.ends_with("/last-image") {
        "string"
    } else {
        "int"
    };
    let lines: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.first().is_some_and(|l| l.starts_with("Value is an array")) {
        lines[1..].iter().map(|v| (ty.to_string(), v.to_string())).collect()
    } else {
        lines.first().map(|v| vec![(ty.to_string(), v.to_string())]).unwrap_or_default()
    }
}

fn xfconf_get(prop: &str) -> Option<Vec<(String, String)>> {
    run("xfconf-query", &["-c", "xfce4-desktop", "-p", prop]).map(|o| parse_xfconf_value(prop, &o))
}

fn xfconf_set(prop: &str, vals: &[(String, String)]) -> bool {
    let mut args: Vec<String> = vec!["-c".into(), "xfce4-desktop".into(), "-p".into(), prop.into(), "-n".into()];
    for (t, _) in vals {
        args.push("-t".into());
        args.push(t.clone());
    }
    for (_, v) in vals {
        args.push("-s".into());
        args.push(v.clone());
    }
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    run("xfconf-query", &a).is_some()
}

/// The xfdesktop properties to key: every workspace of every monitor, plus any
/// backdrop property set that already exists (a monitor not plugged in now).
pub fn xfconf_props(monitors: &[String], workspaces: u32, existing: &str) -> Vec<String> {
    let mut bases: Vec<String> = Vec::new();
    for m in monitors {
        for w in 0..workspaces.max(1) {
            bases.push(format!("/backdrop/screen0/monitor{m}/workspace{w}"));
        }
    }
    for line in existing.lines() {
        let p = line.split_whitespace().next().unwrap_or("");
        if let Some(base) = p.strip_suffix("/image-style") {
            if base.starts_with("/backdrop/") && !bases.iter().any(|b| b == base) {
                bases.push(base.to_string());
            }
        }
    }
    let mut props = Vec::new();
    for b in bases {
        for k in ["image-style", "color-style", "rgba1"] {
            props.push(format!("{b}/{k}"));
        }
    }
    props
}

fn key_vals(prop: &str) -> Vec<(String, String)> {
    if prop.ends_with("/rgba1") {
        KEY.iter()
            .map(|c| ("double".to_string(), format!("{:.6}", *c as f64 / 255.0)))
            .chain(std::iter::once(("double".to_string(), "1.000000".to_string())))
            .collect()
    } else {
        // image-style 0 = none, color-style 0 = solid.
        vec![("int".to_string(), "0".to_string())]
    }
}

const CAJA_KEYS: [(&str, &str); 3] = [
    ("picture-options", "'none'"),
    ("color-shading-type", "'solid'"),
    ("primary-color", "'#2b3345'"),
];

/// Is this saved value our own key (so never something to put back)?
fn is_key_value(s: &Saved) -> bool {
    match s {
        Saved::Xfconf { prop, value: Some(v) } => {
            let k = key_vals(prop);
            v.len() == k.len()
                && v.iter().zip(&k).all(|((_, a), (_, b))| match (a.parse::<f64>(), b.parse::<f64>()) {
                    (Ok(x), Ok(y)) => (x - y).abs() < 0.002,
                    _ => a == b,
                })
        }
        Saved::Gsettings { key, value, .. } => CAJA_KEYS.iter().any(|(k, v)| k == key && v == value),
        _ => false,
    }
}

/// `fresh` (just read) merged with `previous` (what we saved before): a setting
/// that now holds our own key keeps its previously saved value; one the user
/// changed since is adopted.
pub fn merge_saved(fresh: Vec<Saved>, previous: &[Saved]) -> Vec<Saved> {
    let same = |a: &Saved, b: &Saved| match (a, b) {
        (Saved::Xfconf { prop: p, .. }, Saved::Xfconf { prop: q, .. }) => p == q,
        (Saved::Gsettings { schema: s, key: k, .. }, Saved::Gsettings { schema: t, key: l, .. }) => s == t && k == l,
        _ => false,
    };
    fresh
        .into_iter()
        .map(|f| {
            if is_key_value(&f) {
                previous.iter().find(|p| same(p, &f)).cloned().unwrap_or(f)
            } else {
                f
            }
        })
        .collect()
}

/// Key the desktop's backdrop; returns the values to put back. `previous` is
/// what an earlier keying saved (re-keying never adopts our own key colour as
/// the user's setting).
pub fn key_backdrop(kind: HostKind, monitors: &[String], workspaces: u32, previous: &[Saved]) -> Option<Vec<Saved>> {
    let mut saved = Vec::new();
    match kind {
        HostKind::Xfdesktop => {
            let existing = run("xfconf-query", &["-c", "xfce4-desktop", "-l"])?;
            for prop in xfconf_props(monitors, workspaces, &existing) {
                saved.push(Saved::Xfconf { value: xfconf_get(&prop), prop });
            }
            let saved_m = merge_saved(saved, previous);
            saved = saved_m;
            // Save first, so a crash between here and the restore loses nothing.
            write_saved(&saved);
            for s in &saved {
                if let Saved::Xfconf { prop, .. } = s {
                    xfconf_set(prop, &key_vals(prop));
                }
            }
        }
        HostKind::Caja => {
            for (k, _) in CAJA_KEYS {
                let v = run("gsettings", &["get", "org.mate.background", k])?;
                saved.push(Saved::Gsettings {
                    schema: "org.mate.background".into(),
                    key: k.into(),
                    value: v.trim().to_string(),
                });
            }
            saved = merge_saved(saved, previous);
            write_saved(&saved);
            for (k, v) in CAJA_KEYS {
                run("gsettings", &["set", "org.mate.background", k, v]);
            }
        }
    }
    Some(saved)
}

fn write_saved(list: &[Saved]) {
    let p = state_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&p, format_saved(list));
}

/// Put the saved values back and forget them.
pub fn restore(list: &[Saved]) {
    for s in list {
        match s {
            Saved::Xfconf { prop, value: None } => {
                run("xfconf-query", &["-c", "xfce4-desktop", "-p", prop, "-r"]);
            }
            Saved::Xfconf { prop, value: Some(v) } => {
                xfconf_set(prop, v);
            }
            Saved::Gsettings { schema, key, value } => {
                run("gsettings", &["set", schema, key, value]);
            }
        }
    }
    let _ = std::fs::remove_file(state_file());
}

/// Restore what a previous run left keyed (a crash, a SIGKILL), if anything.
pub fn restore_leftover() -> bool {
    match std::fs::read_to_string(state_file()) {
        Ok(t) => {
            let list = parse_saved(&t);
            restore(&list);
            println!("x11 icons: restored the desktop backdrop a previous run had keyed ({} settings)", list.len());
            true
        }
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------
// The icon layer.

/// Turn the desktop window's pixels (BGRX) into layer pixels: alpha in the top
/// byte, 0 where the key shows.
pub fn key_out(px: u32) -> u32 {
    let (r, g, b) = (((px >> 16) & 0xFF) as i32, ((px >> 8) & 0xFF) as i32, (px & 0xFF) as i32);
    let d = (r - KEY[0] as i32).abs().max((g - KEY[1] as i32).abs()).max((b - KEY[2] as i32).abs());
    if d <= KEY_TOL {
        return 0;
    }
    let a = (((d - KEY_TOL) * 255) / KEY_RAMP).min(255) as u32;
    (a << 24) | (px & 0x00FF_FFFF)
}

/// `layer` over `city` (both 0x??RRGGBB; the layer's top byte is its alpha).
#[inline]
pub fn over(city: u32, layer: u32) -> u32 {
    let a = layer >> 24;
    if a == 0 {
        return city | 0xFF00_0000;
    }
    if a == 255 {
        return layer | 0xFF00_0000;
    }
    let mix = |s: u32| -> u32 {
        let c = (city >> s) & 0xFF;
        let l = (layer >> s) & 0xFF;
        ((l * a + c * (255 - a) + 127) / 255) << s
    };
    0xFF00_0000 | mix(16) | mix(8) | mix(0)
}

/// The desktop window we read the icons from.
pub struct IconHost {
    pub kind: HostKind,
    pub win: xproto::Window,
    /// Its position and size in root coordinates.
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pixmap: xproto::Pixmap,
    damage: damage::Damage,
    /// Layer pixels, `w * h`, alpha in the top byte.
    pub layer: Vec<u32>,
    saved: Vec<Saved>,
    monitors: Vec<String>,
    workspaces: u32,
    started: std::time::Instant,
}

/// Look for a desktop-icons window (not ours) covering most of the screen.
pub fn find_host<C: Connection>(
    conn: &C,
    root: xproto::Window,
    ours: xproto::Window,
    type_atom: xproto::Atom,
    desktop_atom: xproto::Atom,
) -> Option<(xproto::Window, HostKind)> {
    let tree = conn.query_tree(root).ok()?.reply().ok()?;
    let geo = conn.get_geometry(root).ok()?.reply().ok()?;
    let screen_area = geo.width as u64 * geo.height as u64;
    // Desktop windows are top level, sometimes one level down (a WM frame).
    let mut cands: Vec<xproto::Window> = tree.children.clone();
    for c in &tree.children {
        if let Ok(Ok(t)) = conn.query_tree(*c).map(|c| c.reply()) {
            cands.extend(t.children);
        }
    }
    for w in cands {
        if w == ours {
            continue;
        }
        let Ok(Ok(attr)) = conn.get_window_attributes(w).map(|c| c.reply()) else { continue };
        if attr.map_state != xproto::MapState::VIEWABLE {
            continue;
        }
        let Ok(Ok(cls)) = conn
            .get_property(false, w, xproto::AtomEnum::WM_CLASS, xproto::AtomEnum::STRING, 0, 64)
            .map(|c| c.reply())
        else {
            continue;
        };
        let class = String::from_utf8_lossy(&cls.value).replace('\0', " ");
        let Some(kind) = class.split_whitespace().find_map(HostKind::from_class) else { continue };
        let is_desktop = conn
            .get_property(false, w, type_atom, xproto::AtomEnum::ATOM, 0, 8)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.value32().into_iter().flatten().any(|a| a == desktop_atom))
            .unwrap_or(false);
        let Ok(Ok(g)) = conn.get_geometry(w).map(|c| c.reply()) else { continue };
        if is_desktop && (g.width as u64 * g.height as u64) * 2 >= screen_area {
            return Some((w, kind));
        }
    }
    None
}

impl IconHost {
    /// Key the backdrop and start reading the window. `None` when the X server
    /// lacks Composite/Damage or the desktop's settings tool is missing.
    pub fn start<C: Connection>(
        conn: &C,
        root: xproto::Window,
        win: xproto::Window,
        kind: HostKind,
        monitors: Vec<String>,
        workspaces: u32,
    ) -> Option<Self> {
        conn.composite_query_version(0, 4).ok()?.reply().ok()?;
        conn.damage_query_version(1, 1).ok()?.reply().ok()?;
        let saved = key_backdrop(kind, &monitors, workspaces, &[])?;
        conn.composite_redirect_window(win, composite::Redirect::AUTOMATIC).ok()?;
        let damage = conn.generate_id().ok()?;
        conn.damage_create(damage, win, damage::ReportLevel::RAW_RECTANGLES).ok()?;
        let _ = conn.change_window_attributes(
            win,
            &xproto::ChangeWindowAttributesAux::new().event_mask(xproto::EventMask::STRUCTURE_NOTIFY),
        );
        let mut h = Self {
            kind,
            win,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            pixmap: x11rb::NONE,
            damage,
            layer: Vec::new(),
            saved,
            monitors,
            workspaces,
            started: std::time::Instant::now(),
        };
        h.rename(conn, root).ok()?;
        println!(
            "x11 icons: drawing {:?}'s icons over the city (window {win}, {}x{} at {},{}); backdrop keyed, the old one is restored on exit",
            kind, h.w, h.h, h.x, h.y
        );
        Some(h)
    }

    /// (Re)name the window's pixmap after a resize and size the layer.
    pub fn rename<C: Connection>(&mut self, conn: &C, root: xproto::Window) -> Result<(), Box<dyn std::error::Error>> {
        if self.pixmap != x11rb::NONE {
            let _ = conn.free_pixmap(self.pixmap);
        }
        let g = conn.get_geometry(self.win)?.reply()?;
        let t = conn.translate_coordinates(self.win, root, 0, 0)?.reply()?;
        self.x = t.dst_x as i32;
        self.y = t.dst_y as i32;
        self.w = g.width as u32;
        self.h = g.height as u32;
        self.pixmap = conn.generate_id()?;
        conn.composite_name_window_pixmap(self.win, self.pixmap)?;
        self.layer = vec![0; self.w as usize * self.h as usize];
        Ok(())
    }

    /// Re-read `r` (window coordinates) from the desktop window into the layer.
    /// Returns the opaque pixel count of that area.
    pub fn read<C: Connection>(&mut self, conn: &C, r: Rect) -> u64 {
        let (x0, y0) = (r.x0.max(0), r.y0.max(0));
        let (x1, y1) = (r.x1.min(self.w as i32), r.y1.min(self.h as i32));
        if x1 <= x0 || y1 <= y0 {
            return 0;
        }
        let Ok(Ok(img)) = conn
            .get_image(
                xproto::ImageFormat::Z_PIXMAP,
                self.pixmap,
                x0 as i16,
                y0 as i16,
                (x1 - x0) as u16,
                (y1 - y0) as u16,
                !0,
            )
            .map(|c| c.reply())
        else {
            return 0;
        };
        let rw = (x1 - x0) as usize;
        let mut opaque = 0u64;
        if img.data.len() < rw * (y1 - y0) as usize * 4 {
            return 0;
        }
        for (row, y) in (y0..y1).enumerate() {
            let src = &img.data[row * rw * 4..(row + 1) * rw * 4];
            let o = y as usize * self.w as usize + x0 as usize;
            for (i, px) in src.chunks_exact(4).enumerate() {
                let p = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                let l = key_out(p);
                if l >> 24 != 0 {
                    opaque += 1;
                }
                self.layer[o + i] = l;
            }
        }
        opaque
    }

    /// Read the whole window. If the key is gone (the user picked another
    /// backdrop), key it again, adopting their choice as the value to restore.
    pub fn read_all<C: Connection>(&mut self, conn: &C) {
        let all = Rect::new(0, 0, self.w as i32, self.h as i32);
        let opaque = self.read(conn, all);
        let area = (self.w as u64 * self.h as u64).max(1);
        // Right after keying, xfdesktop/caja may not have repainted yet.
        if opaque * 100 > area * LOST_KEY_PERCENT && self.started.elapsed() > std::time::Duration::from_secs(8) {
            println!("x11 icons: the backdrop is not keyed any more (a new wallpaper chosen?); keying it again");
            if let Some(s) = key_backdrop(self.kind, &self.monitors, self.workspaces, &self.saved) {
                self.saved = s;
            }
        }
    }

    pub fn repair<C: Connection>(&self, conn: &C) {
        let _ = conn.damage_subtract(self.damage, x11rb::NONE, x11rb::NONE);
    }

    pub fn is_ours(&self, damage: damage::Damage) -> bool {
        damage == self.damage
    }

    /// Composite `rect` (union-image coordinates) of `city` with the layer into
    /// `screen`; `(ux, uy)` is the union's root origin.
    #[allow(clippy::too_many_arguments)]
    pub fn compose(&self, city: &[u32], screen: &mut [u32], uw: usize, uh: usize, ux: i32, uy: i32, rect: Rect) {
        let (x0, y0) = (rect.x0.max(0) as usize, rect.y0.max(0) as usize);
        let (x1, y1) = ((rect.x1.max(0) as usize).min(uw), (rect.y1.max(0) as usize).min(uh));
        let lw = self.w as usize;
        for y in y0..y1 {
            let ly = y as i32 + uy - self.y;
            let row = y * uw;
            for x in x0..x1 {
                let lx = x as i32 + ux - self.x;
                let l = if ly >= 0 && lx >= 0 && (lx as usize) < lw && (ly as u32) < self.h {
                    self.layer[ly as usize * lw + lx as usize]
                } else {
                    0
                };
                screen[row + x] = over(city[row + x], l);
            }
        }
    }

    /// Stop: free the X resources and put the backdrop back.
    pub fn stop<C: Connection>(&mut self, conn: &C) {
        let _ = conn.damage_destroy(self.damage);
        let _ = conn.free_pixmap(self.pixmap);
        let _ = conn.composite_unredirect_window(self.win, composite::Redirect::AUTOMATIC);
        restore(&self.saved);
        self.saved.clear();
        println!("x11 icons: the desktop backdrop is restored");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_transparent_and_icons_are_opaque() {
        let k = (KEY[0] as u32) << 16 | (KEY[1] as u32) << 8 | KEY[2] as u32;
        assert_eq!(key_out(k) >> 24, 0);
        assert_eq!(key_out(k + 0x0003_0201) >> 24, 0, "within the tolerance");
        assert_eq!(key_out(0x00FF_FFFF) >> 24, 255, "white label text");
        assert_eq!(key_out(0x0000_0000) >> 24, 255, "black outline");
        let edge = key_out(k + 0x000F_0000) >> 24; // 15 off in red: an edge pixel
        assert!(edge > 0 && edge < 255, "edge alpha {edge}");
    }

    #[test]
    fn over_blends() {
        assert_eq!(over(0x0011_2233, 0), 0xFF11_2233);
        assert_eq!(over(0x0011_2233, 0xFF44_5566), 0xFF44_5566);
        let half = over(0x0000_0000, 0x80FF_FFFF);
        assert!((0x7F..=0x81).contains(&((half >> 16) & 0xFF)));
    }

    #[test]
    fn saved_settings_round_trip() {
        let list = vec![
            Saved::Xfconf { prop: "/backdrop/screen0/monitorDP-1/workspace0/image-style".into(), value: None },
            Saved::Xfconf {
                prop: "/backdrop/screen0/monitorDP-1/workspace0/rgba1".into(),
                value: Some(vec![("double".into(), "0.1".into()), ("double".into(), "1.0".into())]),
            },
            Saved::Gsettings { schema: "org.mate.background".into(), key: "primary-color".into(), value: "'#3c8f25'".into() },
        ];
        assert_eq!(parse_saved(&format_saved(&list)), list);
    }

    #[test]
    fn rekeying_never_saves_the_key_as_the_users_value() {
        let prop = "/backdrop/screen0/monitorDP-1/workspace0/rgba1".to_string();
        let original = Saved::Xfconf { prop: prop.clone(), value: Some(vec![("double".into(), "0.5".into()); 4]) };
        let keyed_now = Saved::Xfconf { prop: prop.clone(), value: Some(key_vals(&prop)) };
        assert_eq!(merge_saved(vec![keyed_now], std::slice::from_ref(&original)), vec![original.clone()]);
        // A colour the user chose since is adopted.
        let chosen = Saved::Xfconf { prop: prop.clone(), value: Some(vec![("double".into(), "0.9".into()); 4]) };
        assert_eq!(merge_saved(vec![chosen.clone()], &[original]), vec![chosen]);
    }

    #[test]
    fn xfconf_values_parse() {
        let arr = "Value is an array with 4 items:\n\n0.170000\n0.200000\n0.270000\n1.000000\n";
        let v = parse_xfconf_value("/backdrop/screen0/monitorX/workspace0/rgba1", arr);
        assert_eq!(v.len(), 4);
        assert_eq!(v[0], ("double".to_string(), "0.170000".to_string()));
        let s = parse_xfconf_value("/backdrop/screen0/monitorX/workspace0/image-style", "5\n");
        assert_eq!(s, vec![("int".to_string(), "5".to_string())]);
    }

    #[test]
    fn every_monitor_and_workspace_is_keyed() {
        let existing = "/backdrop/screen0/monitorHDMI-1/workspace0/image-style  5\n/last-settings-migration-version 1\n";
        let p = xfconf_props(&["DP-1".into()], 2, existing);
        assert!(p.contains(&"/backdrop/screen0/monitorDP-1/workspace1/rgba1".to_string()));
        assert!(p.contains(&"/backdrop/screen0/monitorHDMI-1/workspace0/color-style".to_string()));
        assert_eq!(p.len(), 3 * 3);
    }

    #[test]
    fn host_kinds() {
        assert_eq!(HostKind::from_class("xfdesktop"), Some(HostKind::Xfdesktop));
        assert_eq!(HostKind::from_class("Caja"), Some(HostKind::Caja));
        assert_eq!(HostKind::from_class("desktop_window"), Some(HostKind::Caja));
        assert_eq!(HostKind::from_class("nemo-desktop"), None);
    }
}
