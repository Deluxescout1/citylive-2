//! B185 (D172): wide bends for the railway.
//!
//! The router lays the line on tiles with long straights and the odd corner.
//! A corner of one tile (or a staircase of tiles) is a half-tile bend once the
//! line is drawn (`map::railcurve`): a 1.36-tile car swings across it. Here a
//! bend is **re-laid as a circular arc of 2 or 3 tiles radius** between its two
//! long straights, wherever the ground (and the town) leaves room:
//!
//! * the new route may not touch water, a street, a plot, a platform or any
//!   other railway, and not within a tile of a building;
//! * where there is no room the old bend stays (never a worse one);
//! * a bend that cannot be rounded to 2 tiles in the room between its two
//!   neighbours is left as it is (sidings in yards stay tight on purpose).
//!
//! `plan` is pure: tiles in, replacements out. The sim applies one at a time
//! (`Sim::bend_works_step`): the line is closed, the crews work, the new bend
//! is cut in, the line opens.

use map::railcurve;

/// One bend re-laid: the old tiles `ia+1 .. jb` (exclusive both ends) become
/// `tiles`.
#[derive(Clone, Debug, PartialEq)]
pub struct Replace {
    pub ia: usize,
    pub jb: usize,
    pub tiles: Vec<(i32, i32)>,
    pub radius: i32,
    /// The corner the arc rounds off.
    pub corner: (i32, i32),
}

/// What `plan` found.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub reps: Vec<Replace>,
    /// Tight bends that stay (no room, or not a plain corner).
    pub kept: usize,
    /// Why each bend stayed (for the tests and the handback).
    pub why: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    dir: (i32, i32),
    start: usize,
    end: usize,
}

impl Run {
    fn len(&self) -> usize {
        self.end - self.start
    }
}

/// A run this long (in steps) is a straight; shorter runs between two
/// straights are the stairs of a bend.
const LONG: usize = 4;
/// The widest arc the planner lays.
pub const MAX_RADIUS: i32 = 3;
/// The tightest bend the planner calls wide.
pub const MIN_ARC: i32 = 2;

fn runs_of(line: &[(i32, i32)]) -> Option<Vec<Run>> {
    let mut out: Vec<Run> = Vec::new();
    for (i, w) in line.windows(2).enumerate() {
        let d = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        if d.0.abs() + d.1.abs() != 1 {
            return None;
        }
        match out.last_mut() {
            Some(r) if r.dir == d => r.end = i + 1,
            _ => out.push(Run { dir: d, start: i, end: i + 1 }),
        }
    }
    Some(out)
}

/// The tiles of a quarter-circle of radius `r` from `t0` heading `d0`, ending
/// at `t0 + r*d0 + r*d1` heading `d1`, as a 4-connected list (both ends
/// included).
pub fn arc_tiles(t0: (i32, i32), d0: (i32, i32), d1: (i32, i32), r: i32) -> Vec<(i32, i32)> {
    let c = ((t0.0 + r * d1.0) as f32, (t0.1 + r * d1.1) as f32);
    let rf = r as f32;
    let mut out: Vec<(i32, i32)> = vec![t0];
    for k in 1..=96 {
        let th = std::f32::consts::FRAC_PI_2 * k as f32 / 96.0;
        let (s, co) = (th.sin(), th.cos());
        let p = (c.0 + rf * (-(d1.0 as f32) * co + d0.0 as f32 * s), c.1 + rf * (-(d1.1 as f32) * co + d0.1 as f32 * s));
        let t = (p.0.round() as i32, p.1.round() as i32);
        let last = *out.last().unwrap();
        if t == last {
            continue;
        }
        if (t.0 - last.0).abs() + (t.1 - last.1).abs() == 2 {
            // A corner cut: take the tile nearer the circle.
            let (a, b) = ((t.0, last.1), (last.0, t.1));
            let err = |q: (i32, i32)| (((q.0 as f32 - c.0).powi(2) + (q.1 as f32 - c.1).powi(2)).sqrt() - rf).abs();
            out.push(if err(a) <= err(b) { a } else { b });
        }
        out.push(t);
    }
    out
}

/// The tiles stepping from `a` (excluded) along `d` to `b` (included), or
/// `None` when `b` is not ahead of `a` on that axis (B185 r3: an unchecked
/// walk to an off-axis tile never ends and ate the server's memory).
fn walk(a: (i32, i32), b: (i32, i32), d: (i32, i32)) -> Option<Vec<(i32, i32)>> {
    let k = (b.0 - a.0) * d.0 + (b.1 - a.1) * d.1;
    if k < 0 || (a.0 + k * d.0, a.1 + k * d.1) != b {
        return None;
    }
    Some((1..=k).map(|i| (a.0 + i * d.0, a.1 + i * d.1)).collect())
}

/// A candidate: the old tiles `ia+1 .. jb` replaced by `tiles`.
struct Cand {
    ia: usize,
    jb: usize,
    tiles: Vec<(i32, i32)>,
}

/// The line is sound with this cut in: one unbroken chain, never back on
/// itself, on free ground and clear of the locked tiles.
fn check(
    line: &[(i32, i32)],
    c: &Cand,
    free: &dyn Fn(i32, i32) -> bool,
    locked: &dyn Fn(i32, i32) -> bool,
) -> Result<(), String> {
    if c.ia >= c.jb || c.jb >= line.len() {
        return Err("empty cut".into());
    }
    let kept: std::collections::HashSet<(i32, i32)> = line[..=c.ia].iter().chain(line[c.jb..].iter()).copied().collect();
    let removed: std::collections::HashSet<(i32, i32)> = line[c.ia + 1..c.jb].iter().copied().collect();
    let mut prev = line[c.ia];
    let mut seen = std::collections::HashSet::new();
    for &t in &c.tiles {
        if (t.0 - prev.0).abs() + (t.1 - prev.1).abs() != 1 {
            return Err(format!("gap at {t:?}"));
        }
        prev = t;
        if kept.contains(&t) || !seen.insert(t) {
            return Err(format!("{t:?} is already the line"));
        }
        if locked(t.0, t.1) {
            return Err(format!("{t:?} is locked"));
        }
        if !removed.contains(&t) && !free(t.0, t.1) {
            return Err(format!("ground at {t:?} is not free"));
        }
    }
    let j = line[c.jb];
    if (j.0 - prev.0).abs() + (j.1 - prev.1).abs() != 1 {
        return Err("does not join".into());
    }
    if let Some(t) = removed.iter().find(|t| locked(t.0, t.1)) {
        return Err(format!("old {t:?} is locked"));
    }
    if locked(line[c.ia].0, line[c.ia].1) && c.tiles.first() != line.get(c.ia + 1) {
        return Err(format!("start {:?} is locked", line[c.ia]));
    }
    if locked(line[c.jb].0, line[c.jb].1) && c.tiles.last() != line.get(c.jb - 1) {
        return Err(format!("end {:?} is locked", line[c.jb]));
    }
    Ok(())
}

