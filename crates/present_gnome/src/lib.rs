//! GNOME Wayland wallpaper for CityLive Iso: a thin reader of the main pipeline
//! (B245, D175/D188).
//!
//! Mutter has no layer-shell, so the wallpaper is one borderless xdg-toplevel
//! per monitor (app-id `org.citylive.Iso`, title
//! `citylive-iso-wallpaper:<idx>:<name>:<x>:<y>:<w>x<h>`) that the companion
//! shell extension moves into the background group. Before B245 this crate drew
//! the city itself with a reduced loop (no sky, weather, day/night, clouds or
//! water). Now it writes the monitors to the heads file, runs the full pipeline
//! as a child (`citylive-iso --export-shm <dir> --headless <dir>/heads`) and
//! copies each head's shared-memory frame into its window: the damaged
//! rectangles only, each frame pixel a `scale × monitor scale` block, then
//! `damage_buffer` for just those rectangles.
//!
//! A window gets its first buffer only when its first frame exists, so GNOME's
//! own background stays on screen while the city is founded.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use present::headless::{self, HeadSpec};
use present::reader::{self, CostMeter, HeadFrame, PipelineChild};
use render::Rect;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_output, delegate_registry, delegate_shm, delegate_xdg_shell,
    delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::calloop::EventLoop,
    reexports::calloop_wayland_source::WaylandSource,
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{
        slot::{Buffer, SlotPool},
        Shm, ShmHandler,
    },
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};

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

#[derive(Clone, Debug)]
pub struct ReaderGnomeConfig {
    /// Exit cleanly after this many seconds (0 = run until stopped).
    pub seconds: f64,
    /// Print the reader's and the pipeline's cost every 10 s and at exit.
    pub stats: bool,
    /// Options forwarded to the pipeline (`--save`, `--fps`, `--time`, ...).
    pub pipeline_args: Vec<OsString>,
    /// Frames and heads file (default `$XDG_RUNTIME_DIR/citylive-iso/gnome`).
    pub dir: Option<PathBuf>,
    /// Do not start a pipeline; show the frames one already writes into `dir`.
    pub no_spawn: bool,
}

impl Default for ReaderGnomeConfig {
    fn default() -> Self {
        Self {
            seconds: 0.0,
            stats: false,
            pipeline_args: Vec::new(),
            dir: None,
            no_spawn: false,
        }
    }
}

/// One wl_output as the compositor describes it (logical pixels).
#[derive(Clone, Debug)]
pub struct Monitor {
    pub wl_output: wl_output::WlOutput,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: i32,
}

/// The heads file entries for these monitors, in the order the windows are
/// numbered (sorted by position, as the extension's title index expects).
pub fn heads_for(monitors: &[(String, i32, i32, u32, u32, i32)]) -> Vec<HeadSpec> {
    monitors
        .iter()
        .map(|(n, x, y, w, h, s)| HeadSpec::new(n, *x, *y, *w, *h, (*s).max(1) as u32))
        .collect()
}

/// The window title the extension parses (`findMonitorForWindow`).
pub fn window_title(idx: usize, name: &str, x: i32, y: i32, w: u32, h: u32) -> String {
    format!("citylive-iso-wallpaper:{idx}:{name}:{x}:{y}:{w}x{h}")
}

/// Most `damage_buffer` calls per commit; more are merged per band.
const MAX_DAMAGE_CALLS: usize = 256;

pub struct HeadWindow {
    pub wl_output: wl_output::WlOutput,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale_factor: i32,
    pub window: Window,
    pub buffer: Option<Buffer>,
    pub configured: bool,
    /// Has the buffer ever been filled from a whole frame?
    pub filled: bool,
    /// Frame rectangles (head pixels) still to be copied into the buffer, or
    /// `None` = all of it. They pile up while the compositor holds the buffer.
    pub pending: Option<Vec<Rect>>,
    pub dirty: bool,
    pub frame: HeadFrame,
}

pub struct ReaderGnomeState {
    pub registry_state: RegistryState,
    pub output_state: OutputState,
    pub compositor_state: CompositorState,
    pub xdg_shell: XdgShell,
    pub xdg_output_manager: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    pub shm: Shm,
    pub slot_pool: SlotPool,
    pub monitors: Vec<Monitor>,
    pub heads: Vec<HeadWindow>,
    pub qh: QueueHandle<Self>,
    pub dir: PathBuf,
    /// The layout the windows were built for (name, x, y, w, h, scale).
    pub built_for: Vec<(String, i32, i32, u32, u32, i32)>,
    pub geometry_dirty: bool,
    /// Diagnostics: commits that copied the whole head / only damage, and
    /// turns the compositor still held the buffer.
    pub full_commits: u64,
    pub damage_commits: u64,
    pub busy: u64,
}

