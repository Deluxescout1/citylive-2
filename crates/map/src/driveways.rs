//! Family-home driveways (B173 / D166): layout, surface, shelter and parking bays.
//!
//! Detached and semi-detached family homes (`LotKind::House`) from the motor-car
//! era park 1 or 2 cars on their own lot rather than on the street kerb. Both
//! `sim` (routing, parking, collision audit), `buildkit` (house setback, fence
//! gaps, carport/garage, garden), and `render` (driveway paving, dropped kerb,
//! ground audit) read this single definition.
//!
//! Coordinates use [`crate::carplaces::Frame`]: `t` runs `0..al` along the street
//! frontage and `d` runs `0..dl` inward from the kerb (`d = 0` at the street edge).

use crate::Biome;
use crate::carplaces::{Frame, Nose, Rect};

/// Paving material of a residential driveway.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Surface {
    #[default]
    None,
    Gravel,
    Concrete,
}

/// Shelter at the head of a residential driveway.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Shelter {
    #[default]
    Pad,
    Carport,
    Garage,
}

/// Compact specification of a family home's driveway (packs into 1 byte for
/// `CityObj` and `BuildingSpec`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct DrivewaySpec {
    pub surface: Surface,
    pub shelter: Shelter,
    pub two_car: bool,
    pub side_hi: bool,
    pub newer: bool,
}

impl DrivewaySpec {
    pub fn has_driveway(self) -> bool {
        self.surface != Surface::None
    }

    pub fn encode(self) -> u8 {
        if self.surface == Surface::None {
            return 0;
        }
        let s = match self.surface {
            Surface::None => 0,
            Surface::Gravel => 1,
            Surface::Concrete => 2,
        };
        let sh = match self.shelter {
            Shelter::Pad => 0,
            Shelter::Carport => 1,
            Shelter::Garage => 2,
        };
        s | (sh << 2)
            | ((self.two_car as u8) << 4)
            | ((self.side_hi as u8) << 5)
            | ((self.newer as u8) << 6)
    }

    pub fn decode(v: u8) -> Self {
        let surface = match v & 0b11 {
            1 => Surface::Gravel,
            2 => Surface::Concrete,
            _ => return Self::default(),
        };
        let shelter = match (v >> 2) & 0b11 {
            1 => Shelter::Carport,
            2 => Shelter::Garage,
            _ => Shelter::Pad,
        };
        Self {
            surface,
            shelter,
            two_car: (v & (1 << 4)) != 0,
            side_hi: (v & (1 << 5)) != 0,
            newer: (v & (1 << 6)) != 0,
        }
    }
}

/// A parked car slot on a house driveway, in lot-local `(t, d)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrivewayBay {
    pub t: f32,
    pub d: f32,
    pub nose: Nose,
}

/// Complete lot-local geometry for a house with a driveway.
#[derive(Clone, Copy, Debug)]
pub struct DrivewayLayout {
    pub spec: DrivewaySpec,
    /// Lot-local frame (`t` along frontage, `d` inward from kerb).
    pub al: f32,
    pub dl: f32,
    /// Paved driveway strip + parking pad (in `(t, d)`).
    pub drive_rect: Rect,
    /// Optional carport or garage footprint at the head of the driveway.
    pub shelter_rect: Option<Rect>,
    /// Disjoint buildable zone for the house massing + front/back garden.
    pub house_rect: Rect,
    /// 1 or 2 parking bay centres on `drive_rect`, nose pointing inward.
    pub bays: [Option<DrivewayBay>; 2],
    /// Frontage `t` range `[t0, t1]` where the driveway meets the street (`d = 0`).
    pub mouth_span: (f32, f32),
    /// Centre `t` of the driveway mouth.
    pub mouth_t: f32,
}

impl DrivewayLayout {
    pub fn bay_count(&self) -> usize {
        self.bays.iter().filter(|b| b.is_some()).count()
    }

    pub fn iter_bays(&self) -> impl Iterator<Item = DrivewayBay> + '_ {
        self.bays.iter().flatten().copied()
    }
}

