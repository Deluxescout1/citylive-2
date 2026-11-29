//! B120b: why do wrecks stand with no responders on the desktop save?
fn main() {
    let arg = std::env::args().nth(1).unwrap();
    let mut s = sim::Sim::load(std::path::Path::new(&arg)).expect("load");
    while s.weekday() == 0.0 || s.weekday() == 6.0 {
        let t = s.time + 86400.0;
        s.run_to(t);
    }
    s.set_clock_hour(7.75);
    s.warm_traffic(300.0);
    let (fx, fy) = s.founding;
    let st = s.lane_tiles().into_iter().max_by_key(|&(x, y)| (x - fx).abs() + (y - fy).abs()).unwrap();
    println!("station {:?}", st);
    for v in s.vehicles() {
        let (x,y)=v.pose().0;
        if (x - st.0 as f32).abs() < 4.0 && (y - st.1 as f32).abs() < 4.0 { println!("  near station: kind {:?} at {:.1},{:.1} person {:?} wreck {} held {:.0} vel {:.2}", v.kind, x, y, v.person, v.wreck, v.held, v.vel); }
    }
    for k in 0..1 {
        for _ in 0..30 { s.traffic_step(0.1); }
        let wr = s.vehicles().iter().filter(|v| v.wreck).count();
        let sc = s.vehicles().iter().filter(|v| v.scene).count();
        println!("t+{}s clock {:.1} crashes {} wreck {} scene {} veh {}", k*3, s.traffic.clock, s.traffic.crashes.len(), wr, sc, s.vehicles().len());
        for c in &s.traffic.crashes {
            println!("   crash tile {:?} age {:.0} police {} amb {} tow {}", c.tile, s.traffic.clock - c.t0, c.police, c.ambulance, c.tow);
        }
    }
}
