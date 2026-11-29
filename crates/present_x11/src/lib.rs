//! X11 desktop wallpaper for CityLive Iso: a thin reader of the main pipeline
//! (B245, D175/D188).
//!
//! Before B245 this crate was its own ~1,300-line render loop with no sky,
//! weather, day/night, clouds or water, so XFCE, Cinnamon, MATE and GNOME on
//! Xorg showed a frozen daytime city. Now it does only the desktop's part:
//!
//! 1. finds the monitors (RandR 1.5 monitors, then CRTCs, then the screen);
//! 2. writes them to the heads file and starts the full pipeline as a child
//!    (`citylive-iso --export-shm <dir> --headless <dir>/heads`, see
//!    `present::headless`), which runs every feature and publishes one
//!    shared-memory frame per monitor;
//! 3. copies each frame's damaged rectangles into one MIT-SHM image spanning
//!    the union and `XShmPutImage`s just those rectangles onto a desktop-type
//!    window below everything (or the root pixmap with `--root`).
//!
//! Pure-Rust x11rb (no libxcb). The window is mapped only when the first frame
//! has arrived, so the desktop keeps its own wallpaper while the city is founded
//! instead of showing black.

pub mod icons;
pub mod procstat;

use std::ffi::OsString;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use present::headless::{self, HeadSpec};
use present::reader::{self, CostMeter, HeadFrame, PipelineChild};
use render::Rect;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, AtomEnum, ConnectionExt as _, PropMode};
use x11rb::wrapper::ConnectionExt as _;

pub static TERMINATING: AtomicBool = AtomicBool::new(false);

extern "C" fn sig_handler(_: libc::c_int) {
    TERMINATING.store(true, Ordering::Relaxed);
}

pub fn setup_signal_handlers() {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = sig_handler as *const () as usize;
        libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
        libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
    }
}

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_STATE,
        _NET_WM_STATE_STICKY,
        _NET_WM_STATE_BELOW,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_DESKTOP,
        _NET_WM_NAME,
        _NET_NUMBER_OF_DESKTOPS,
        UTF8_STRING,
        _XROOTPMAP_ID,
        ESETROOT_PMAP_ID,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
    }
}

#[derive(Clone, Debug)]
pub struct ReaderX11Config {
    /// Draw into the root window's background pixmap (`_XROOTPMAP_ID`) instead
    /// of a desktop window.
    pub root_mode: bool,
    /// Exit cleanly after this many seconds (0 = run until stopped).
    pub seconds: f64,
    /// Print the reader's and the pipeline's cost every 10 s and at exit.
    pub stats: bool,
    /// Options forwarded to the pipeline (`--save`, `--fps`, `--time`, ...).
    pub pipeline_args: Vec<OsString>,
    /// Frames and heads file (default `$XDG_RUNTIME_DIR/citylive-iso/x11`).
    pub dir: Option<PathBuf>,
    /// Do not start a pipeline; show the frames one already writes into `dir`.
    pub no_spawn: bool,
    /// B245: draw XFCE's / MATE's desktop icons over the city (`icons.rs`).
    pub icons: bool,
}