/// Decide the driveway surface, shelter, and capacity for a lot.
#[allow(clippy::too_many_arguments)]
pub fn classify(
    is_house: bool,
    w: i32,
    h: i32,
    front: u8,
    style: u8,
    seed: u32,
    vehicle_era: u8,
    biome: Biome,
    newer: bool,
    household_cars: u8,
) -> DrivewaySpec {
    // Only detached/semi-detached family homes in the motor-car era, on lots
    // big enough to hold a driveway (at least 2 tiles on one side).
    if !is_house || vehicle_era == 0 || w.max(h) < 2 || w.min(h) < 1 {
        return DrivewaySpec::default();
    }
    let shallow_or_narrow = w.min(h) < 2;
    let wealthy = style == 4; // District::HighEnd
    let suburb = style == 2;  // District::Suburb
    let hot_biome = matches!(
        biome,
        Biome::Desert | Biome::Tropical | Biome::Savanna | Biome::Lagoon | Biome::Islands
    );
    let harsh_biome = matches!(biome, Biome::Desert | Biome::Tundra | Biome::Alpine);

    let surface = if wealthy {
        Surface::Concrete
    } else if suburb {
        if vehicle_era >= 2 || newer || (harsh_biome && seed % 5 != 0) || (!harsh_biome && seed % 4 != 0) {
            Surface::Concrete
        } else {
            Surface::Gravel
        }
    } else {
        // Older town core / European / farmhouse edge lots.
        let gravel_odds = if vehicle_era == 1 {
            2
        } else if harsh_biome {
            2
        } else {
            3
        };
        if !newer && seed % gravel_odds == 0 {
            Surface::Gravel
        } else {
            Surface::Concrete
        }
    };

    let shelter = if shallow_or_narrow {
        Shelter::Pad
    } else if hot_biome {
        if wealthy && newer && seed % 3 == 0 {
            Shelter::Garage
        } else if seed % 7 == 0 && !wealthy {
            Shelter::Pad
        } else {
            Shelter::Carport
        }
    } else if wealthy || (newer && vehicle_era >= 2 && seed % 5 != 0) {
        Shelter::Garage
    } else if vehicle_era >= 2 && (suburb || newer) && seed % 3 == 0 {
        Shelter::Garage
    } else if seed % 4 == 1 {
        Shelter::Carport
    } else {
        Shelter::Pad
    };

    let two_car = !shallow_or_narrow && household_cars >= 2;
    // `t` always grows with +x / +y, i.e. towards the camera, so the drive sits on
    // the camera-near side (`t` near `al`) of every lot, whatever its frontage: a
    // drive on the far side ran behind its own house wall and the parked cars
    // looked like they stood on the lawn (B173 round 2).
    let _ = front;
    let side_hi = true;

    DrivewaySpec {
        surface,
        shelter,
        two_car,
        side_hi,
        newer,
    }
}

