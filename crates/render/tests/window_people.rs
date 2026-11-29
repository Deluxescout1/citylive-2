//! B81: people at lit windows. A lit pane may hold a dark head and shoulders; the
//! choice belongs to the pane (a hash), so a window that is lit stays the same
//! window, and only panes big enough to hold a person ever show one.

use render::windows::{has_silhouette, silhouette_hit};

/// The pixels of a `w` x `h` pane that are person, for one of the three places
/// they can stand.
fn mask(w: usize, h: usize, variant: u32) -> Vec<Vec<bool>> {
    (0..h)
        .map(|y| (0..w).map(|x| silhouette_hit(x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32, variant)).collect())
        .collect()
}

#[test]
fn about_one_lit_pane_in_five_has_somebody_in_it() {
    let mut n = 0;
    for i in 0..20000u32 {
        let h = i.wrapping_mul(0x9E37_79B1) ^ (i >> 3).wrapping_mul(0x85EB_CA6B);
        if has_silhouette(h) {
            n += 1;
        }
    }
    let share = n as f32 / 20000.0;
    assert!((0.15..=0.25).contains(&share), "{share} of panes have a person in them");
}

#[test]
fn a_person_has_a_head_over_shoulders_inside_the_pane() {
    for (w, h) in [(4usize, 6usize), (5, 8), (6, 10), (8, 14)] {
        for variant in 0..3 {
            let m = mask(w, h, variant);
            let rows: Vec<usize> = (0..h).filter(|&y| m[y].iter().any(|&b| b)).collect();
            assert!(!rows.is_empty(), "{w}x{h} pane variant {variant}: nobody");
            // Head in the upper half, shoulders reaching the sill.
            assert!(rows[0] <= h / 2, "{w}x{h}: the head starts at row {}", rows[0]);
            assert_eq!(*rows.last().unwrap(), h - 1, "{w}x{h}: the shoulders stop short of the sill");
            // The shoulders are wider than the head.
            let width = |y: usize| m[y].iter().filter(|&&b| b).count();
            let head = width(rows[0]);
            let shoulders = width(h - 1);
            assert!(shoulders >= head, "{w}x{h}: shoulders {shoulders} vs head {head}");
            // And a person is a part of the pane, not all of it: light remains.
            let total: usize = (0..h).map(width).sum();
            assert!(total * 2 <= w * h, "{w}x{h}: the person fills {total} of {} px", w * h);
        }
    }
}

#[test]
fn a_pane_too_small_for_a_person_stays_lit() {
    for (w, h) in [(2usize, 3usize), (3, 5), (3, 8), (6, 5)] {
        assert!(mask(w, h, 0).iter().all(|r| r.iter().all(|&b| !b)), "{w}x{h} pane shows a person");
    }
}

#[test]
fn the_three_places_differ() {
    let a = mask(8, 14, 0);
    let b = mask(8, 14, 1);
    let c = mask(8, 14, 2);
    assert!(a != b && b != c && a != c);
}