/// A right-angle bend rounded with radius `r` at the corner `v` of the two
/// straights `rj` and `rk`.
fn corner(line: &[(i32, i32)], rj: Run, rk: Run, v: (i32, i32), r: i32) -> Option<Cand> {
    let (d0, d1) = (rj.dir, rk.dir);
    let at = |i: usize| line[i];
    let (sj, sk) = (at(rj.start), at(rk.start));
    let t0 = (v.0 - r * d0.0, v.1 - r * d0.1);
    let t1 = (v.0 + r * d1.0, v.1 + r * d1.1);
    let off0 = (t0.0 - sj.0) * d0.0 + (t0.1 - sj.1) * d0.1;
    if off0 < 0 {
        return None;
    }
    let ia = if off0 <= rj.len() as i32 { rj.start + off0 as usize } else { rj.end };
    let off1 = (t1.0 - sk.0) * d1.0 + (t1.1 - sk.1) * d1.1;
    if off1 > rk.len() as i32 {
        return None;
    }
    let jb = rk.start + off1.max(0) as usize;
    let mut tiles: Vec<(i32, i32)> = walk(at(ia), t0, d0)?;
    tiles.extend(arc_tiles(t0, d0, d1, r).into_iter().skip(1));
    if tiles.last() == Some(&at(jb)) {
        tiles.pop();
    }
    if t1 != at(jb) {
        let mut tail = walk(t1, at(jb), d1)?;
        tail.pop();
        tiles.extend(tail);
    }
    tiles.dedup();
    Some(Cand { ia, jb, tiles })
}

/// Two 45-degree steps (chamfer of `m` diagonal steps) rounding a corner `v`
/// between two orthogonal straights `rj` and `rk`, when a circular arc has no
/// room.
fn chamfer(line: &[(i32, i32)], rj: Run, rk: Run, v: (i32, i32), m: i32) -> Option<Cand> {
    let (d0, d1) = (rj.dir, rk.dir);
    let at = |i: usize| line[i];
    let (sj, sk) = (at(rj.start), at(rk.start));
    let t0 = (v.0 - m * d0.0, v.1 - m * d0.1);
    let t1 = (v.0 + m * d1.0, v.1 + m * d1.1);
    let off0 = (t0.0 - sj.0) * d0.0 + (t0.1 - sj.1) * d0.1;
    if off0 < 0 {
        return None;
    }
    let ia = if off0 <= rj.len() as i32 { rj.start + off0 as usize } else { rj.end };
    let off1 = (t1.0 - sk.0) * d1.0 + (t1.1 - sk.1) * d1.1;
    if off1 > rk.len() as i32 {
        return None;
    }
    let jb = rk.start + off1.max(0) as usize;
    let mut tiles: Vec<(i32, i32)> = walk(at(ia), t0, d0)?;
    let mut cur = t0;
    for _ in 0..m {
        cur = (cur.0 + d1.0, cur.1 + d1.1);
        tiles.push(cur);
        cur = (cur.0 + d0.0, cur.1 + d0.1);
        if cur != at(jb) {
            tiles.push(cur);
        }
    }
    if t1 != at(jb) {
        let mut tail = walk(t1, at(jb), d1)?;
        tail.pop();
        tiles.extend(tail);
    }
    tiles.dedup();
    Some(Cand { ia, jb, tiles })
}

/// Keep leg `rj` straight longer past `v` by `k` tiles (pushing the corner
/// outward around an inner obstacle), round with radius `r`, and rejoin `rk`.
fn shifted_corner(line: &[(i32, i32)], rj: Run, rk: Run, v: (i32, i32), r: i32, k: i32) -> Option<Cand> {
    let (d0, d1) = (rj.dir, rk.dir);
    let at = |i: usize| line[i];
    let (sj, sk) = (at(rj.start), at(rk.start));
    let v_out = (v.0 + k * d0.0, v.1 + k * d0.1);
    let t0 = (v_out.0 - r * d0.0, v_out.1 - r * d0.1);
    let off0 = (t0.0 - sj.0) * d0.0 + (t0.1 - sj.1) * d0.1;
    if off0 < 0 || off0 > rj.len() as i32 {
        return None;
    }
    let ia = rj.start + off0 as usize;
    // After the arc from t0 to t1_out = v_out + r*d1, run parallel to rk along
    // `v_out.0`.. until well past the corner, then jog back onto `rk`.
    let t1_out = (v_out.0 + r * d1.0, v_out.1 + r * d1.1);
    let off_after = (t1_out.0 - sk.0) * d1.0 + (t1_out.1 - sk.1) * d1.1;
    let join_off = off_after + k + 2 * r;
    if join_off > rk.len() as i32 {
        return None;
    }
    let jb = rk.start + join_off as usize;
    let mut tiles: Vec<(i32, i32)> = Vec::new();
    tiles.extend(arc_tiles(t0, d0, d1, r).into_iter().skip(1));
    // Step back inward by `k` tiles while advancing along `d1` using an R2 S-bend
    // or 45-degree diagonal steps.
    let mut cur = *tiles.last().unwrap_or(&t1_out);
    for _ in 0..k {
        cur = (cur.0 + d1.0, cur.1 + d1.1);
        tiles.push(cur);
        cur = (cur.0 - d0.0, cur.1 - d0.1);
        tiles.push(cur);
    }
    if cur != at(jb) {
        let step = ((at(jb).0 - cur.0).signum(), (at(jb).1 - cur.1).signum());
        if step.0.abs() + step.1.abs() != 1 {
            return None;
        }
        let mut tail = walk(cur, at(jb), step)?;
        tail.pop();
        tiles.extend(tail);
    }
    tiles.dedup();
    Some(Cand { ia, jb, tiles })
}