impl ReaderGnomeState {
    pub fn register_output(&mut self, output: wl_output::WlOutput) {
        if self.monitors.iter().any(|m| m.wl_output == output) {
            return;
        }
        if let Some(mgr) = &self.xdg_output_manager {
            mgr.get_xdg_output(&output, &self.qh, output.clone());
        }
        let info = self.output_state.info(&output);
        let name = info
            .as_ref()
            .and_then(|i| i.name.clone())
            .unwrap_or_else(|| "unknown".to_string());
        let scale_factor = info.as_ref().map(|i| i.scale_factor.max(1)).unwrap_or(1);
        let pos = info
            .as_ref()
            .and_then(|i| i.logical_position)
            .or_else(|| info.as_ref().map(|i| i.location))
            .unwrap_or((0, 0));
        let size = info
            .as_ref()
            .and_then(|i| i.logical_size)
            .map(|s| (s.0 as u32, s.1 as u32))
            .unwrap_or((1920, 1080));
        self.monitors.push(Monitor {
            wl_output: output,
            name,
            x: pos.0,
            y: pos.1,
            width: size.0,
            height: size.1,
            scale_factor,
        });
        self.geometry_dirty = true;
    }

    fn layout_key(&self) -> Vec<(String, i32, i32, u32, u32, i32)> {
        let mut v: Vec<_> = self
            .monitors
            .iter()
            .filter(|m| m.width > 0 && m.height > 0)
            .map(|m| (m.name.clone(), m.x, m.y, m.width, m.height, m.scale_factor))
            .collect();
        v.sort_by_key(|m| (m.1, m.2));
        v
    }

    /// When the monitors changed: rewrite the heads file and rebuild one
    /// window per monitor.
    pub fn apply_geometry(&mut self) -> std::io::Result<()> {
        if !self.geometry_dirty {
            return Ok(());
        }
        self.geometry_dirty = false;
        let key = self.layout_key();
        if key.is_empty() || key == self.built_for {
            return Ok(());
        }
        println!("GNOME monitors: {} head(s)", key.len());
        for (i, m) in key.iter().enumerate() {
            println!(
                "  monitor [{i}] '{}': pos ({},{}), size {}x{}, scale {}",
                m.0, m.1, m.2, m.3, m.4, m.5
            );
        }
        let specs = heads_for(&key);
        headless::write_atomic(&self.dir.join("heads"), &specs)?;
        self.heads.clear();
        for (idx, (m, spec)) in key.iter().zip(specs).enumerate() {
            let Some(out) = self
                .monitors
                .iter()
                .find(|mm| mm.name == m.0 && mm.x == m.1 && mm.y == m.2)
                .map(|mm| mm.wl_output.clone())
            else {
                continue;
            };
            let surface = self.compositor_state.create_surface(&self.qh);
            let window = self.xdg_shell.create_window(surface, WindowDecorations::None, &self.qh);
            window.set_app_id("org.citylive.Iso");
            let title = window_title(idx, &m.0, m.1, m.2, m.3, m.4);
            window.set_title(&title);
            window.set_min_size(Some((m.3, m.4)));
            window.set_max_size(Some((m.3, m.4)));
            window.wl_surface().set_buffer_scale(m.5.max(1));
            window.commit();
            println!("  window [{idx}] '{title}'");
            self.heads.push(HeadWindow {
                wl_output: out,
                name: m.0.clone(),
                width: m.3,
                height: m.4,
                scale_factor: m.5.max(1),
                window,
                buffer: None,
                configured: false,
                filled: false,
                pending: None,
                dirty: false,
                frame: HeadFrame::new(&self.dir, spec),
            });
        }
        self.built_for = key;
        Ok(())
    }

