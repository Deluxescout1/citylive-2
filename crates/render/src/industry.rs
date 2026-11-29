//! B165: which works carry a chimney. One place, so the building art (buildkit)
//! and the smoke (the sim's civic look) agree: a works that has no stack has no
//! plume, and a short vent stack smokes lower than a tall one.

/// The chimney of the works on the lot with this seed at `(x, y)`:
/// 0 none (most of them: roof vents and sheds), 1 a short stack, 2 a tall one.
pub fn works_stack(seed: u32, x: i32, y: i32) -> u8 {
    let mut h = seed ^ (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    match h % 100 {
        0..=54 => 0,
        55..=84 => 1,
        _ => 2,
    }
}

/// A stack's height above its roof, in 1x art pixels (`worldscale::vy` scales it).
pub fn stack_height(code: u8) -> i32 {
    match code {
        1 => 12,
        2 => 30,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_are_varied_and_tall_ones_rare() {
        let (mut n0, mut n1, mut n2) = (0, 0, 0);
        for i in 0..3000u32 {
            match works_stack(i.wrapping_mul(0x9E37_79B1), (i % 97) as i32, (i / 97) as i32) {
                0 => n0 += 1,
                1 => n1 += 1,
                _ => n2 += 1,
            }
        }
        assert!((1300..=1900).contains(&n0), "no stack: {n0}");
        assert!((600..=1100).contains(&n1), "short: {n1}");
        assert!((200..=500).contains(&n2), "tall: {n2}");
        assert!(stack_height(2) > 2 * stack_height(1) - 1 && stack_height(0) == 0);
    }
}
