//! B103/D97: people, cars and doors share one scale. A grown-up is about as tall
//! as a car sprite, a child two thirds of that, and a door is taller than the
//! person who walks through it.

use buildkit::parts::{DOOR_MIN_H, DOOR_MIN_W, fit_door};
use render::people::{POSE_STAND, POSE_WALK};
use render::people_art::{ADULT_PX, CHILD_PX, figure_sprite};
use render::traffic::{Style, style_sprite};

/// The figure itself: from the top of the head (outline included) down to the
/// feet row, which is the sprite's anchor.
fn figure_height(pose: u8, child: bool) -> i32 {
    let s = figure_sprite(pose, 3, 0, child, false);
    s.ay + 1
}

#[test]
fn a_person_is_about_as_tall_as_a_car_and_a_door_fits_them() {
    let adult = figure_height(POSE_STAND, false);
    let child = figure_height(POSE_STAND, true);
    assert!((ADULT_PX..=ADULT_PX + 2).contains(&adult), "adult {adult} px");
    assert!((CHILD_PX..=CHILD_PX + 2).contains(&child), "child {child} px");
    // A child is about two thirds of a grown-up (D97).
    let ratio = child as f32 / adult as f32;
    assert!((0.6..=0.72).contains(&ratio), "child/adult {ratio}");

    // The car: the whole sprite of an ordinary saloon, wheels to roof.
    let car = style_sprite(Style::Saloon, 0, 0);
    let car_h = car.h as i32;
    let car_body = Style::Saloon.dims().2 as i32;
    let r = adult as f32 / car_h as f32;
    println!("person {adult} px, child {child} px, car sprite {car_h} px ({car_body} px body), ratio {r:.2}");
    assert!(
        (0.9..=1.6).contains(&r),
        "a person is {adult} px against a {car_h} px car sprite ({car_body} px body): {r:.2}x"
    );

    // Doors: whatever size a style asks for, the door is built as tall as a
    // person plus a hand's room over the hat, and wide enough for the shoulders.
    for (w, h, wall) in [(6, 10, 30), (6, 11, 26), (7, 12, 40), (8, 13, 60), (10, 14, 80)] {
        let (_, top, nw, nh) = fit_door(10, wall - h, w, h);
        assert!(nh >= adult + 2, "a {w}x{h} door became {nw}x{nh}, under a {adult} px person");
        assert!(nw >= DOOR_MIN_W && nh >= DOOR_MIN_H);
        assert!(top >= 2, "the door top is {top} rows into the wall");
    }
    // A low wall cannot grow a door taller than itself, but never shrinks one.
    let (_, top, _, nh) = fit_door(4, 5, 6, 8);
    assert!(nh >= 8 && top >= 2 - 8, "low wall: {top} {nh}");
}

#[test]
fn walking_and_standing_figures_stand_on_the_same_feet() {
    let a = figure_sprite(POSE_WALK, 0, 0, false, false);
    let b = figure_sprite(POSE_STAND, 0, 0, false, false);
    // Both sprites are anchored on the feet row, with the same two shadow rows
    // under it.
    assert_eq!(a.h as i32 - 1 - a.ay, b.h as i32 - 1 - b.ay);
}