    /// Take each head's newest frame and put its damage on screen. Returns the
    /// device pixels copied.
    pub fn present(&mut self) -> u64 {
        let mut copied = 0u64;
        for head in &mut self.heads {
            if let Some((_, rects)) = head.frame.poll() {
                match (rects, head.pending.as_mut()) {
                    (Some(r), Some(p)) if p.len() + r.len() <= 4096 => p.extend_from_slice(r),
                    // A whole frame, a buffer never filled, or too much piled up.
                    _ => head.pending = None,
                }
                head.dirty = true;
            }
            if !head.dirty || !head.configured {
                continue;
            }
            let sf = head.scale_factor.max(1);
            let (bw, bh) = (head.width as i32 * sf, head.height as i32 * sf);
            if head
                .buffer
                .as_ref()
                .is_none_or(|b| b.height() != bh || b.stride() != bw * 4)
            {
                match self.slot_pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) {
                    Ok((b, _)) => {
                        head.buffer = Some(b);
                        head.filled = false;
                        head.pending = None;
                    }
                    Err(e) => {
                        eprintln!("gnome: cannot allocate a {bw}x{bh} buffer for '{}': {e:?}", head.name);
                        continue;
                    }
                }
            }
            let Some(buf) = head.buffer.as_ref() else { continue };
            // The compositor still holds the buffer: keep the damage for later.
            let Some(canvas) = buf.canvas(&mut self.slot_pool) else {
                self.busy += 1;
                continue;
            };
            let dst: &mut [u32] = bytemuck::cast_slice_mut(canvas);
            let Some(frame) = head.frame.frame() else { continue };
            let k = frame.scale.max(1) as usize * sf as usize;
            let mut out = Vec::new();
            let rects = if head.filled { head.pending.as_deref() } else { None };
            reader::blit(frame, k, dst, bw as usize, bh as usize, bw as usize, rects, &mut out);
            let surf = head.window.wl_surface();
            if buf.attach_to(surf).is_err() {
                continue;
            }
            if rects.is_none() {
                self.full_commits += 1;
                surf.damage_buffer(0, 0, bw, bh);
            } else {
                self.damage_commits += 1;
            }
            copied += reader::area(&out);
            if rects.is_some() {
                reader::limit_rects(&mut out, MAX_DAMAGE_CALLS);
                for r in &out {
                    surf.damage_buffer(r.x0, r.y0, (r.x1 - r.x0).max(1), (r.y1 - r.y0).max(1));
                }
            }
            head.window.commit();
            head.filled = true;
            head.pending = Some(Vec::new());
            head.dirty = false;
        }
        copied
    }
}

impl WindowHandler for ReaderGnomeState {
    fn request_close(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _window: &Window) {
        TERMINATING.store(true, Ordering::Relaxed);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        window: &Window,
        _configure: WindowConfigure,
        _serial: u32,
    ) {
        if let Some(head) = self.heads.iter_mut().find(|h| &h.window == window) {
            if !head.configured {
                head.configured = true;
                // Draw it as soon as a frame exists (the first one may have
                // arrived before the configure).
                head.dirty = head.frame.frame().is_some();
                head.pending = None;
                head.filled = false;
            }
        }
    }
}

impl CompositorHandler for ReaderGnomeState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _surface: &wl_surface::WlSurface, _time: u32) {}

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for ReaderGnomeState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.register_output(output);
    }

    fn update_output(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        if let Some(info) = self.output_state.info(&output) {
            if let Some(m) = self.monitors.iter_mut().find(|m| m.wl_output == output) {
                if let Some(name) = info.name {
                    m.name = name;
                }
                let pos = info.logical_position.unwrap_or(info.location);
                m.x = pos.0;
                m.y = pos.1;
                if let Some(size) = info.logical_size {
                    if size.0 > 0 && size.1 > 0 {
                        m.width = size.0 as u32;
                        m.height = size.1 as u32;
                    }
                }
                m.scale_factor = info.scale_factor.max(1);
            }
        }
        self.geometry_dirty = true;
    }

    fn output_destroyed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.monitors.retain(|m| m.wl_output != output);
        self.heads.retain(|h| h.wl_output != output);
        self.geometry_dirty = true;
    }
}