/// A jog (two parallel straights, one beside the other) joined by an S of two
/// arcs of radius `r`, with a 45-degree run between them when the shift is
/// wide. `shift_u` slides the S-curve along the straights to dodge crossings
/// or buildings.
fn jog(line: &[(i32, i32)], rj: Run, rk: Run, r: i32, shift_u: i32) -> Option<Cand> {
    let d = rj.dir;
    let at = |i: usize| line[i];
    let (sj, p0, pn, ek) = (at(rj.start), at(rj.end), at(rk.start), at(rk.end));
    // The lateral unit step from line j to line k, and the shift.
    let (n, w) = if d.0 != 0 {
        ((0, (pn.1 - p0.1).signum()), (pn.1 - p0.1).abs())
    } else {
        (((pn.0 - p0.0).signum(), 0), (pn.0 - p0.0).abs())
    };
    if w == 0 {
        return None;
    }
    let u = |q: (i32, i32)| (q.0 - sj.0) * d.0 + (q.1 - sj.1) * d.1;
    let (u0, un, ue) = (u(p0), u(pn), u(ek));
    let (rf, wf) = (r as f32, w as f32);
    let w45 = 2.0 * rf * (1.0 - std::f32::consts::FRAC_PI_4.cos());
    let (phi, s) = if wf <= w45 {
        ((1.0 - wf / (2.0 * rf)).acos(), 0.0)
    } else {
        (std::f32::consts::FRAC_PI_4, (wf - w45) / std::f32::consts::FRAC_PI_4.sin())
    };
    let len = 2.0 * rf * phi.sin() + s * phi.cos();
    let centre = (u0 + un) as f32 * 0.5;
    let ustart = (centre - len * 0.5).round() as i32 + shift_u;
    if ustart < 0 || (ustart + len.ceil() as i32 + 1) > ue {
        return None;
    }
    // The curve in (u, v), sampled finely.
    let mut pts: Vec<(f32, f32)> = Vec::new();
    let n_arc = 40;
    for k in 0..=n_arc {
        let th = phi * k as f32 / n_arc as f32;
        pts.push((rf * th.sin(), rf * (1.0 - th.cos())));
    }
    let e1 = *pts.last().unwrap();
    let e2 = (e1.0 + s * phi.cos(), e1.1 + s * phi.sin());
    let n_line = (s * 20.0).ceil() as i32;
    for k in 1..=n_line {
        let f = k as f32 / n_line as f32;
        pts.push((e1.0 + (e2.0 - e1.0) * f, e1.1 + (e2.1 - e1.1) * f));
    }
    let c2 = (e2.0 + rf * phi.sin(), e2.1 - rf * phi.cos());
    for k in 1..=n_arc {
        let psi = phi * (1.0 - k as f32 / n_arc as f32);
        pts.push((c2.0 - rf * psi.sin(), c2.1 + rf * psi.cos()));
    }
    let base = (sj.0 + ustart * d.0, sj.1 + ustart * d.1);
    let tile_of = |(uu, vv): (f32, f32)| {
        let (a, b) = (uu.round() as i32, vv.round() as i32);
        (base.0 + a * d.0 + b * n.0, base.1 + a * d.1 + b * n.1)
    };
    let mut raw: Vec<(i32, i32)> = vec![base];
    for &q in &pts {
        let t = tile_of(q);
        let last = *raw.last().unwrap();
        if t == last {
            continue;
        }
        if (t.0 - last.0).abs() + (t.1 - last.1).abs() == 2 {
            let (a, b) = ((t.0, last.1), (last.0, t.1));
            // the one nearer the curve
            let err = |c: (i32, i32)| {
                let (cu, cv) = (
                    (c.0 - base.0) * d.0 + (c.1 - base.1) * d.1,
                    (c.0 - base.0) * n.0 + (c.1 - base.1) * n.1,
                );
                pts.iter().map(|p| (p.0 - cu as f32).powi(2) + (p.1 - cv as f32).powi(2)).fold(f32::MAX, f32::min)
            };
            raw.push(if err(a) <= err(b) { a } else { b });
        }
        raw.push(t);
    }
    // On along line k to the old line.
    let last = *raw.last().unwrap();
    let ujoin = u(last) + 1;
    let jb = rk.start + (ujoin - un).max(0) as usize;
    if jb > rk.end {
        return None;
    }
    let mut tiles: Vec<(i32, i32)> = Vec::new();
    // Start: the curve begins on the old straight at `base` (an old tile).
    let ia = rj.start + ustart as usize;
    if ustart > u0 {
        return None;
    }
    tiles.extend(raw.into_iter().skip(1));
    let mut p = *tiles.last().unwrap_or(&base);
    while u(p) + 1 < u(at(jb)) {
        p = (p.0 + d.0, p.1 + d.1);
        tiles.push(p);
    }
    if tiles.last() == Some(&at(jb)) {
        tiles.pop();
    }
    tiles.dedup();
    Some(Cand { ia, jb, tiles })
}