impl Default for ReaderX11Config {
    fn default() -> Self {
        Self {
            root_mode: false,
            seconds: 0.0,
            stats: false,
            pipeline_args: Vec::new(),
            dir: None,
            no_spawn: false,
            icons: icons::enabled_by_env(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// The monitors and the rectangle they span, in root coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnionGeometry {
    pub min_x: i32,
    pub min_y: i32,
    pub union_w: u32,
    pub union_h: u32,
    pub monitors: Vec<Monitor>,
}

/// The union of `monitors` (at least one).
pub fn union_of(monitors: Vec<Monitor>) -> UnionGeometry {
    let min_x = monitors.iter().map(|m| m.x).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| m.y).min().unwrap_or(0);
    let max_x = monitors.iter().map(|m| m.x + m.width as i32).max().unwrap_or(1);
    let max_y = monitors.iter().map(|m| m.y + m.height as i32).max().unwrap_or(1);
    UnionGeometry {
        min_x,
        min_y,
        union_w: (max_x - min_x).max(1) as u32,
        union_h: (max_y - min_y).max(1) as u32,
        monitors,
    }
}

/// The heads file entries for these monitors (X11 has no logical scaling).
pub fn heads_for(g: &UnionGeometry) -> Vec<HeadSpec> {
    g.monitors
        .iter()
        .map(|m| HeadSpec::new(&m.name, m.x, m.y, m.width, m.height, 1))
        .collect()
}

pub fn detect_monitors<C: Connection>(
    conn: &C,
    root: xproto::Window,
    screen: &xproto::Screen,
) -> Result<UnionGeometry, Box<dyn std::error::Error>> {
    let mut monitors = Vec::new();

    let randr_supported = conn
        .extension_information(randr::X11_EXTENSION_NAME)?
        .is_some();
    if randr_supported {
        if let Ok(ver) = conn.randr_query_version(1, 5)?.reply() {
            if (ver.major_version > 1) || (ver.major_version == 1 && ver.minor_version >= 5) {
                if let Ok(reply) = conn.randr_get_monitors(root, true)?.reply() {
                    for m in reply.monitors {
                        let name = conn
                            .get_atom_name(m.name)?
                            .reply()
                            .map(|r| String::from_utf8_lossy(&r.name).to_string())
                            .unwrap_or_else(|_| "monitor".to_string());
                        if m.width == 0 || m.height == 0 {
                            continue;
                        }
                        monitors.push(Monitor {
                            name,
                            x: m.x as i32,
                            y: m.y as i32,
                            width: m.width as u32,
                            height: m.height as u32,
                            primary: m.primary,
                        });
                    }
                }
            }
        }

        if monitors.is_empty() {
            if let Ok(res) = conn.randr_get_screen_resources_current(root)?.reply() {
                for (i, &crtc) in res.crtcs.iter().enumerate() {
                    if let Ok(c) = conn.randr_get_crtc_info(crtc, res.config_timestamp)?.reply() {
                        if c.mode != 0 && c.width > 0 && c.height > 0 {
                            monitors.push(Monitor {
                                name: format!("CRTC-{i}"),
                                x: c.x as i32,
                                y: c.y as i32,
                                width: c.width as u32,
                                height: c.height as u32,
                                primary: i == 0,
                            });
                        }
                    }
                }
            }
        }
    }

    if monitors.is_empty() {
        monitors.push(Monitor {
            name: "Default".to_string(),
            x: 0,
            y: 0,
            width: screen.width_in_pixels as u32,
            height: screen.height_in_pixels as u32,
            primary: true,
        });
    }
    Ok(union_of(monitors))
}

/// One MIT-SHM segment the size of the union.
pub struct ShmBuffer {
    pub seg: shm::Seg,
    pub ptr: *mut u8,
    pub size: usize,
}

impl ShmBuffer {
    pub fn new<C: Connection>(conn: &C, size: usize) -> Result<Self, Box<dyn std::error::Error>> {
        let seg = conn.generate_id()?;
        unsafe {
            let shmid = libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600);
            if shmid < 0 {
                return Err("shmget failed".into());
            }
            let ptr = libc::shmat(shmid, std::ptr::null(), 0);
            if ptr == (libc::MAP_FAILED as *mut libc::c_void) || ptr.is_null() {
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
                return Err("shmat failed".into());
            }
            let attach = conn.shm_attach(seg, shmid as u32, false).map(|c| c.check());
            // The server has attached it (or failed): mark it for deletion so
            // nothing leaks if either side dies.
            let ok = matches!(attach, Ok(Ok(())));
            libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            if !ok {
                libc::shmdt(ptr);
                return Err("the X server could not attach the MIT-SHM segment (remote display?)".into());
            }
            std::ptr::write_bytes(ptr as *mut u8, 0, size);
            Ok(Self {
                seg,
                ptr: ptr as *mut u8,
                size,
            })
        }
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        unsafe {
            libc::shmdt(self.ptr as *const libc::c_void);
        }
    }
}

/// The union-sized image the frames are copied into, and how it reaches the
/// screen: `XShmPutImage` of the damaged rectangles, or plain `PutImage` when
/// MIT-SHM is missing (a remote display).
pub struct Presenter {
    shm: Option<ShmBuffer>,
    plain: Vec<u32>,
    pub width: u32,
    pub height: u32,
    pub gc: xproto::Gcontext,
    pub depth: u8,
}

impl Presenter {
    pub fn new<C: Connection>(conn: &C, width: u32, height: u32, gc: xproto::Gcontext, depth: u8) -> Self {
        let bytes = width as usize * height as usize * 4;
        let shm = if conn
            .extension_information(shm::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
        {
            match ShmBuffer::new(conn, bytes) {
                Ok(b) => Some(b),
                Err(e) => {
                    eprintln!("x11: MIT-SHM unavailable ({e}); using PutImage");
                    None
                }
            }
        } else {
            None
        };
        let plain = if shm.is_some() {
            Vec::new()
        } else {
            vec![0u32; width as usize * height as usize]
        };
        Self {
            shm,
            plain,
            width,
            height,
            gc,
            depth,
        }
    }

    pub fn uses_shm(&self) -> bool {
        self.shm.is_some()
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        match &self.shm {
            Some(b) => unsafe {
                std::slice::from_raw_parts_mut(b.ptr as *mut u32, self.width as usize * self.height as usize)
            },
            None => &mut self.plain,
        }
    }

    pub fn detach<C: Connection>(&mut self, conn: &C) {
        if let Some(b) = self.shm.take() {
            let _ = conn.shm_detach(b.seg);
        }
    }

    /// Put `rects` (image coordinates) onto `drawable` at the same place.
    /// With MIT-SHM the call waits until the server has read the image, so the
    /// next frame never writes into pixels the server is still copying.
    pub fn put<C: Connection>(
        &mut self,
        conn: &C,
        drawable: xproto::Drawable,
        rects: &[Rect],
    ) -> Result<(), Box<dyn std::error::Error>> {
        if rects.is_empty() {
            return Ok(());
        }
        let (w, h) = (self.width as i32, self.height as i32);
        if let Some(b) = &self.shm {
            for r in rects {
                let (x0, y0, x1, y1) = (r.x0.max(0), r.y0.max(0), r.x1.min(w), r.y1.min(h));
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                conn.shm_put_image(
                    drawable,
                    self.gc,
                    w as u16,
                    h as u16,
                    x0 as u16,
                    y0 as u16,
                    (x1 - x0) as u16,
                    (y1 - y0) as u16,
                    x0 as i16,
                    y0 as i16,
                    self.depth,
                    2, // ZPixmap
                    false,
                    b.seg,
                    0,
                )?;
            }
            // One round trip: the server has processed the puts above.
            conn.get_input_focus()?.reply()?;
            return Ok(());
        }
        let max_req = conn.maximum_request_bytes().saturating_sub(64).max(4096);
        let mut buf: Vec<u8> = Vec::new();
        for r in rects {
            let (x0, y0, x1, y1) = (r.x0.max(0), r.y0.max(0), r.x1.min(w), r.y1.min(h));
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let rw = (x1 - x0) as usize;
            let rows_per = (max_req / (rw * 4)).clamp(1, 256);
            let mut y = y0;
            while y < y1 {
                let n = ((y1 - y) as usize).min(rows_per);
                buf.clear();
                for yy in y as usize..y as usize + n {
                    let o = yy * self.width as usize + x0 as usize;
                    buf.extend_from_slice(bytemuck::cast_slice(&self.plain[o..o + rw]));
                }
                conn.put_image(
                    xproto::ImageFormat::Z_PIXMAP,
                    drawable,
                    self.gc,
                    rw as u16,
                    n as u16,
                    x0 as i16,
                    y as i16,
                    0,
                    self.depth,
                    &buf,
                )?;
                y += n as i32;
            }
        }
        Ok(())
    }
}

/// Where each monitor's frame goes in the union image.
struct MonitorView {
    frame: HeadFrame,
    /// Offset of the monitor in the union image.
    ox: usize,
    oy: usize,
    w: usize,
    h: usize,
}

fn views_for(dir: &std::path::Path, g: &UnionGeometry) -> Vec<MonitorView> {
    heads_for(g)
        .into_iter()
        .zip(&g.monitors)
        .map(|(spec, m)| MonitorView {
            frame: HeadFrame::new(dir, spec),
            ox: (m.x - g.min_x).max(0) as usize,
            oy: (m.y - g.min_y).max(0) as usize,
            w: m.width as usize,
            h: m.height as usize,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RunStats {
    pub frames: u64,
    pub elapsed_secs: f64,
}

/// Most rectangles sent to the server per frame; more become one box.
const MAX_PUT_RECTS: usize = 256;

pub fn run(config: ReaderX11Config) -> Result<RunStats, Box<dyn std::error::Error>> {
    setup_signal_handlers();

    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = conn.setup().roots[screen_num].clone();
    let root = screen.root;
    let depth = screen.root_depth;
    let atoms = Atoms::new(&conn)?.reply()?;

    if conn.extension_information(randr::X11_EXTENSION_NAME)?.is_some() {
        let _ = conn.randr_select_input(
            root,
            randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE | randr::NotifyMask::OUTPUT_CHANGE,
        );
    }

    let mut geom = detect_monitors(&conn, root, &screen)?;
    println!(
        "X11 union: {}x{} at ({},{}) across {} monitor(s)",
        geom.union_w,
        geom.union_h,
        geom.min_x,
        geom.min_y,
        geom.monitors.len()
    );
    for m in &geom.monitors {
        println!(
            "  monitor '{}': pos ({},{}), size {}x{}, primary={}",
            m.name, m.x, m.y, m.width, m.height, m.primary
        );
    }

    let dir = config.dir.clone().unwrap_or_else(|| reader::runtime_dir("x11"));
    std::fs::create_dir_all(&dir)?;
    let heads_path = dir.join("heads");
    headless::write_atomic(&heads_path, &heads_for(&geom))?;

    let mut child = (!config.no_spawn).then(|| {
        PipelineChild::new(
            reader::pipeline_exe(),
            PipelineChild::args_for(&dir, &config.pipeline_args),
        )
    });

    let gc = conn.generate_id()?;
    conn.create_gc(gc, root, &xproto::CreateGCAux::new().graphics_exposures(0))?;

    let mut window = x11rb::NONE;
    let mut root_pixmap = x11rb::NONE;
    let mut orig_root_pixmap: Option<xproto::Pixmap> = None;
    let mut mapped = false;

    if config.root_mode {
        if let Ok(reply) = conn
            .get_property(false, root, atoms._XROOTPMAP_ID, AtomEnum::PIXMAP, 0, 1)?
            .reply()
        {
            if reply.value.len() >= 4 {
                orig_root_pixmap = Some(u32::from_ne_bytes(reply.value[0..4].try_into().unwrap()));
            }
        }
        root_pixmap = conn.generate_id()?;
        conn.create_pixmap(depth, root_pixmap, root, geom.union_w as u16, geom.union_h as u16)?;
        println!("X11 reader in --root mode (root pixmap {root_pixmap})");
    } else {
        window = conn.generate_id()?;
        let win_aux = xproto::CreateWindowAux::new()
            .event_mask(xproto::EventMask::EXPOSURE | xproto::EventMask::STRUCTURE_NOTIFY)
            // No background: the server never clears it to black before our
            // first put (an expose repaints from the image).
            .background_pixmap(x11rb::NONE)
            .override_redirect(0);
        conn.create_window(
            depth,
            window,
            root,
            geom.min_x as i16,
            geom.min_y as i16,
            geom.union_w as u16,
            geom.union_h as u16,
            0,
            xproto::WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &win_aux,
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[atoms._NET_WM_WINDOW_TYPE_DESKTOP],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            &[
                atoms._NET_WM_STATE_STICKY,
                atoms._NET_WM_STATE_BELOW,
                atoms._NET_WM_STATE_SKIP_TASKBAR,
                atoms._NET_WM_STATE_SKIP_PAGER,
            ],
        )?;
        conn.change_property32(PropMode::REPLACE, window, atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[0xFFFF_FFFF])?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            atoms._NET_WM_NAME,
            atoms.UTF8_STRING,
            b"citylive-iso-wallpaper",
        )?;
        conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, b"citylive-iso\0CityLive\0")?;
        // No input focus (WM_HINTS input = false).
        conn.change_property32(PropMode::REPLACE, window, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, &[1u32, 0, 0, 0, 0, 0, 0, 0, 0])?;
        // Clicks pass through to the desktop below.
        if conn.extension_information(shape::X11_EXTENSION_NAME)?.is_some() {
            let _ = conn.shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                xproto::ClipOrdering::UNSORTED,
                window,
                0,
                0,
                &[],
            );
        }
        println!(
            "X11 reader in desktop window mode (window {window}, {}x{} at {},{}); mapped at the first frame",
            geom.union_w, geom.union_h, geom.min_x, geom.min_y
        );
    }
    conn.flush()?;

    let mut presenter = Presenter::new(&conn, geom.union_w, geom.union_h, gc, depth);
    let mut views = views_for(&dir, &geom);
    // B245: XFCE/MATE icons over the city. A backdrop a crashed run left keyed
    // is put back first.
    let icons_on = config.icons && !config.root_mode;
    if icons_on {
        icons::restore_leftover();
    }
    let mut icon_host: Option<icons::IconHost> = None;
    let mut next_icon_look = Instant::now();
    // The city as the frames left it; the screen image is city + icons. Only
    // allocated while icons are drawn.
    let mut city: Vec<u32> = Vec::new();
    let mut icon_rects: Vec<Rect> = Vec::new();
    let mut icon_full_read: Option<Instant> = None;
    let mut meter = CostMeter::new(config.stats, "x11");
    let started = Instant::now();
    let mut frames = 0u64;
    let mut full_put = false;
    let raw_fd = conn.stream().as_raw_fd();
    let mut damage: Vec<Rect> = Vec::new();
    // The pipeline publishes at its own frame rate (30 by default); polling a
    // little faster than that keeps the added latency under a frame.
    let poll_every = Duration::from_millis(15);

    loop {
        if TERMINATING.load(Ordering::Relaxed) {
            break;
        }
        if config.seconds > 0.0 && started.elapsed().as_secs_f64() >= config.seconds {
            break;
        }
        if let Some(c) = child.as_mut() {
            c.tick();
        }

        while let Some(event) = conn.poll_for_event()? {
            match event {
                x11rb::protocol::Event::RandrScreenChangeNotify(_) | x11rb::protocol::Event::RandrNotify(_) => {
                    let Ok(new_geom) = detect_monitors(&conn, root, &screen) else { continue };
                    if new_geom == geom {
                        continue;
                    }
                    println!(
                        "RandR layout update: {}x{} at ({},{}), {} monitor(s)",
                        new_geom.union_w,
                        new_geom.union_h,
                        new_geom.min_x,
                        new_geom.min_y,
                        new_geom.monitors.len()
                    );
                    geom = new_geom;
                    headless::write_atomic(&heads_path, &heads_for(&geom))?;
                    if config.root_mode {
                        let _ = conn.free_pixmap(root_pixmap);
                        root_pixmap = conn.generate_id()?;
                        conn.create_pixmap(depth, root_pixmap, root, geom.union_w as u16, geom.union_h as u16)?;
                    } else {
                        conn.configure_window(
                            window,
                            &xproto::ConfigureWindowAux::new()
                                .x(geom.min_x)
                                .y(geom.min_y)
                                .width(geom.union_w)
                                .height(geom.union_h),
                        )?;
                    }
                    presenter.detach(&conn);
                    presenter = Presenter::new(&conn, geom.union_w, geom.union_h, gc, depth);
                    views = views_for(&dir, &geom);
                    if !city.is_empty() {
                        city = vec![0; geom.union_w as usize * geom.union_h as usize];
                    }
                }
                x11rb::protocol::Event::Expose(e) => {
                    if e.count == 0 {
                        full_put = true;
                    }
                }
                x11rb::protocol::Event::DamageNotify(e) => {
                    if let Some(h) = icon_host.as_ref() {
                        if h.is_ours(e.damage) {
                            let a = e.area;
                            icon_rects.push(Rect::new(
                                a.x as i32,
                                a.y as i32,
                                a.x as i32 + a.width as i32,
                                a.y as i32 + a.height as i32,
                            ));
                        }
                    }
                }
                x11rb::protocol::Event::ConfigureNotify(e) => {
                    if let Some(h) = icon_host.as_mut() {
                        if e.window == h.win && (e.width as u32 != h.w || e.height as u32 != h.h) {
                            if h.rename(&conn, root).is_ok() {
                                h.read_all(&conn);
                                full_put = true;
                            }
                        }
                    }
                }
                x11rb::protocol::Event::DestroyNotify(e) => {
                    if icon_host.as_ref().is_some_and(|h| h.win == e.window) {
                        // The desktop went away (xfdesktop restarted): put the
                        // backdrop back now and key the new one when it shows.
                        if let Some(mut h) = icon_host.take() {
                            h.stop(&conn);
                        }
                        city.clear();
                        next_icon_look = Instant::now() + Duration::from_secs(2);
                    }
                }
                x11rb::protocol::Event::UnmapNotify(e) => {
                    if icon_host.as_ref().is_some_and(|h| h.win == e.window) {
                        if let Some(mut h) = icon_host.take() {
                            h.stop(&conn);
                        }
                        city.clear();
                        next_icon_look = Instant::now() + Duration::from_secs(2);
                    }
                }
                _ => {}
            }
        }

        // B245: find the desktop-icons window once the city is on screen.
        if icons_on && mapped && icon_host.is_none() && Instant::now() >= next_icon_look {
            next_icon_look = Instant::now() + Duration::from_secs(3);
            if let Some((w, kind)) = icons::find_host(
                &conn,
                root,
                window,
                atoms._NET_WM_WINDOW_TYPE,
                atoms._NET_WM_WINDOW_TYPE_DESKTOP,
            ) {
                let names: Vec<String> = geom.monitors.iter().map(|m| m.name.clone()).collect();
                let ws = conn
                    .get_property(false, root, atoms._NET_NUMBER_OF_DESKTOPS, AtomEnum::CARDINAL, 0, 1)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .and_then(|r| r.value32().and_then(|mut v| v.next()))
                    .unwrap_or(4)
                    .clamp(1, 32);
                if let Some(h) = icons::IconHost::start(&conn, root, w, kind, names, ws) {
                    // The layer starts transparent: the desktop repaints with the
                    // key colour (damage) and a full read follows in a moment.
                    icon_full_read = Some(Instant::now() + Duration::from_millis(1500));
                    // Our window stays above the desktop window (clicks pass through).
                    let _ = conn.configure_window(
                        window,
                        &xproto::ConfigureWindowAux::new().sibling(w).stack_mode(xproto::StackMode::ABOVE),
                    );
                    city = presenter.pixels().to_vec();
                    icon_host = Some(h);
                    full_put = true;
                } else {
                    println!("x11 icons: cannot read the desktop window (no Composite/Damage or no settings tool); the city covers the icons");
                    next_icon_look = Instant::now() + Duration::from_secs(3600);
                }
            }
        }

        // Take every monitor's newest frame (damage only).
        damage.clear();
        let mut any = false;
        let (uw, uh) = (presenter.width as usize, presenter.height as usize);
        for v in views.iter_mut() {
            let Some((frame, rects)) = v.frame.poll() else { continue };
            any = true;
            let k = frame.scale.max(1) as usize;
            let off = v.oy * uw + v.ox;
            let px: &mut [u32] = if icon_host.is_some() && city.len() == uw * uh {
                &mut city
            } else {
                presenter.pixels()
            };
            if off >= px.len() {
                continue;
            }
            let w = v.w.min(uw.saturating_sub(v.ox));
            let h = v.h.min(uh.saturating_sub(v.oy));
            let mut out = Vec::new();
            reader::blit(frame, k, &mut px[off..], w, h, uw, rects, &mut out);
            let mut n = 0u64;
            for r in out {
                n += (r.x1 - r.x0) as u64 * (r.y1 - r.y0) as u64;
                damage.push(Rect::new(
                    r.x0 + v.ox as i32,
                    r.y0 + v.oy as i32,
                    r.x1 + v.ox as i32,
                    r.y1 + v.oy as i32,
                ));
            }
            meter.shown(n);
        }
        if any && !mapped && !config.root_mode {
            conn.map_window(window)?;
            conn.configure_window(window, &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::BELOW))?;
            mapped = true;
            full_put = true;
            println!("X11 reader: first frame after {:.2} s, window mapped", started.elapsed().as_secs_f64());
        }
        if full_put && (mapped || config.root_mode) {
            damage.clear();
            damage.push(Rect::new(0, 0, presenter.width as i32, presenter.height as i32));
            full_put = false;
            any = true;
        }
        // B245: the icon rectangles xfdesktop/caja repainted, read and added.
        if let (Some(h), Some(at)) = (icon_host.as_mut(), icon_full_read) {
            if Instant::now() >= at {
                icon_full_read = None;
                h.read_all(&conn);
                full_put = mapped;
            }
        }
        if let Some(h) = icon_host.as_mut() {
            if !icon_rects.is_empty() {
                let rs = std::mem::take(&mut icon_rects);
                for r in rs {
                    // A repaint of most of the desktop (a new backdrop chosen?) is
                    // read whole, which also checks the key is still there.
                    if reader::area(&[r]) * 2 > h.w as u64 * h.h as u64 {
                        h.read_all(&conn);
                    } else {
                        h.read(&conn, r);
                    }
                    damage.push(Rect::new(
                        r.x0 + h.x - geom.min_x,
                        r.y0 + h.y - geom.min_y,
                        r.x1 + h.x - geom.min_x,
                        r.y1 + h.y - geom.min_y,
                    ));
                }
                h.repair(&conn);
                any = mapped;
            }
        }
        if any && !damage.is_empty() {
            reader::limit_rects(&mut damage, MAX_PUT_RECTS);
            if let Some(h) = icon_host.as_ref() {
                if city.len() == uw * uh {
                    let screen = presenter.pixels();
                    for r in &damage {
                        h.compose(&city, screen, uw, uh, geom.min_x, geom.min_y, *r);
                    }
                }
            }
            let target = if config.root_mode { root_pixmap } else { window };
            presenter.put(&conn, target, &damage)?;
            if config.root_mode {
                conn.change_window_attributes(
                    root,
                    &xproto::ChangeWindowAttributesAux::new().background_pixmap(root_pixmap),
                )?;
                for r in &damage {
                    conn.clear_area(false, root, r.x0 as i16, r.y0 as i16, (r.x1 - r.x0) as u16, (r.y1 - r.y0) as u16)?;
                }
                conn.change_property32(PropMode::REPLACE, root, atoms._XROOTPMAP_ID, AtomEnum::PIXMAP, &[root_pixmap])?;
                conn.change_property32(PropMode::REPLACE, root, atoms.ESETROOT_PMAP_ID, AtomEnum::PIXMAP, &[root_pixmap])?;
            }
            conn.flush()?;
            frames += 1;
        }

        meter.tick(child.as_ref().and_then(|c| c.pid()));

        unsafe {
            let mut pfd = libc::pollfd {
                fd: raw_fd,
                events: libc::POLLIN,
                revents: 0,
            };
            libc::poll(&mut pfd, 1, poll_every.as_millis() as i32);
        }
    }

