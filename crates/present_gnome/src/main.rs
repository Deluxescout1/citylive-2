use std::env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process;

use present_gnome::{run, ReaderGnomeConfig};

const USAGE: &str = "\
citylive-iso-gnome - CityLive Iso live wallpaper on GNOME Wayland (with the citylive-iso@citylive.org extension)

The full wallpaper runs as a child (citylive-iso --headless, B245) and this
program shows its frames on one window per monitor that the GNOME Shell extension puts in the background, so every
desktop gets the same living city: sky, weather, day and night, water.

Usage: citylive-iso-gnome [OPTIONS] [PIPELINE OPTIONS]

Options:
  --seconds <N>      exit cleanly after N seconds (default 0 = run until stopped)
  --stats            print the reader's and the pipeline's CPU and memory every
                     10 s and on exit (also passed to the pipeline)
  --dir <D>          frames and heads file (default $XDG_RUNTIME_DIR/citylive-iso/gnome)
  --no-spawn         do not start the pipeline; show the frames already in --dir
  -h, --help         print this help message

Every other option is passed to the pipeline unchanged, e.g. --save PATH,
--fps N, --time HH:MM, --weather KIND, --seed N (see citylive-iso --help).
The pipeline binary is citylive-iso next to this one, or $CITYLIVE_PIPELINE_BIN.
";

fn parse_args() -> Result<ReaderGnomeConfig, String> {
    let mut cfg = ReaderGnomeConfig::default();
    let mut args = env::args_os().skip(1);
    let mut forward: Vec<OsString> = Vec::new();
    while let Some(arg) = args.next() {
        match arg.to_str().unwrap_or("") {
            "-h" | "--help" => {
                print!("{USAGE}");
                process::exit(0);
            }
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
        eprintln!("Error running citylive-iso-gnome: {err}");
        process::exit(1);
    }
}
