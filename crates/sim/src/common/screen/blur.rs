use crate::common::shape::Size;

const PASSES: usize = 3;
const REACH_MAX: usize = 90;

const BLOCK: usize = 16;
const SHIFT: u32 = 23;

pub fn blur(values: &mut [u8], (width, height): Size, spread: f64) {
    assert!(values.len() == width * height);
    assert!(spread >= 0.0);

    let reach = reach(spread);

    if reach == 0 {
        return;
    }

    let mut other = vec![0; values.len()];

    blur_down(values, &mut other, width, reach);
    turn_over(&other, values, width);
    blur_down(values, &mut other, height, reach);
    turn_over(&other, values, height);
}

fn reach(spread: f64) -> usize {
    let box_width = (12.0 * spread * spread / PASSES as f64 + 1.0).sqrt();

    (((box_width - 1.0) / 2.0).round() as usize).min(REACH_MAX)
}

fn blur_down(values: &mut [u8], other: &mut [u8], width: usize, reach: usize) {
    let mut sums = vec![0; width];

    average_down(values, other, &mut sums, reach);
    average_down(other, values, &mut sums, reach);
    average_down(values, other, &mut sums, reach);
}

fn average_down(source: &[u8], target: &mut [u8], sums: &mut [u16], reach: usize) {
    let width = sums.len();
    let rows = source.chunks_exact(width);
    let count = 2 * reach as u32 + 1;
    let share = (1_u32 << SHIFT).div_ceil(count);

    sums.fill(count as u16 / 2);

    for row in rows.clone().take(reach) {
        add(sums, row);
    }

    let mut entering = rows.clone().skip(reach);
    let mut leaving = rows;

    for (at, target) in target.chunks_exact_mut(width).enumerate() {
        if let Some(row) = entering.next() {
            add(sums, row);
        }

        for (target, sum) in target.iter_mut().zip(&*sums) {
            *target = ((u32::from(*sum) * share) >> SHIFT) as u8;
        }

        if at >= reach
            && let Some(row) = leaving.next()
        {
            for (sum, value) in sums.iter_mut().zip(row) {
                *sum -= u16::from(*value);
            }
        }
    }
}

fn add(sums: &mut [u16], row: &[u8]) {
    for (sum, value) in sums.iter_mut().zip(row) {
        *sum += u16::from(*value);
    }
}

fn turn_over(source: &[u8], target: &mut [u8], width: usize) {
    let height = source.len() / width;

    for top in (0..height).step_by(BLOCK) {
        let bottom = (top + BLOCK).min(height);

        for left in (0..width).step_by(BLOCK) {
            let right = (left + BLOCK).min(width);

            for y in top..bottom {
                let row = &source[y * width + left..y * width + right];

                for (x, value) in row.iter().enumerate() {
                    target[(left + x) * height + y] = *value;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dot_spreads_evenly_and_keeps_its_weight() {
        let mut values = vec![0; 31 * 31];
        values[15 * 31 + 15] = 255;

        for y in 13..18 {
            values[y * 31 + 13..y * 31 + 18].fill(255);
        }

        blur(&mut values, (31, 31), 2.0);

        let at = |x: usize, y: usize| values[y * 31 + x];
        let sum: u32 = values.iter().map(|value| u32::from(*value)).sum();

        assert_eq!(at(10, 15), at(20, 15));
        assert_eq!(at(15, 10), at(15, 20));
        assert!(at(10, 15).abs_diff(at(15, 10)) <= 1);
        assert!(at(15, 15) > at(12, 15));
        assert!((6000..6800).contains(&sum), "{sum}");
    }

    #[test]
    fn no_spread_changes_nothing() {
        let mut values = vec![0, 9, 0, 7];
        blur(&mut values, (2, 2), 0.0);

        assert_eq!(values, [0, 9, 0, 7]);
    }

    #[test]
    fn an_even_area_stays_even() {
        for reach in [1, 17, REACH_MAX] {
            let source = vec![255; 3 * 400];
            let mut target = vec![0; source.len()];

            average_down(&source, &mut target, &mut [0; 3], reach);
            assert!(
                target[3 * reach..3 * (400 - reach)]
                    .iter()
                    .all(|value| *value == 255)
            );
        }
    }

    #[test]
    fn turning_over_twice_changes_nothing() {
        let source: Vec<u8> = (0..37 * 21).map(|index| (index % 251) as u8).collect();
        let (mut turned, mut back) = (vec![0; source.len()], vec![0; source.len()]);

        turn_over(&source, &mut turned, 37);
        turn_over(&turned, &mut back, 21);

        assert_eq!(turned[1], source[37]);
        assert_eq!(back, source);
    }
}
