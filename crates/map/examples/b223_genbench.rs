//! B223: generate product-frame worlds and print the time and peak RSS, so a
//! build before and after the recipe generator can be compared. The legacy half
//! runs the pre-B223 pipeline (`try_generate_with`), the recipe half rolls a
//! stage-1 world. The first map of each half is held while the rest are made,
//! so the RSS number is the generator's and not an allocator's.
use std::time::Instant;

fn vm(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0)
}

fn run(label: &str, n: usize, one: impl Fn(usize) -> map::TileMap) -> f64 {
    let mut times = Vec::new();
    let mut held = None;
    for i in 0..n {
        let t0 = Instant::now();
        let m = one(i);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        times.push(ms);
        if held.is_none() {
            held = Some(m);
        } else {
            std::hint::black_box(&m);
        }
    }
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let mut sorted = times.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "{label}: {n} maps: mean {mean:.1} ms, median {:.1} ms, max {:.1} ms, VmHWM {} kB",
        sorted[n / 2],
        sorted[n - 1],
        vm("VmHWM:")
    );
    drop(held);
    mean
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let which = args
        .first()
        .cloned()
        .unwrap_or_else(|| "both".to_string());
    let n: usize = args
        .get(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let (fw, fh) = (7040, 1440);
    let vp = map::world_for_viewport(fw, fh);
    println!("frame {fw}x{fh} -> map {}x{} (VmHWM at start {} kB)", vp.w, vp.h, vm("VmHWM:"));
    if which != "recipe" {
        run("legacy", n, |_| map::try_generate_with(7, vp.w, vp.h, None).expect("map"));
    }
    if which != "legacy" {
        run("recipe", n, |i| {
            let r = map::WorldRecipe::roll(7 + i as u64, None);
            map::try_generate_recipe(7 + i as u64, vp.w, vp.h, &r, true).expect("map")
        });
    }
    println!("VmHWM at end {} kB", vm("VmHWM:"));
}
