//! B205: when the light bands happen for a city on a date (UT and the shot
//! tool's local clock, which is UT + round(lon/15) h).
//! cargo run -p world --example b205_times -- <lat> <lon> <yyyy-mm-dd>
use world::ephem;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (lat, lon): (f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let d: Vec<i64> = a[3].split('-').map(|x| x.parse().unwrap()).collect();
    let days = {
        let (y, m) = if d[1] <= 2 { (d[0] - 1, d[1] + 9) } else { (d[0], d[1] - 3) };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * m + 2) / 5 + d[2] - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    };
    let off = (lon / 15.0).round() as i64 * 3_600_000;
    // The local day as the tool sees it.
    let t0 = days * 86_400_000 - off;
    let t1 = t0 + 86_400_000;
    let fmt = |t: i64| {
        let l = (t + off).rem_euclid(86_400_000) / 60_000;
        let u = t.rem_euclid(86_400_000) / 60_000;
        format!("local {:02}:{:02} (UT {:02}:{:02})", l / 60, l % 60, u / 60, u % 60)
    };
    for (name, dep) in [("civil -6", Some(-6.0)), ("blue/golden -4", Some(-4.0)), ("rise/set", None), ("golden +6", Some(6.0)), ("+15 (rays)", Some(15.0))] {
        for c in ephem::sun_crossings(t0, t1, lat, lon, dep) {
            println!("sun {name:>16} {} {}", if c.rising { "up  " } else { "down" }, fmt(c.ms));
        }
    }
    for c in ephem::moon_crossings(t0, t1, lat, lon) {
        println!("moon {} {}", if c.rising { "rise" } else { "set " }, fmt(c.ms));
    }
    let mut best = (t0, -90.0);
    for k in 0..288 {
        let t = t0 + k * 300_000;
        let s = ephem::sun_place(t, lat, lon).alt;
        if s > best.1 { best = (t, s); }
    }
    println!("sun max alt {:.1} at {}", best.1, fmt(best.0));
    for h in [18, 20, 21, 22, 23, 24, 25, 26] {
        let t = t0 + h * 3_600_000;
        let m = ephem::moon_place(t, lat, lon);
        let s = ephem::sun_place(t, lat, lon);
        let l = ephem::moon_light(t, lat, lon);
        println!("{:02}:00 local: sun {:.1}; moon alt {:.1} az {:.1} illum {:.3}", h % 24, s.alt, m.alt, m.az, l.fraction);
    }
}