impl ShmHandler for ReaderGnomeState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl Dispatch<zxdg_output_manager_v1::ZxdgOutputManagerV1, ()> for ReaderGnomeState {
    fn event(
        _state: &mut Self,
        _proxy: &zxdg_output_manager_v1::ZxdgOutputManagerV1,
        _event: zxdg_output_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, wl_output::WlOutput> for ReaderGnomeState {
    fn event(
        state: &mut Self,
        _proxy: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        output: &wl_output::WlOutput,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let Some(m) = state.monitors.iter_mut().find(|m| &m.wl_output == output) {
            match event {
                zxdg_output_v1::Event::LogicalPosition { x, y } => {
                    m.x = x;
                    m.y = y;
                }
                zxdg_output_v1::Event::LogicalSize { width, height } => {
                    if width > 0 && height > 0 {
                        m.width = width as u32;
                        m.height = height as u32;
                    }
                }
                zxdg_output_v1::Event::Name { name } => m.name = name,
                zxdg_output_v1::Event::Done => state.geometry_dirty = true,
                _ => {}
            }
        }
    }
}

delegate_compositor!(ReaderGnomeState);
delegate_output!(ReaderGnomeState);
delegate_shm!(ReaderGnomeState);
delegate_xdg_shell!(ReaderGnomeState);
delegate_xdg_window!(ReaderGnomeState);
delegate_registry!(ReaderGnomeState);

impl ProvidesRegistryState for ReaderGnomeState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RunStats {
    pub frames: u64,
    pub elapsed_secs: f64,
}

fn dir_of(config: &ReaderGnomeConfig) -> PathBuf {
    config.dir.clone().unwrap_or_else(|| reader::runtime_dir("gnome"))
}

pub fn run(config: ReaderGnomeConfig) -> Result<RunStats, Box<dyn std::error::Error>> {
    setup_signal_handlers();

    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<ReaderGnomeState> = EventLoop::try_new()?;
    WaylandSource::new(conn.clone(), event_queue).insert(event_loop.handle())?;

    let compositor_state = CompositorState::bind(&globals, &qh).map_err(|e| format!("Compositor bind error: {e}"))?;
    let xdg_shell = XdgShell::bind(&globals, &qh).map_err(|e| format!("XdgShell bind error: {e}"))?;
    let xdg_output_manager = globals
        .bind::<zxdg_output_manager_v1::ZxdgOutputManagerV1, _, _>(&qh, 1..=3, ())
        .ok();
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("Shm bind error: {e}"))?;
    let slot_pool = SlotPool::new(1920 * 1080 * 4, &shm).map_err(|e| format!("SHM pool error: {e}"))?;
    let output_state = OutputState::new(&globals, &qh);
    let registry_state = RegistryState::new(&globals);
    let initial: Vec<wl_output::WlOutput> = output_state.outputs().collect();

    let dir = dir_of(&config);
    std::fs::create_dir_all(&dir)?;
    let mut state = ReaderGnomeState {
        registry_state,
        output_state,
        compositor_state,
        xdg_shell,
        xdg_output_manager,
        shm,
        slot_pool,
        monitors: Vec::new(),
        heads: Vec::new(),
        qh,
        dir: dir.clone(),
        built_for: Vec::new(),
        geometry_dirty: false,
        full_commits: 0,
        damage_commits: 0,
        busy: 0,
    };
    for o in initial {
        state.register_output(o);
    }
    // Let the xdg-output names and logical sizes arrive before the first
    // heads file is written.
    let settle = Instant::now() + Duration::from_millis(300);
    while Instant::now() < settle {
        event_loop.dispatch(Some(Duration::from_millis(50)), &mut state).ok();
    }
    state.geometry_dirty = true;
    state.apply_geometry()?;
    conn.flush().ok();

    let mut child = (!config.no_spawn).then(|| {
        PipelineChild::new(reader::pipeline_exe(), PipelineChild::args_for(&dir, &config.pipeline_args))
    });
    let mut meter = CostMeter::new(config.stats, "gnome");
    let started = Instant::now();
    let mut frames = 0u64;
    let mut first = true;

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
        if let Err(e) = state.apply_geometry() {
            eprintln!("gnome: cannot write the heads file: {e}");
        }
        let px = state.present();
        if px > 0 {
            frames += 1;
            meter.shown(px);
            if first {
                first = false;
                println!("GNOME reader: first frame after {:.2} s", started.elapsed().as_secs_f64());
            }
        }
        conn.flush().ok();
        meter.tick(child.as_ref().and_then(|c| c.pid()));
        if let Err(e) = event_loop.dispatch(Some(Duration::from_millis(15)), &mut state) {
            eprintln!("event loop error: {e:?}");
            break;
        }
    }

    meter.finish(child.as_ref().and_then(|c| c.pid()));
    if config.stats {
        println!(
            "gnome reader: {} whole-head commits, {} damage-only commits, {} turns waiting for the compositor's buffer",
            state.full_commits, state.damage_commits, state.busy
        );
    }
    if let Some(mut c) = child.take() {
        c.stop(Duration::from_secs(15));
    }
    Ok(RunStats {
        frames,
        elapsed_secs: started.elapsed().as_secs_f64(),
    })
}

/// The directory a reader with `config` uses (for tools and tests).
pub fn frames_dir(config: &ReaderGnomeConfig) -> PathBuf {
    dir_of(config)
}

/// The frame file the pipeline writes for the window titled for `name`.
pub fn frame_path(dir: &Path, name: &str) -> PathBuf {
    reader::frame_path(dir, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_what_the_extension_parses() {
        let t = window_title(1, "DP-2", 2560, -120, 1920, 1080);
        assert_eq!(t, "citylive-iso-wallpaper:1:DP-2:2560:-120:1920x1080");
        // extension.js: /^citylive-iso-wallpaper:(\d+):([^:]+):(-?\d+):(-?\d+):(\d+)x(\d+)/
        let rest = t.strip_prefix("citylive-iso-wallpaper:").unwrap();
        let f: Vec<&str> = rest.split(':').collect();
        assert_eq!(f, vec!["1", "DP-2", "2560", "-120", "1920x1080"]);
    }

    #[test]
    fn heads_carry_the_monitor_scale() {
        let h = heads_for(&[("eDP-1".into(), 0, 0, 1280, 800, 2), ("HDMI-1".into(), 1280, 0, 1920, 1080, 1)]);
        assert_eq!(h[0], HeadSpec::new("eDP-1", 0, 0, 1280, 800, 2));
        assert_eq!(h[1].scale, 1);
    }
}
