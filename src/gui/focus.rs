//! Spatial focus navigation, one cursor per controller: a wrapping list,
//! and moves by direction between items laid out anywhere.

use crate::gui::draw::Rect;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusList {
    pub index: usize,
    pub len: usize,
}

impl FocusList {
    pub fn new(len: usize) -> FocusList {
        FocusList { index: 0, len }
    }

    /// Moves by `step` items (negative is up), wrapping at the ends.
    pub fn step(&mut self, step: isize) {
        if self.len > 0 {
            self.index = (self.index as isize + step).rem_euclid(self.len as isize) as usize;
        }
    }

    pub fn set(&mut self, index: usize) {
        if index < self.len {
            self.index = index;
        }
    }
}

/// The item to move to from `from` in direction `dir` (like `[0, 1]` for
/// down), judged by where items sit. Only items in `from`'s beam count:
/// those overlapping it across the direction of travel, so right from a
/// full-width button finds nothing rather than something below. The nearest
/// one ahead wins; with nothing ahead it wraps to the farthest behind.
pub fn spatial_step(items: &[Rect], from: usize, dir: [f32; 2]) -> Option<usize> {
    let center = |r: &Rect| [r.x + r.w / 2.0, r.y + r.h / 2.0];
    // Extent across the direction of travel.
    let across = [dir[1], -dir[0]];
    let span = |r: &Rect| {
        let ends = [r.x * across[0], (r.x + r.w) * across[0]];
        let (x0, x1) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
        let ends = [r.y * across[1], (r.y + r.h) * across[1]];
        let (y0, y1) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
        (x0 + y0, x1 + y1)
    };
    let source = items.get(from)?;
    let origin = center(source);
    let beam = span(source);
    let candidates = || {
        (0..items.len())
            .filter(move |&i| i != from)
            .filter_map(move |i| {
                let (lo, hi) = span(&items[i]);
                if hi <= beam.0 || lo >= beam.1 {
                    return None;
                }
                let c = center(&items[i]);
                let d = [c[0] - origin[0], c[1] - origin[1]];
                let along = d[0] * dir[0] + d[1] * dir[1];
                let off = (d[0] * across[0] + d[1] * across[1]).abs();
                Some((i, along, off))
            })
    };
    let best = |ahead: bool| {
        candidates()
            .filter(|&(_, along, _)| if ahead { along > 1.0 } else { along < -1.0 })
            .min_by(|a, b| (a.1 + 0.5 * a.2).total_cmp(&(b.1 + 0.5 * b.2)))
            .map(|(i, _, _)| i)
    };
    best(true).or_else(|| best(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three wide buttons stacked, then two half-width ones side by side.
    fn menu() -> Vec<Rect> {
        vec![
            Rect::new(0.0, 0.0, 560.0, 116.0),
            Rect::new(0.0, 130.0, 560.0, 116.0),
            Rect::new(0.0, 260.0, 560.0, 116.0),
            Rect::new(0.0, 400.0, 270.0, 64.0),
            Rect::new(290.0, 400.0, 270.0, 64.0),
        ]
    }

    #[test]
    fn spatial_moves_follow_the_layout() {
        let m = menu();
        let (up, down, left, right) = ([0.0, -1.0], [0.0, 1.0], [-1.0, 0.0], [1.0, 0.0]);
        assert_eq!(spatial_step(&m, 0, down), Some(1));
        assert_eq!(spatial_step(&m, 2, down), Some(3));
        assert_eq!(spatial_step(&m, 3, right), Some(4));
        assert_eq!(spatial_step(&m, 4, left), Some(3));
        assert_eq!(spatial_step(&m, 4, up), Some(2));
        // Wrapping: down from the bottom row goes to the top; up from the
        // top goes to the bottom row.
        assert_eq!(spatial_step(&m, 3, down), Some(0));
        assert_eq!(spatial_step(&m, 0, up).map(|i| i >= 3), Some(true));
        // Sideways with nothing there wraps within the row.
        assert_eq!(spatial_step(&m, 4, right), Some(3));
        assert_eq!(spatial_step(&m, 1, right), None);
    }

    #[test]
    fn steps_wrap_both_ways() {
        let mut f = FocusList::new(3);
        f.step(-1);
        assert_eq!(f.index, 2);
        f.step(2);
        assert_eq!(f.index, 1);
        f.set(9);
        assert_eq!(f.index, 1);
    }
}
