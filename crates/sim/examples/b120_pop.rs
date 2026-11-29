//! B120 check: the population and the buildings of a seed day by day, to see
//! that the labour model does not change how a city grows.
//!   cargo run --release -p sim --example b120_pop -- 3 7 11
use sim::{Pace, Sim};

fn main() {
    let seeds: Vec<u64> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    for seed in seeds {
        let mut s = Sim::new(seed, Pace::Month, 71, 71);
        let mut row = Vec::new();
        for d in (4..=60).step_by(4) {
            s.run_to(d as f64 * 86400.0);
            let fin = s.lots.iter().filter(|l| l.finished()).count();
            row.push(format!("{d}d:{}r/{}l/{}f", s.residents(), s.people.living(), fin));
        }
        println!("seed {seed}: {}", row.join(" "));
    }
}
