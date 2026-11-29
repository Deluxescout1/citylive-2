//! B241 (D192): growth milestones per real hour at a pace, the way the wallpaper
//! feeds the sim (one `advance` per real second here; the planning steps are
//! fixed, so the growth is the same as at the frame rate).
//!
//! ```text
//! cargo run --release -p sim --example b241_milestones -- 7 day 24
//! ```
//!
//! Prints per real hour: growth days, era, residents, population, lots
//! (finished), the era-change real hours, and a hash of the lot layout (kind +
//! position) so two builds can be compared line by line.

use sim::Pace;

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(7);
    let pace = args.next().and_then(|a| Pace::from_name(&a)).unwrap_or(Pace::Day);
    let hours: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(24);
    let (fw, fh) = (960, 540);
    let vp = map::world_for_viewport(fw, fh);
    let focus = map::screen_to_tile(&vp, fw as f32 / 2.0, fh as f32 / 2.0);
    let mut s = sim::Sim::with_focus(seed, pace, vp.w, vp.h, focus);
    s.postpone_ending();
    println!("seed {seed} pace {} world {}x{}", pace.name(), vp.w, vp.h);
    println!("real_h  growth_d  era         residents  population  lots  finished  layout_hash");
    let mut era = s.era();
    let t0 = std::time::Instant::now();
    for h in 0..=hours {
        if h > 0 {
            for _ in 0..3600 {
                s.advance(1.0);
                if s.era() != era {
                    era = s.era();
                    println!("  -> {} at growth day {:.2}", era.name(), s.days());
                }
            }
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for l in &s.lots {
            hash ^= format!("{:?}", l.kind).len() as u64 * 0x9E37 + format!("{:?}", l.kind).bytes().map(|b| b as u64).sum::<u64>();
            for v in [l.x as u64, l.y as u64, l.w as u64, l.h as u64, l.finished() as u64] {
                hash ^= v;
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
        }
        println!(
            "{h:>6}  {:>8.2}  {:<10}  {:>9}  {:>10}  {:>4}  {:>8}  {hash:016x}",
            s.days(),
            s.era().name(),
            s.residents(),
            s.population(),
            s.lots.len(),
            s.lots.iter().filter(|l| l.finished()).count(),
        );
    }
    eprintln!("wall {:.1} s", t0.elapsed().as_secs_f64());
}