/// Compute the lot-local driveway, shelter, house zone, and car bays.
pub fn layout(w: i32, h: i32, front: u8, spec: DrivewaySpec) -> Option<DrivewayLayout> {
    if !spec.has_driveway() || w.max(h) < 2 || w.min(h) < 1 {
        return None;
    }
    let f = Frame::new(0, 0, w, h, front);
    let (al, dl) = f.size();

    if al >= 1.8 && dl >= 1.8 {
        // Standard 2x2, 3x3 (or larger) suburban lot.
        let two_wide = spec.two_car && (spec.shelter != Shelter::Pad || al >= 2.8);
        let dw = if two_wide {
            if al >= 2.8 { 1.00 } else { 0.92 }
        } else {
            0.54
        };
        let t_c = if two_wide {
            if spec.side_hi { al - 0.52 } else { 0.52 }
        } else if spec.side_hi {
            al - 0.50
        } else {
            0.50
        };
        let (dt0, dt1) = ((t_c - dw * 0.5).max(0.06), (t_c + dw * 0.5).min(al - 0.06));
        let mouth_t = (dt0 + dt1) * 0.5;
        let lat_off = if al >= 2.8 { 0.26 } else { 0.24 };

        let (drive_d1, shelter_rect, bays) = match spec.shelter {
            Shelter::Garage | Shelter::Carport => {
                let s_depth = if dl >= 2.8 { 0.78 } else { 0.62 };
                let s_d0 = (dl - 0.08 - s_depth).max(1.26);
                let s_d1 = dl - 0.08;
                let sh = Rect::new(dt0, dt1, s_d0, s_d1);
                // Carport leaves the concrete/gravel pad under its canopy too;
                // Garage ends the outdoor driveway right at the garage door.
                let dr_d1 = if spec.shelter == Shelter::Carport { s_d1 } else { s_d0 };
                let bay_d = if dl >= 2.8 { (s_d0 * 0.56).clamp(0.65, 1.05) } else { (s_d0 * 0.52).clamp(0.56, 0.70) };
                let b = if spec.two_car {
                    [
                        Some(DrivewayBay { t: mouth_t - lat_off, d: bay_d, nose: Nose::In }),
                        Some(DrivewayBay { t: mouth_t + lat_off, d: bay_d, nose: Nose::In }),
                    ]
                } else {
                    [
                        Some(DrivewayBay { t: mouth_t, d: bay_d, nose: Nose::In }),
                        None,
                    ]
                };
                (dr_d1, Some(sh), b)
            }
            Shelter::Pad => {
                let dr_d1 = (dl - 0.08).min(2.30);
                let b = if spec.two_car {
                    if two_wide {
                        let bd = (dr_d1 * 0.50).clamp(0.56, 1.05);
                        [
                            Some(DrivewayBay { t: mouth_t - lat_off, d: bd, nose: Nose::In }),
                            Some(DrivewayBay { t: mouth_t + lat_off, d: bd, nose: Nose::In }),
                        ]
                    } else {
                        // Tandem along a single-width driveway on a 2x2 lot.
                        [
                            Some(DrivewayBay { t: mouth_t, d: 1.44, nose: Nose::In }),
                            Some(DrivewayBay { t: mouth_t, d: 0.52, nose: Nose::In }),
                        ]
                    }
                } else {
                    let bd = (dr_d1 * 0.52).clamp(0.58, 1.05);
                    [
                        Some(DrivewayBay { t: mouth_t, d: bd, nose: Nose::In }),
                        None,
                    ]
                };
                (dr_d1, None, b)
            }
        };

        let drive_rect = Rect::new(dt0, dt1, 0.0, drive_d1);
        let front_margin = if dl >= 2.8 { 0.32 } else { 0.20 };
        let back_margin = if dl >= 2.8 { 0.24 } else { 0.14 };
        let house_rect = if spec.side_hi {
            Rect::new(0.06, dt0 - 0.06, front_margin, dl - back_margin)
        } else {
            Rect::new(dt1 + 0.06, al - 0.06, front_margin, dl - back_margin)
        };

        return Some(DrivewayLayout {
            spec,
            al,
            dl,
            drive_rect,
            shelter_rect,
            house_rect,
            bays,
            mouth_span: (dt0, dt1),
            mouth_t,
        });
    }

    if al >= 1.8 && dl < 1.8 {
        // Wide & shallow 2x1 lot (front = 1 or 3): driveway up one side.
        let t_c = if spec.side_hi { al - 0.45 } else { 0.45 };
        let dw = 0.50;
        let (dt0, dt1) = ((t_c - dw * 0.5).max(0.06), (t_c + dw * 0.5).min(al - 0.06));
        let mouth_t = (dt0 + dt1) * 0.5;
        let dr_d1 = (dl - 0.06).max(0.86);
        let drive_rect = Rect::new(dt0, dt1, 0.0, dr_d1);
        let house_rect = if spec.side_hi {
            Rect::new(0.06, dt0 - 0.06, 0.16, dl - 0.06)
        } else {
            Rect::new(dt1 + 0.06, al - 0.06, 0.16, dl - 0.06)
        };
        return Some(DrivewayLayout {
            spec,
            al,
            dl,
            drive_rect,
            shelter_rect: None,
            house_rect,
            bays: [Some(DrivewayBay { t: mouth_t, d: 0.48, nose: Nose::In }), None],
            mouth_span: (dt0, dt1),
            mouth_t,
        });
    }

    // Narrow & deep 2x1 lot (front = 0 or 2): front parking pad, house set back.
    let (dt0, dt1) = (0.24, (al - 0.24).max(0.76));
    let mouth_t = (dt0 + dt1) * 0.5;
    let drive_rect = Rect::new(dt0, dt1, 0.0, 0.92);
    let house_rect = Rect::new(0.06, al - 0.06, 0.98, dl - 0.08);
    Some(DrivewayLayout {
        spec,
        al,
        dl,
        drive_rect,
        shelter_rect: None,
        house_rect,
        bays: [Some(DrivewayBay { t: mouth_t, d: 0.48, nose: Nose::In }), None],
        mouth_span: (dt0, dt1),
        mouth_t,
    })
}

