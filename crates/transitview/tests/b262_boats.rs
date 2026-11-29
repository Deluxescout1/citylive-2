//! B262 round 2: the drawn boat against the sim's `hull_dims` (the sprite's
//! opaque pixels in the product view), and the pose the renderer is actually
//! given (what `transitview::bodies` passes) against land.
use render::boats::{BoatKind, Class, SMALL};
use sim::rail::MoverKind;
use sim::waterworks::{hull_dims, hull_points};

fn product_view() {
    render::worldscale::set(render::worldscale::WorldScale::Real);
}

/// (class, set) that decodes to each of the 17 kinds.
fn kinds() -> Vec<(BoatKind, MoverKind, u8)> {
    let mut v = Vec::new();
    for (i, k) in SMALL.iter().enumerate() {
        v.push((*k, MoverKind::Boat, i as u8));
    }
    v.push((BoatKind::Ferry, MoverKind::Ferry, 0));
    v.push((BoatKind::CarFerry, MoverKind::Ferry, 1));
    v.push((BoatKind::Container, MoverKind::Ship, 0));
    v.push((BoatKind::Coaster, MoverKind::Ship, 1));
    v
}

#[test]
fn drawn_hulls_match_the_sims_hull_dims() {
    product_view();
    println!("kind: opaque px along (left,right) | dims half px, beam px");
    for (kind, mk, set) in kinds() {
        let class = match mk {
            MoverKind::Boat => Class::Boat,
            MoverKind::Ferry => Class::Ferry,
            _ => Class::Ship,
        };
        let (dk, _) = BoatKind::decode(class, set);
        assert_eq!(dk, kind, "decode of set {set}");
        let d = hull_dims(mk, set);
        let kit = render::boats::kit(kind);
        // Along the x axis the hull projects straight across the screen.
        let h = render::boats::heading((1.0, 0.0));
        let s = &kit.variants[0].day[h];
        let (mut x0, mut x1) = (i32::MAX, i32::MIN);
        for y in 0..s.h {
            for x in 0..s.w {
                if s.px[y * s.w + x] != 0 {
                    x0 = x0.min(x as i32);
                    x1 = x1.max(x as i32);
                }
            }
        }
        let (left, right) = ((s.ax - x0) as f32, (x1 - s.ax) as f32);
        let reach = left.max(right);
        let (half_px, beam_px) = (d.half * 32.0, d.beam * 32.0);
        println!("{:>14}: ({left:.0}, {right:.0}) | {half_px:.1}, {beam_px:.1}", kind.name());
        // The drawn hull may not reach further than the dims claim (plus the
        // beam's own projection, a mast's lean and a pixel), and the dims
        // must not claim far more than is drawn.
        assert!(reach <= half_px + beam_px + 4.0, "{}: drawn reach {reach} px exceeds dims {half_px}+{beam_px}", kind.name());
        assert!(reach >= half_px * 0.6, "{}: dims claim {half_px} px but only {reach} px is drawn", kind.name());
    }
}

#[test]
fn the_pose_the_renderer_is_given_keeps_hull_wake_and_tow_on_water() {
    product_view();
    let (mut bodies_seen, mut tows, mut bad) = (0u64, 0u64, 0u64);
    let mut first = None;
    let (mut wide_turn, mut tight_turn, mut turn_hulls_checked) = (0u64, 0u64, 0u64);
    for seed in 1..=10u64 {
        let vp = map::world_for_viewport(1920, 1080);
        let focus = map::screen_to_tile(&vp, 960.0, 540.0);
        let mut s = sim::Sim::with_focus_in(seed, sim::Pace::Month, vp.w, vp.h, focus, Some(map::Biome::Temperate));
        s.ending.world_days = 1e9;
        s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
        s.run_to(60.0 * 86400.0);
        s.plan_rail();
        for k in 0..(40 * 60 * 4) {
            s.transport_step(0.25);
            if k % 2 != 0 {
                continue;
            }
            // B254 r3: how many boats are mid-turnaround this sample, wide or tight
            for m in s.rail.movers.iter().filter(|m| m.shuttle && matches!(m.kind, MoverKind::Boat | MoverKind::Ferry | MoverKind::Ship)) {
                let l: f32 = m.route.windows(2).map(|w| ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs()) as f32).sum();
                if l <= 0.0 {
                    continue;
                }
                let d = m.travelled.rem_euclid(2.0 * l);
                let (at_end, at_start) = ((d - l).abs() <= 1.4, d <= 1.4 || d >= 2.0 * l - 1.4);
                if at_end {
                    if m.turn & sim::rail::BOAT_END_WIDE != 0 { wide_turn += 1 } else { tight_turn += 1 }
                } else if at_start {
                    if m.turn & sim::rail::BOAT_START_WIDE != 0 { wide_turn += 1 } else { tight_turn += 1 }
                }
            }
            for b in transitview::bodies(&s, false) {
                let mk = match b.kind {
                    render::rail::Kind::Boat => MoverKind::Boat,
                    render::rail::Kind::Ferry => MoverKind::Ferry,
                    render::rail::Kind::Ship => MoverKind::Ship,
                    _ => continue,
                };
                bodies_seen += 1;
                let wake = b.lift == 0;
                let mut parts = vec![((b.x, b.y), mk, b.set)];
                // The tow: what the renderer draws behind a tug is a barge at
                // each trail point, with the tug's heading.
                for i in 0..b.cars as usize {
                    parts.push((b.trail[i], MoverKind::Boat, 12));
                    tows += 1;
                }
                for (pos, kind, set) in parts {
                    let d = hull_dims(kind, set);
                    let wet = hull_points(&d, pos, b.dir, wake).iter().all(|&(x, y)| {
                        let (tx, ty) = (x.floor() as i32, y.floor() as i32);
                        s.map.in_bounds(tx, ty) && s.map.at(tx, ty).is_water()
                    });
                    if !wet {
                        bad += 1;
                        first.get_or_insert(format!("seed {seed} step {k} {:?} set {set} at {pos:?} dir {:?}", kind, b.dir));
                    }
                }
            }
        }
    }
    let _ = &mut turn_hulls_checked;
    println!("{bodies_seen} drawn boats, {tows} tow barges, {bad} on land; boat samples mid-turnaround: {wide_turn} wide, {tight_turn} tight");
    assert!(bodies_seen > 0, "no boats at all");
    assert_eq!(bad, 0, "first: {first:?}");
}
