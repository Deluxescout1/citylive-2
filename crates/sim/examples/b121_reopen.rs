//! B121 frames: the same city with every business open again (the counterfactual
//! for a slump's before/after: only the economy's look differs).
//!   cargo run --release -p sim --example b121_reopen -- in.sav out.sav
fn main() {
    let mut a = std::env::args().skip(1);
    let (i, o) = (a.next().unwrap(), a.next().unwrap());
    let mut s = sim::Sim::load(std::path::Path::new(&i)).expect("load");
    let n = s.econ.biz.iter().filter(|b| b.closed).count();
    for b in s.econ.biz.iter_mut() {
        b.closed = false;
        b.health = 0.7;
    }
    for c in s.civics.companies.iter_mut() {
        c.closed = false;
    }
    s.save(std::path::Path::new(&o)).expect("save");
    println!("reopened {n} businesses");
}