/// Plan the next wide bend of `line`: the first tight bend that has the room.
/// `free(x, y)` says whether a tile that is not on the line may carry it;
/// `locked(x, y)` whether the tile must not change (the station, a crossing,
/// the yard). Cut it in with `apply` and ask again for the next.
pub fn plan(line: &[(i32, i32)], free: &dyn Fn(i32, i32) -> bool, locked: &dyn Fn(i32, i32) -> bool) -> Plan {
    let mut plan = Plan::default();
    if line.len() < 8 {
        return plan;
    }
    let Some(runs) = runs_of(line) else { return plan };
    let tight = railcurve::tight_spans(line);
    if tight.is_empty() {
        return plan;
    }
    // Straights (the first and last run end the line, whatever their length).
    let longs: Vec<usize> = (0..runs.len())
        .filter(|&i| i == 0 || i + 1 == runs.len() || runs[i].len() >= LONG)
        .collect();
    let at = |i: usize| line[i];
    for (gi, w) in longs.windows(2).enumerate() {
        let (jr, kr) = (w[0], w[1]);
        let (rj, rk) = (runs[jr], runs[kr]);
        let (lo, hi) = (rj.end.saturating_sub(1), (rk.start + 1).min(line.len() - 1));
        if !tight.iter().any(|&(a, b)| a <= hi && b >= lo) {
            continue;
        }
        let (d0, d1) = (rj.dir, rk.dir);
        let mut why = String::new();
        if d0.0 * d1.0 + d0.1 * d1.1 == 0 {
            let (sj, sk) = (at(rj.start), at(rk.start));
            let v = if d0.0 != 0 { (sk.0, sj.1) } else { (sj.0, sk.1) };
            for r in (MIN_ARC..=MAX_RADIUS).rev() {
                match corner(line, rj, rk, v, r) {
                    Some(c) => match check(line, &c, free, locked) {
                        Ok(()) => {
                            plan.reps.push(Replace { ia: c.ia, jb: c.jb, tiles: c.tiles, radius: r, corner: v });
                            return plan;
                        }
                        Err(e) => why = format!("corner r{r}: {e}"),
                    },
                    None => why = format!("corner r{r}: no room along the straights"),
                }
            }
            // Fallback 1: turn in two 45-degree steps when an arc does not clear.
            let no_new_tight = |c: &Cand| -> bool {
                let rep = Replace { ia: c.ia, jb: c.jb, tiles: c.tiles.clone(), radius: 2, corner: v };
                let after = apply(line, &rep);
                let end = c.ia + c.tiles.len() + 1;
                railcurve::tight_spans(&after)
                    .into_iter()
                    .all(|(a, b)| b < c.ia || a > end)
            };
            for m in [2i32, 3, 4] {
                if let Some(c) = chamfer(line, rj, rk, v, m) {
                    if check(line, &c, free, locked).is_ok() && no_new_tight(&c) {
                        plan.reps.push(Replace { ia: c.ia, jb: c.jb, tiles: c.tiles, radius: 2, corner: v });
                        return plan;
                    }
                }
            }
            // Fallback 2: keep the line straight longer past the corner and arc outside
            // (when the corner itself is not a locked crossing/bridge).
            if !locked(v.0, v.1) {
                for k in 3..=6 {
                    for r in [2, 3] {
                        if let Some(c) = shifted_corner(line, rj, rk, v, r, k) {
                            if check(line, &c, free, locked).is_ok() && no_new_tight(&c) {
                                plan.reps.push(Replace { ia: c.ia, jb: c.jb, tiles: c.tiles, radius: r, corner: v });
                                return plan;
                            }
                        }
                    }
                }
            }
        } else if d0 == d1 {
            for r in (MIN_ARC..=MAX_RADIUS).rev() {
                for shift in [0i32, -1, 1, -2, 2, -3, 3, -4, 4, -5, 5] {
                    match jog(line, rj, rk, r, shift) {
                        Some(c) => match check(line, &c, free, locked) {
                            Ok(()) => {
                                let v = at(rj.end);
                                plan.reps.push(Replace { ia: c.ia, jb: c.jb, tiles: c.tiles, radius: r, corner: v });
                                return plan;
                            }
                            Err(e) => {
                                if shift == 0 {
                                    why = format!("jog r{r}: {e}");
                                }
                            }
                        },
                        None => {
                            if shift == 0 {
                                why = format!("jog r{r}: no room along the straights");
                            }
                        }
                    }
                }
            }
        } else {
            // A 180-degree U-turn: try rounding the first or second half with R2.
            if jr + 2 <= kr {
                for mid in jr + 1..kr {
                    let rm = runs[mid];
                    if rm.dir.0 * d0.0 + rm.dir.1 * d0.1 == 0 {
                        let v1 = at(rm.start);
                        for r in [2, 3] {
                            if let Some(c) = corner(line, rj, rm, v1, r) {
                                if check(line, &c, free, locked).is_ok() {
                                    plan.reps.push(Replace { ia: c.ia, jb: c.jb, tiles: c.tiles, radius: r, corner: v1 });
                                    return plan;
                                }
                            }
                        }
                        let v2 = at(rm.end);
                        for r in [2, 3] {
                            if let Some(c) = corner(line, rm, rk, v2, r) {
                                if check(line, &c, free, locked).is_ok() {
                                    plan.reps.push(Replace { ia: c.ia, jb: c.jb, tiles: c.tiles, radius: r, corner: v2 });
                                    return plan;
                                }
                            }
                        }
                    }
                }
            }
            why = "a turn back on itself".into();
        }
        plan.kept += 1;
        plan.why.push(format!("g{gi} at {:?}: {why}", at(rj.end)));
    }
    plan
}

/// The line with one replacement cut in.
pub fn apply(line: &[(i32, i32)], r: &Replace) -> Vec<(i32, i32)> {
    let mut out = Vec::with_capacity(line.len() + r.tiles.len());
    out.extend_from_slice(&line[..=r.ia]);
    out.extend_from_slice(&r.tiles);
    out.extend_from_slice(&line[r.jb..]);
    out
}

/// Every replacement cut in (they never overlap), last first.
pub fn apply_all(line: &[(i32, i32)], reps: &[Replace]) -> Vec<(i32, i32)> {
    let mut out = line.to_vec();
    let mut order: Vec<&Replace> = reps.iter().collect();
    order.sort_by_key(|r| std::cmp::Reverse(r.ia));
    for r in order {
        out = apply(&out, r);
    }
    out
}

/// Plan and cut in bends until none is left that can be widened.
pub fn widen_all(line: &[(i32, i32)], free: &dyn Fn(i32, i32) -> bool, locked: &dyn Fn(i32, i32) -> bool) -> (Vec<(i32, i32)>, Plan) {
    let mut line = line.to_vec();
    for _ in 0..24 {
        let p = plan(&line, free, locked);
        match p.reps.first() {
            Some(r) => line = apply(&line, r),
            None => return (line, p),
        }
    }
    let p = plan(&line, free, locked);
    (line, p)
}