    meter.finish(child.as_ref().and_then(|c| c.pid()));
    if let Some(mut h) = icon_host.take() {
        h.stop(&conn);
    }
    if let Some(mut c) = child.take() {
        c.stop(Duration::from_secs(15));
    }

    if config.root_mode {
        if let Some(orig) = orig_root_pixmap {
            let _ = conn.change_window_attributes(root, &xproto::ChangeWindowAttributesAux::new().background_pixmap(orig));
            let _ = conn.change_property32(PropMode::REPLACE, root, atoms._XROOTPMAP_ID, AtomEnum::PIXMAP, &[orig]);
            let _ = conn.change_property32(PropMode::REPLACE, root, atoms.ESETROOT_PMAP_ID, AtomEnum::PIXMAP, &[orig]);
        } else {
            let _ = conn.delete_property(root, atoms._XROOTPMAP_ID);
            let _ = conn.delete_property(root, atoms.ESETROOT_PMAP_ID);
        }
        let _ = conn.clear_area(false, root, 0, 0, geom.union_w as u16, geom.union_h as u16);
        let _ = conn.free_pixmap(root_pixmap);
    } else if window != x11rb::NONE {
        let _ = conn.destroy_window(window);
    }
    presenter.detach(&conn);
    let _ = conn.flush();

    Ok(RunStats {
        frames,
        elapsed_secs: started.elapsed().as_secs_f64(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(name: &str, x: i32, y: i32, w: u32, h: u32) -> Monitor {
        Monitor {
            name: name.into(),
            x,
            y,
            width: w,
            height: h,
            primary: false,
        }
    }

    #[test]
    fn union_spans_every_monitor() {
        let g = union_of(vec![mon("L", -1920, 0, 1920, 1080), mon("R", 0, -200, 2560, 1440)]);
        assert_eq!((g.min_x, g.min_y, g.union_w, g.union_h), (-1920, -200, 4480, 1440));
    }

    #[test]
    fn heads_are_root_coordinates_at_scale_one() {
        let g = union_of(vec![mon("DP 1", 0, 0, 1920, 1080), mon("HDMI-1", 1920, 0, 1280, 1024)]);
        let h = heads_for(&g);
        assert_eq!(h[0], HeadSpec::new("DP_1", 0, 0, 1920, 1080, 1));
        assert_eq!(h[1], HeadSpec::new("HDMI-1", 1920, 0, 1280, 1024, 1));
        // What the pipeline reads back is what was written.
        assert_eq!(headless::parse(&headless::format(&h)), h);
    }
}