/// Convert a lot-local `(t0, t1, d0, d1)` rectangle to world-space `(x0, y0, x1, y1)`.
pub fn rect_to_world(f: &Frame, r: Rect) -> (f32, f32, f32, f32) {
    let (ax, ay) = f.at(r.t0, r.d0);
    let (bx, by) = f.at(r.t1, r.d1);
    (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
}

/// World-space driveway rectangle `(x0, y0, x1, y1)` for a lot at `(x, y, w, h, front)`.
pub fn drive_world_rect(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    front: u8,
    spec: DrivewaySpec,
) -> Option<(f32, f32, f32, f32)> {
    let lay = layout(w, h, front, spec)?;
    let f = Frame::new(x, y, w, h, front);
    Some(rect_to_world(&f, lay.drive_rect))
}

/// World-space `(x, y, dir)` for the 1 or 2 driveway parking bays of a lot.
pub fn bays_world(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    front: u8,
    spec: DrivewaySpec,
) -> Vec<(f32, f32, (f32, f32))> {
    let Some(lay) = layout(w, h, front, spec) else {
        return Vec::new();
    };
    let f = Frame::new(x, y, w, h, front);
    lay.iter_bays()
        .map(|b| {
            let (wx, wy) = f.at(b.t, b.d);
            (wx, wy, f.dir(b.nose))
        })
        .collect()
}

/// World-space tile `(tx, ty)` just inside the lot at the driveway mouth, and the
/// outward unit vector `(fx, fy)` toward the street.
pub fn mouth_tile_and_dir(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    front: u8,
    spec: DrivewaySpec,
) -> Option<((i32, i32), (i32, i32))> {
    let lay = layout(w, h, front, spec)?;
    let f = Frame::new(x, y, w, h, front);
    let (mx, my) = f.at(lay.mouth_t, 0.25);
    let (_, face) = f.axes();
    Some((
        (mx.floor() as i32, my.floor() as i32),
        (face.0.round() as i32, face.1.round() as i32),
    ))
}

/// Street-edge dropped-kerb mouth on an adjacent street tile `(sx, sy)`:
/// returns `(edge_index, t0_along_edge, t1_along_edge, surface)` if this lot's
/// driveway meets the lot edge beside `(sx, sy)`.
/// Edge index matches `render::terrain::draw_street_edges`:
/// `0 = v=0 (north, -y)`, `1 = u=1 (east, +x)`, `2 = v=1 (south, +y)`, `3 = u=0 (west, -x)`.
pub fn dropped_kerb_for_street_tile(
    lx: i32,
    ly: i32,
    lw: i32,
    lh: i32,
    front: u8,
    spec: DrivewaySpec,
    sx: i32,
    sy: i32,
) -> Option<(usize, f32, f32, Surface)> {
    let lay = layout(lw, lh, front, spec)?;
    let f = Frame::new(lx, ly, lw, lh, front);
    let (ax, ay) = f.at(lay.mouth_span.0, 0.0);
    let (bx, by) = f.at(lay.mouth_span.1, 0.0);
    let (x0, x1) = (ax.min(bx), ax.max(bx));
    let (y0, y1) = (ay.min(by), ay.max(by));

    // Check which side of the lot the street tile touches (within 1 tile gap too).
    match front % 4 {
        0 => {
            // Street is on +x (sx >= lx + lw). Lot edge is x = lx + lw, street's u=0 (-x) edge touches lot!
            if sx < lx + lw || sx > lx + lw + 1 || sy < ly || sy >= ly + lh {
                return None;
            }
            let lo = (y0 - sy as f32).clamp(0.0, 1.0);
            let hi = (y1 - sy as f32).clamp(0.0, 1.0);
            (hi > lo + 0.02).then_some((3, lo, hi, spec.surface))
        }
        1 => {
            // Street is on +y (sy >= ly + lh). Street's v=0 (-y) edge touches lot!
            if sy < ly + lh || sy > ly + lh + 1 || sx < lx || sx >= lx + lw {
                return None;
            }
            let lo = (x0 - sx as f32).clamp(0.0, 1.0);
            let hi = (x1 - sx as f32).clamp(0.0, 1.0);
            (hi > lo + 0.02).then_some((0, lo, hi, spec.surface))
        }
        2 => {
            // Street is on -x (sx <= lx - 1). Street's u=1 (+x) edge touches lot!
            if sx > lx - 1 || sx < lx - 2 || sy < ly || sy >= ly + lh {
                return None;
            }
            let lo = (y0 - sy as f32).clamp(0.0, 1.0);
            let hi = (y1 - sy as f32).clamp(0.0, 1.0);
            (hi > lo + 0.02).then_some((1, lo, hi, spec.surface))
        }
        _ => {
            // Street is on -y (sy <= ly - 1). Street's v=1 (+y) edge touches lot!
            if sy > ly - 1 || sy < ly - 2 || sx < lx || sx >= lx + lw {
                return None;
            }
            let lo = (x0 - sx as f32).clamp(0.0, 1.0);
            let hi = (x1 - sx as f32).clamp(0.0, 1.0);
            (hi > lo + 0.02).then_some((2, lo, hi, spec.surface))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_round_trips_through_u8() {
        for surface in [Surface::None, Surface::Gravel, Surface::Concrete] {
            for shelter in [Shelter::Pad, Shelter::Carport, Shelter::Garage] {
                for two_car in [false, true] {
                    for side_hi in [false, true] {
                        for newer in [false, true] {
                            let s = DrivewaySpec { surface, shelter, two_car, side_hi, newer };
                            let d = DrivewaySpec::decode(s.encode());
                            if surface == Surface::None {
                                assert_eq!(d.surface, Surface::None);
                            } else {
                                assert_eq!(d, s);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bays_are_strictly_inside_lot_and_on_driveway_without_overlap() {
        // Worst-case residential car at real scale: Estate 17*1.5 / 35.78 = 0.713 long,
        // Minivan 8*1.5*0.88 / 35.78 = 0.295 wide.
        let half_len = 0.356f32;
        let half_wid = 0.148f32;

        for &(w, h) in &[(2, 2), (3, 3), (2, 1), (1, 2)] {
            for front in 0..4u8 {
                for shelter in [Shelter::Pad, Shelter::Carport, Shelter::Garage] {
                    for two_car in [false, true] {
                        for side_hi in [false, true] {
                            let spec = DrivewaySpec {
                                surface: Surface::Concrete,
                                shelter,
                                two_car,
                                side_hi,
                                newer: true,
                            };
                            let lay = layout(w, h, front, spec).expect("house lot has layout");
                            let f = Frame::new(10, 20, w, h, front);
                            let (drx0, dry0, drx1, dry1) = rect_to_world(&f, lay.drive_rect);
                            let (hx0, hy0, hx1, hy1) = rect_to_world(&f, lay.house_rect);
                            // House and driveway never overlap.
                            assert!(
                                drx1 <= hx0 + 1e-4 || hx1 <= drx0 + 1e-4 || dry1 <= hy0 + 1e-4 || hy1 <= dry0 + 1e-4,
                                "house overlaps driveway for {w}x{h} front {front} {spec:?}"
                            );
                            let bays = bays_world(10, 20, w, h, front, spec);
                            assert!(!bays.is_empty());
                            for &(bx, by, dir) in &bays {
                                let (lx, ly) = if dir.0.abs() > 0.5 { (half_len, half_wid) } else { (half_wid, half_len) };
                                // Strictly inside lot.
                                assert!(
                                    bx - lx >= 10.0 && bx + lx <= 10.0 + w as f32
                                        && by - ly >= 20.0 && by + ly <= 20.0 + h as f32,
                                    "car ({bx},{by}) +/- ({lx},{ly}) outside lot {w}x{h} front {front} {spec:?}"
                                );
                                // Strictly on driveway.
                                assert!(
                                    bx - lx >= drx0 - 0.06 && bx + lx <= drx1 + 0.06
                                        && by - ly >= dry0 - 0.06 && by + ly <= dry1 + 0.06,
                                    "car ({bx},{by}) outside drive ({drx0},{dry0})..({drx1},{dry1}) for {w}x{h} front {front} {spec:?}"
                                );
                            }
                            if bays.len() == 2 {
                                let (a, b) = (bays[0], bays[1]);
                                let (ax, ay) = if a.2.0.abs() > 0.5 { (half_len, half_wid) } else { (half_wid, half_len) };
                                let sep = ((a.0 - b.0).abs() - 2.0 * ax).max((a.1 - b.1).abs() - 2.0 * ay);
                                assert!(sep > 0.02, "two cars overlap on {w}x{h} front {front} {spec:?}: sep {sep}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn biome_and_wealth_rules_match_brief() {
        let carports = (1..=20u32)
            .filter(|&seed| classify(true, 2, 2, 1, 2, seed, 2, Biome::Desert, true, 1).shelter == Shelter::Carport)
            .count();
        assert!(carports >= 15, "hot biome should favour carport, got {carports}/20");

        let rich = classify(true, 3, 3, 1, 4, 7, 2, Biome::Temperate, true, 2);
        assert_eq!(rich.surface, Surface::Concrete);
        assert_eq!(rich.shelter, Shelter::Garage);
        assert!(rich.two_car);

        let pre_car = classify(true, 2, 2, 1, 2, 7, 0, Biome::Temperate, false, 1);
        assert_eq!(pre_car.surface, Surface::None);

        let terrace = classify(false, 2, 2, 1, 0, 7, 2, Biome::Temperate, false, 1);
        assert_eq!(terrace.surface, Surface::None);
    }
}