/// Track crews at work on one bend (D172). Not saved: a reload starts the
/// works again from the closed line (the line itself only changes at the end).
#[derive(Clone, Debug)]
pub struct BendWorks {
    /// Rail clock when the line was closed.
    pub closed: f64,
    /// Rail clock when the last train had cleared and the crews started.
    pub building: Option<f64>,
    pub rep: Replace,
    /// Every tile the works touch: the old bend and the new one.
    pub site: Vec<(i32, i32)>,
}

/// Seconds of rail clock the crews take once the line is clear.
pub const BEND_BUILD_SECS: f64 = 600.0;
/// How often the planner looks for a tight bend to rebuild, and how often it
/// looks again when there was nothing it could do.
const LOOK_EVERY: f64 = 240.0;
const LOOK_AGAIN: f64 = 1800.0;

impl BendWorks {
    /// 0 while the line is being cleared; then 0..1 over the build.
    pub fn progress(&self, clock: f64) -> f32 {
        match self.building {
            Some(t) => ((clock - t) / BEND_BUILD_SECS).clamp(0.0, 1.0) as f32,
            None => 0.0,
        }
    }
}

use crate::Sim;
use map::Kind;

impl Sim {
    /// May a new tile of the line stand here? Open, level ground that no street,
    /// plot (or the tile beside a plot, which the corridor would clear),
    /// platform, siding or other railway uses.
    fn bend_free(&self, lots: &std::collections::BTreeSet<(i32, i32)>, x: i32, y: i32, on_twin_ok: bool, civil: bool) -> bool {
        if !self.map.in_bounds(x, y) || x < 3 || y < 3 || x > self.map.w - 4 || y > self.map.h - 4 {
            return false;
        }
        let t = self.map.at(x, y);
        if t.is_water() || t.kind.is_lane() || t.relief() >= 2 {
            return false;
        }
        if matches!(t.kind, Kind::Rock | Kind::Sidewalk | Kind::Paved | Kind::Road | Kind::Bridge)
            || (!civil && t.kind == Kind::Scree)
        {
            return false;
        }
        for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            if lots.contains(&(x + dx, y + dy)) {
                return false;
            }
        }
        let p = (x, y);
        if (!on_twin_ok && self.rail.twin.contains(&p))
            || self.rail.sidings.contains(&p)
            || self.rail.tram_line.contains(&p)
            || self.rail.station_platform.is_some_and(|q| (q.0, q.1) == p)
            || self.on_track_ground_not_twin(x, y)
        {
            return false;
        }
        if let Some(sb) = &self.rail.station_build {
            let b = sb.building;
            if x >= b.x - 1 && x <= b.x + b.w && y >= b.y - 1 && y <= b.y + b.h {
                return false;
            }
        }
        for z in [self.rail.yard, self.rail.marina, self.rail.port].into_iter().flatten() {
            if x >= z.x - 1 && x <= z.x + z.w && y >= z.y - 1 && y <= z.y + z.h {
                return false;
            }
        }
        true
    }

    /// The tiles of `line` that must not change: the station stretch (the
    /// platforms and the second track are laid against it), the ground by the
    /// yard's sidings and by a street crossing.
    fn bend_locked_set(&self, line: &[(i32, i32)], anchor: Option<(i32, i32)>, window: usize) -> std::collections::HashSet<(i32, i32)> {
        let mut out = std::collections::HashSet::new();
        let station = self.rail.station.or(anchor);
        if let Some(si) = station.and_then(|st| line.iter().position(|&p| p == st)) {
            let (lo, hi) = (si.saturating_sub(window), (si + window).min(line.len() - 1));
            out.extend(line[lo..=hi].iter().copied());
        }
        let mut near = |c: (i32, i32), pad: i32| {
            for &p in line {
                if (p.0 - c.0).abs() <= pad && (p.1 - c.1).abs() <= pad {
                    out.insert(p);
                }
            }
        };
        let sidings = self.rail.sidings.clone();
        for c in sidings {
            near(c, 1);
        }
        if let Some(z) = self.rail.yard {
            for ty in (z.y - 1)..(z.y + z.h + 1) {
                for tx in (z.x - 1)..(z.x + z.w + 1) {
                    near((tx, ty), 0);
                }
            }
        }
        for (i, &p) in line.iter().enumerate() {
            let k = self.map.at(p.0, p.1).kind;
            if matches!(k, Kind::Paved | Kind::Road | Kind::Bridge) || self.map.at(p.0, p.1).is_water() {
                // Keep the crossing/bridge tile itself fixed (and its straight
                // neighbours if already straight), without locking bends 2 tiles away.
                out.insert(p);
                if i > 0 && i + 1 < line.len() {
                    let (a, b) = (line[i - 1], line[i + 1]);
                    if (p.0 - a.0, p.1 - a.1) == (b.0 - p.0, b.1 - p.1) {
                        out.insert(a);
                        out.insert(b);
                    }
                }
            }
        }
        out
    }

    /// The next bend of `line` that can be widened now (or none). `civil`: a
    /// new line may take a plot or two (the corridor is cleared for it, as for
    /// the rest of the line); a rebuild of a running line never does.
    pub fn plan_bends_in(&self, line: &[(i32, i32)], anchor: Option<(i32, i32)>, civil: bool) -> Plan {
        let lots = if civil { Default::default() } else { self.lot_tiles() };
        // A new line is laid before its station: the station is then put on a
        // straight of it. A running line keeps the platform stretch.
        let locked = self.bend_locked_set(line, anchor, if civil { 2 } else { 8 });
        plan(line, &|x, y| self.bend_free(&lots, x, y, true, civil), &|x, y| locked.contains(&(x, y)))
    }

    pub fn plan_bends(&self, line: &[(i32, i32)], anchor: Option<(i32, i32)>) -> Plan {
        self.plan_bends_in(line, anchor, false)
    }

    /// A new line, as it is laid: every bend that fits is a wide one. Returns
    /// the line and a log (what was widened, what had no room).
    pub(crate) fn widen_line(&self, mut line: Vec<(i32, i32)>, anchor: Option<(i32, i32)>) -> (Vec<(i32, i32)>, Vec<String>) {
        let mut log = Vec::new();
        if self.rail.skip_widen {
            return (line, log);
        }
        for _ in 0..24 {
            let p = self.plan_bends_in(&line, anchor, true);
            let Some(rep) = p.reps.first() else {
                log.extend(p.why);
                break;
            };
            log.push(format!("widened the bend at {:?} to radius {}", rep.corner, rep.radius));
            line = apply(&line, rep);
        }
        (line, log)
    }

    fn on_track_ground_not_twin(&self, x: i32, y: i32) -> bool {
        let p = (x, y);
        self.rail.line.contains(&p) && false
            || self.rail.station_build.as_ref().is_some_and(|sb| {
                sb.platforms.iter().any(|q| (q.0, q.1) == p) || sb.canopy.contains(&p) || sb.forecourt.contains(&p)
            })
    }

    /// Is the line shut for track works (no train runs)?
    pub fn line_closed(&self) -> bool {
        self.rail.bend_works.is_some()
    }

    /// The crews' site for the renderer: the tiles, and 0..1 progress (0 while
    /// the line is being cleared).
    pub fn bend_site(&self) -> Option<(&[(i32, i32)], f32, bool)> {
        let w = self.rail.bend_works.as_ref()?;
        Some((&w.site, w.progress(self.rail.clock), w.building.is_some()))
    }

    /// One tick of the track crews: look for a tight bend now and then, close
    /// the line, wait for the last train to clear, work, cut the new bend in and
    /// open the line again.
    pub(crate) fn bend_works_step(&mut self) {
        if !self.rail.planned || self.rail.line.len() < 12 || self.rail.station.is_none() {
            return;
        }
        let clock = self.rail.clock;
        match self.rail.bend_works.clone() {
            None => {
                if clock < self.rail.bends_next {
                    return;
                }
                let line = self.rail.line.clone();
                let p = self.plan_bends(&line, None);
                self.rail.bends_next = clock + if p.reps.is_empty() { LOOK_AGAIN } else { LOOK_EVERY };
                let Some(rep) = p.reps.first().cloned() else { return };
                let mut site: Vec<(i32, i32)> = line[rep.ia + 1..rep.jb].to_vec();
                site.extend(rep.tiles.iter().copied());
                site.sort_unstable();
                site.dedup();
                let c = rep.corner;
                self.rail.bend_works = Some(BendWorks { closed: clock, building: None, rep, site });
                self.events.push(crate::Event {
                    time: self.time,
                    text: format!("track crews close the railway to widen the bend at {},{}", c.0, c.1),
                });
            }
            Some(w) => {
                if w.building.is_none() {
                    let running = self.rail.movers.iter().any(|m| m.kind == crate::rail::MoverKind::Train);
                    if !running {
                        if let Some(bw) = self.rail.bend_works.as_mut() {
                            bw.building = Some(clock);
                        }
                    }
                    return;
                }
                if w.progress(clock) < 1.0 {
                    return;
                }
                // The works are done: the new bend goes in. Clear props on the
                // new bed only (never demolish existing buildings along the line).
                let line = apply(&self.rail.line, &w.rep);
                self.rail.line = line;
                self.rail.bend_works = None;
                self.refresh_portals();
                // The second track runs beside the line: laid again against it.
                if !self.rail.twin.is_empty() {
                    let twin = self.plan_twin_pub();
                    self.rail.twin = twin.into_iter().filter(|&(x, y)| !self.near_land_line(x, y, 48)).collect();
                }
                let mut clear_tiles = w.site.clone();
                for &(x, y) in &w.rep.tiles {
                    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        clear_tiles.push((x + dx, y + dy));
                    }
                }
                clear_tiles.sort_unstable();
                clear_tiles.dedup();
                self.clear_props(&clear_tiles);
                self.rail.next_train = clock + 20.0;
                self.rail.bends_next = clock + 60.0;
                self.events.push(crate::Event {
                    time: self.time,
                    text: format!("the railway reopens with a wider bend ({} tiles' radius)", w.rep.radius),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(_: i32, _: i32) -> bool {
        true
    }
    fn unlocked(_: i32, _: i32) -> bool {
        false
    }

    fn corner_line() -> Vec<(i32, i32)> {
        let mut l: Vec<(i32, i32)> = (0..14).map(|x| (x, 5)).collect();
        l.extend((6..20).map(|y| (13, y)));
        l
    }

    #[test]
    fn a_corner_becomes_a_wide_arc() {
        let line = corner_line();
        assert!(!railcurve::tight_spans(&line).is_empty(), "the corner should be tight");
        let p = plan(&line, &open, &unlocked);
        assert_eq!(p.reps.len(), 1, "{p:?}");
        assert_eq!(p.reps[0].radius, 3);
        let (new, _) = widen_all(&line, &open, &unlocked);
        for w in new.windows(2) {
            assert_eq!((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs(), 1, "gap at {w:?}");
        }
        let set: std::collections::HashSet<_> = new.iter().collect();
        assert_eq!(set.len(), new.len(), "the line crosses itself");
        assert_eq!(new[0], line[0]);
        assert_eq!(new.last(), line.last());
        let tight = railcurve::tight_spans(&new);
        assert!(tight.is_empty(), "still tight: {tight:?}");
        let c = railcurve::Curve::new(&new);
        let (r, _) = c.tightest(0.0, 1000.0);
        assert!(r >= railcurve::MIN_RADIUS, "radius {r}");
        // And planning again changes nothing.
        let again = plan(&new, &open, &unlocked);
        assert!(again.reps.is_empty(), "{again:?}");
    }

    #[test]
    fn a_staircase_is_rounded_to_one_bend() {
        let mut l: Vec<(i32, i32)> = (0..12).map(|x| (x, 2)).collect();
        // stairs
        let (mut x, mut y) = (11, 2);
        for _ in 0..3 {
            y += 1;
            l.push((x, y));
            x += 1;
            l.push((x, y));
        }
        l.extend((y + 1..y + 14).map(|yy| (x, yy)));
        let p = plan(&l, &open, &unlocked);
        // Whether the stairs read as a tight bend or as two 45-degree turns,
        // what comes out has no tight bend.
        let _ = p;
        let (new, _) = widen_all(&l, &open, &unlocked);
        assert!(railcurve::tight_spans(&new).is_empty(), "{:?}", railcurve::tight_spans(&new));
        // Two stairs is a bend.
        let mut l: Vec<(i32, i32)> = (0..12).map(|x| (x, 2)).collect();
        l.extend([(11, 3), (12, 3), (12, 4)]);
        l.extend((5..18).map(|y| (12, y)));
        let (new, _) = widen_all(&l, &open, &unlocked);
        assert!(railcurve::tight_spans(&new).is_empty(), "{:?}", railcurve::tight_spans(&new));
    }

    #[test]
    fn no_room_keeps_the_old_bend() {
        let line = corner_line();
        // Water on the arc's tiles.
        let p = plan(&line, &|x, y| !(x >= 10 && y <= 8), &unlocked);
        assert!(p.reps.is_empty());
        assert_eq!(p.kept, 1);
        // A locked crossing on the old corner.
        let p = plan(&line, &open, &|x, y| (x, y) == (13, 5));
        assert!(p.reps.is_empty());
    }

    #[test]
    fn short_legs_get_a_smaller_arc_or_none() {
        // legs of 5 on both sides of the corner: radius 3 does not fit twice
        // but one corner has the whole of each.
        let mut l: Vec<(i32, i32)> = (0..6).map(|x| (x, 0)).collect();
        l.extend((1..6).map(|y| (5, y)));
        let p = plan(&l, &open, &unlocked);
        assert_eq!(p.reps.len(), 1);
        assert_eq!(p.reps[0].radius, 3);
        // legs of 3: too short for a 2-tile arc plus the ends? 2 fits.
        let mut l: Vec<(i32, i32)> = (0..4).map(|x| (x, 0)).collect();
        l.extend((1..4).map(|y| (3, y)));
        l.extend((4..10).map(|x| (x, 3)));
        let (new, _) = widen_all(&l, &open, &unlocked);
        let set: std::collections::HashSet<_> = new.iter().collect();
        assert_eq!(set.len(), new.len());
    }

    #[test]
    fn two_bends_share_a_straight() {
        let mut l: Vec<(i32, i32)> = (0..10).map(|x| (x, 0)).collect();
        l.extend((1..9).map(|y| (9, y)));
        l.extend((10..20).map(|x| (x, 8)));
        let (new, _) = widen_all(&l, &open, &unlocked);
        for w in new.windows(2) {
            assert_eq!((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs(), 1);
        }
        assert!(railcurve::tight_spans(&new).is_empty(), "{:?}", railcurve::tight_spans(&new));
    }

    /// B185 r3: a U-turn whose orthogonal middle run is not next to the first
    /// straight put the corner off that straight's axis, and the walk to the
    /// arc's start never arrived (seed 11 ate 8 GB in seconds). The planner
    /// must come back, and with a sound line.
    #[test]
    fn a_u_turn_with_stairs_in_the_middle_comes_back() {
        // east 6, south 1, east 1, south 2, west 6
        let mut l: Vec<(i32, i32)> = (0..7).map(|x| (x, 0)).collect();
        l.push((6, 1));
        l.push((7, 1));
        l.extend([(7, 2), (7, 3)]);
        l.extend((1..7).map(|k| (7 - k, 3)));
        let p = plan(&l, &open, &unlocked);
        for r in &p.reps {
            assert!(r.tiles.len() < 64, "{r:?}");
        }
        let (new, _) = widen_all(&l, &open, &unlocked);
        for w in new.windows(2) {
            assert_eq!((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs(), 1, "gap at {w:?}");
        }
        // The walks themselves refuse a corner off the straight's axis.
        let runs = runs_of(&l).unwrap();
        assert!(corner(&l, runs[0], runs[3], (7, 1), 2).is_none());
        assert!(chamfer(&l, runs[0], runs[3], (7, 1), 2).is_none());
    }

    // ---- real cities ----

    fn city(seed: u64, days: f64) -> crate::Sim {
        use crate::Pace;
        let vp = map::world_for_viewport(1920, 1080);
        let focus = map::screen_to_tile(&vp, 960.0, 540.0);
        let mut s = crate::Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
        s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
        s.run_to(8.0 * 86400.0);
        s.plan_rail();
        s.run_to(days * 86400.0);
        s.plan_rail();
        s
    }

    /// The planner's own lines have no half-tile bend wherever the land had
    /// room, and the line is one unbroken, non-crossing chain of tiles.
    #[test]
    fn new_lines_have_wide_bends() {
        let mut seen = 0;
        for seed in [1u64, 3, 7, 9, 11, 13] {
            let s = city(seed, 20.0);
            let line = &s.rail.line;
            if line.len() < 12 {
                continue;
            }
            seen += 1;
            for w in line.windows(2) {
                assert_eq!((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs(), 1, "seed {seed}: a gap in the line");
            }
            let set: std::collections::HashSet<_> = line.iter().collect();
            assert_eq!(set.len(), line.len(), "seed {seed}: the line crosses itself");
            let tight = railcurve::tight_spans(line);
            // What is left is a bend that had no room (the planner reports it).
            let left = s.plan_bends(line, None);
            println!("seed {seed} planner: {:?}", s.rail.bend_log);
            println!("seed {seed}: {} tiles, tight spans {tight:?}, still to do {}, kept {}: {:?}", line.len(), left.reps.len(), left.kept, left.why);
            // Requirement 4: station and switches stay on straight track; twin has no gaps.
            if let Some(st) = s.rail.station {
                assert!(s.straight_at(line, st.0, st.1, 2), "seed {seed}: station {st:?} not on straight track");
            }
            for &sp in &s.rail.sidings {
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let lp = (sp.0 + dx, sp.1 + dy);
                    if line.contains(&lp) {
                        assert!(s.straight_at(line, lp.0, lp.1, 1), "seed {seed}: switch at {lp:?} not on straight track");
                    }
                }
            }
            // B188 stage 4: the second track is several passing loops (and the
            // station loop), each laid as its own run, so `rail.twin` is a list
            // of pieces. Each piece must be unbroken along the line, and no
            // twin tile may stand on its own.
            let mut s = s;
            s.refresh_layout();
            let at = &s.rail.layout.twin_at;
            for j in 0..at.len().saturating_sub(1) {
                if let (Some(a), Some(b)) = (at[j], at[j + 1]) {
                    assert_eq!((a.0 - b.0).abs() + (a.1 - b.1).abs(), 1, "seed {seed}: gap in twin at line {j}: {a:?} -> {b:?}");
                }
            }
            let twin: std::collections::HashSet<_> = s.rail.twin.iter().copied().collect();
            for &t in &s.rail.twin {
                let alone = ![(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|d| twin.contains(&(t.0 + d.0, t.1 + d.1)));
                assert!(!alone, "seed {seed}: a lone twin tile at {t:?}");
            }
            let line = &s.rail.line;
            let ends: Vec<_> = s
                .rail
                .layout
                .loops
                .iter()
                .flat_map(|&(a, b)| [a, b])
                .map(|i| (line[i], s.straight_at(line, line[i].0, line[i].1, 1)))
                .collect();
            println!("seed {seed}: loops {:?}, switch ends (tile, straight) {ends:?}", s.rail.layout.loops);
        }
        assert!(seen >= 4, "only {seen} cities had a line");
    }

    /// B244: a bridge is part of the line. Seed 5's line crosses its river; the
    /// clean-up that lifts track from the ending's ground used to lift every
    /// bridge tile too, hours after the line was laid, and the line fell apart
    /// (34 tiles gone, the train posed off its platform, no rider boarded).
    #[test]
    fn a_bridge_stays_in_the_line() {
        let s = city(5, 10.0);
        let line = &s.rail.line;
        assert!(line.len() >= 12, "seed 5 has no line");
        // B248: T101 lays a bridge deck (Kind::Bridge) where the line crosses
        // the water, so a crossing tile is water or a deck.
        let wet = line.iter().filter(|&&(x, y)| s.map.at(x, y).is_water() || s.map.at(x, y).kind == map::Kind::Bridge).count();
        assert!(wet > 0, "seed 5's line no longer crosses water; pick a seed with a rail bridge");
        for w in line.windows(2) {
            assert_eq!((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs(), 1, "a gap in the line at {:?} -> {:?}", w[0], w[1]);
        }
    }

    /// B276 round 4: a save whose line crosses water without a deck (planned before the deck code) gets its deck back when it
    /// loads (`lay_rail_deck` runs then), so the rails never vanish over the river.
    #[test]
    fn a_bare_water_tile_under_the_line_gets_its_deck() {
        let mut s = city(5, 10.0);
        let wet: Vec<(i32, i32)> = s.rail.line.iter().copied().filter(|&(x, y)| s.map.at(x, y).kind == map::Kind::Bridge).collect();
        assert!(!wet.is_empty(), "seed 5's line no longer crosses water");
        // Take the deck away, as an old save had it.
        for &(x, y) in &wet {
            s.map.with_tile_mut(x, y, |t| {
                t.kind = map::Kind::Water;
                t.aux &= !map::AUX_BRIDGE;
            });
        }
        assert!(s.rail.line.iter().any(|&(x, y)| s.map.at(x, y).is_water()));
        s.lay_rail_deck();
        assert!(s.rail.line.iter().all(|&(x, y)| !s.map.at(x, y).is_water()), "a line tile is still bare water");
        for &(x, y) in &wet {
            assert_eq!(s.map.at(x, y).kind, map::Kind::Bridge);
        }
        assert_eq!(s.lay_rail_deck(), 0, "idempotent");
    }

    /// An old save has tight bends: the crews close the line, wait for the
    /// train, work, and open it with a wider bend, one bend at a time, never
    /// over a building.
    #[test]
    fn crews_rebuild_old_bends() {
        use crate::Pace;
        let mut done = 0;
        for seed in [3u64, 7, 9, 11, 13] {
            let vp = map::world_for_viewport(1920, 1080);
            let focus = map::screen_to_tile(&vp, 960.0, 540.0);
            let mut s = crate::Sim::with_focus(seed, Pace::Month, vp.w, vp.h, focus);
            s.rail.skip_widen = true;
            s.set_viewport(vp.origin.0, vp.origin.1, 1920, 1080);
            s.run_to(8.0 * 86400.0);
            s.plan_rail();
            s.run_to(20.0 * 86400.0);
            s.plan_rail();
            s.rail.skip_widen = false;
            let before = s.rail.line.clone();
            let tight_before = railcurve::tight_spans(&before).len();
            if before.len() < 20 || tight_before == 0 || s.rail.station.is_none() {
                continue;
            }
            let lots_before = s.lots.len();
            s.rail.bends_next = 0.0;
            // A train on the line when the crews come.
            let mut closed_seen = false;
            let mut building_seen = false;
            let mut changes = 0;
            let mut last = s.rail.line.clone();
            let mut spawned_while_closed = false;
            for _ in 0..4000 {
                s.transport_step(5.0);
                if s.line_closed() {
                    closed_seen = true;
                    if s.rail.movers.iter().any(|m| m.kind == crate::rail::MoverKind::Train && m.travelled < 0.5) && s.rail.bend_works.as_ref().is_some_and(|w| w.building.is_some()) {
                        spawned_while_closed = true;
                    }
                    if s.bend_site().is_some_and(|(_, _, b)| b) {
                        building_seen = true;
                    }
                }
                if s.rail.line != last {
                    changes += 1;
                    last = s.rail.line.clone();
                    for w in last.windows(2) {
                        assert_eq!((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs(), 1, "seed {seed}: gap after the works");
                    }
                    let set: std::collections::HashSet<_> = last.iter().collect();
                    assert_eq!(set.len(), last.len(), "seed {seed}: the line crosses itself");
                }
                s.rail.bends_next = s.rail.bends_next.min(s.rail.clock + 10.0);
            }
            let tight_after = railcurve::tight_spans(&s.rail.line).len();
            println!("seed {seed}: tight {tight_before} -> {tight_after}, {changes} works, lots {lots_before} -> {}", s.lots.len());
            assert!(closed_seen && building_seen, "seed {seed}: the line never closed");
            assert!(!spawned_while_closed, "seed {seed}: a train ran on a closed line");
            if changes > 0 {
                assert!(tight_after < tight_before, "seed {seed}: the works did not help");
                assert_eq!(s.lots.len(), lots_before, "seed {seed}: works demolished buildings");
                assert!(s.rail.station.is_some_and(|st| s.rail.line.contains(&st)), "the station left the line");
                done += 1;
            }
        }
        assert!(done >= 1, "no city had a bend the crews could widen");
    }
}
