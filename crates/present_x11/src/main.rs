use std::env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process;

use present_x11::{run, ReaderX11Config};

const USAGE: &str = "\
citylive-iso-x11 - CityLive Iso live wallpaper on X11 (XFCE, Cinnamon, MATE, GNOME on Xorg)

The full wallpaper runs as a child (citylive-iso --headless, B245) and this
program shows its frames on a desktop window below everything, so every
desktop gets the same living city: sky, weather, day and night, water.

Usage: citylive-iso-x11 [OPTIONS] [PIPELINE OPTIONS]

Options:
  --root             draw into the root window background pixmap (_XROOTPMAP_ID)
  --seconds <N>      exit cleanly after N seconds (default 0 = run until stopped)
  --stats            print the reader's and the pipeline's CPU and memory every
                     10 s and on exit (also passed to the pipeline)
  --dir <D>          frames and heads file (default $XDG_RUNTIME_DIR/citylive-iso/x11)
  --no-spawn         do not start the pipeline; show the frames already in --dir
  --no-icons         XFCE/MATE: do not draw the desktop icons over the city (the
                     city then covers them); CITYLIVE_X11_ICONS=off does the same
  --restore-desktop  put back the desktop backdrop a run keyed for the icons, exit
  -h, --help         print this help message

Every other option is passed to the pipeline unchanged, e.g. --save PATH,
--fps N, --time HH:MM, --weather KIND, --seed N (see citylive-iso --help).
The pipeline binary is citylive-iso next to this one, or $CITYLIVE_PIPELINE_BIN.
";

fn parse_args() -> Result<ReaderX11Config, String> {
    let mut cfg = ReaderX11Config::default();
    let mut args = env::args_os().skip(1);
    let mut forward: Vec<OsString> = Vec::new();
    while let Some(arg) = args.next() {
        match arg.to_str().unwrap_or("") {
            "-h" | "--help" => {
                print!("{USAGE}");
                process::exit(0);
            }
            "--root" => cfg.root_mode = true,
            "--seconds" => {
                let v = args.next().ok_or("missing value for --seconds")?;
                let v = v.to_string_lossy();
                cfg.seconds = v.parse().map_err(|e| format!("invalid --seconds '{v}': {e}"))?;
            }
            "--stats" => {
                cfg.stats = true;
                forward.push(arg);
            }
            "--dir" => {
                let v = args.next().ok_or("missing value for --dir")?;
                cfg.dir = Some(PathBuf::from(v));
            }
            "--no-spawn" => cfg.no_spawn = true,
            "--no-icons" => cfg.icons = false,
            "--restore-desktop" => {
                if !present_x11::icons::restore_leftover() {
                    println!("nothing to restore");
                }
                process::exit(0);
            }
            _ => forward.push(arg),
        }
    }
    cfg.pipeline_args = forward;
    Ok(cfg)
}

fn main() {
    let cfg = match parse_args() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("Error: {err}");
            process::exit(1);
        }
    };
    if let Err(err) = run(cfg) {
        eprintln!("Error running citylive-iso-x11: {err}");
        process::exit(1);
    }
}
