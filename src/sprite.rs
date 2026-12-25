//! A pet of the user's own at the size a view has room for.

use std::time::Duration;

use crate::pet::{Mood, Pet, Play};

/// Red, green, blue and alpha of each pixel, row by row from the top.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u8; 4]>,
}

pub struct Sprite {
    pet: Pet,
    play: Play,
    /// The size of what is in `scaled`.
    size: (usize, usize),
    /// Each picture of the pet once it was shown at this size.
    scaled: Vec<Option<Picture>>,
}

impl Sprite {
    pub fn new(pet: Pet) -> Self {
        Self {
            play: Play::default(),
            size: (0, 0),
            scaled: Vec::new(),
            pet,
        }
    }

    /// The picture to show now, as large as fits into `room`.
    pub fn picture(&mut self, mood: Mood, now: Duration, room: (usize, usize)) -> &Picture {
        let size = fit((self.pet.width, self.pet.height), room);
        if size != self.size || self.scaled.is_empty() {
            self.size = size;
            self.scaled = self.pet.pictures.iter().map(|_| None).collect();
        }
        let id = self.play.picture(&self.pet, mood, now);
        self.scaled[id].get_or_insert_with(|| {
            scale(
                &self.pet.pictures[id],
                (self.pet.width, self.pet.height),
                size,
            )
        })
    }
}

/// The largest size in `room` with the same shape. It grows only by whole factors, which keeps the pixels
/// of pixel art square and equal.
fn fit((width, height): (usize, usize), room: (usize, usize)) -> (usize, usize) {
    if room.0 == 0 || room.1 == 0 {
        return (0, 0);
    }
    let factor = (room.0 / width).min(room.1 / height);
    if factor > 0 {
        return (width * factor, height * factor);
    }
    // The tighter side fills the room, the other one is rounded.
    let shrink =
        |side: usize, tight: usize, room: usize| ((side * room + tight / 2) / tight).clamp(1, side);
    if room.0 * height < room.1 * width {
        (room.0, shrink(height, width, room.0))
    } else {
        (shrink(width, height, room.1), room.1)
    }
}

/// Every new pixel is the average of the area it covers. Colors count by their alpha, so nothing of what
/// is hidden under transparent pixels bleeds into the edges.
fn scale(pixels: &[u8], from: (usize, usize), to: (usize, usize)) -> Picture {
    let source = pixels.as_chunks::<4>().0;
    let columns = shares(from.0, to.0);
    let rows = shares(from.1, to.1);
    let average = |row: &[(usize, f32)], column: &[(usize, f32)]| {
        let (mut sum, mut alphas, mut area) = ([0.0; 3], 0.0, 0.0);
        for &(y, tall) in row {
            for &(x, wide) in column {
                let [r, g, b, a] = source[y * from.0 + x].map(f32::from);
                let share = tall * wide;
                area += share;
                alphas += a * share;
                for (sum, value) in sum.iter_mut().zip([r, g, b]) {
                    *sum += value * a * share;
                }
            }
        }
        if alphas == 0.0 {
            return [0; 4];
        }
        let [r, g, b] = sum.map(|sum| (sum / alphas).round() as u8);
        [r, g, b, (alphas / area).round() as u8]
    };
    let pixels = rows
        .iter()
        .flat_map(|row| columns.iter().map(|column| average(row, column)))
        .collect();
    Picture {
        width: to.0,
        height: to.1,
        pixels,
    }
}

/// For each new pixel along one side, the old ones it covers and how much of each.
fn shares(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
    // In steps of 1/to of an old pixel, everything is a whole number.
    let share = |new: usize| {
        let (start, end) = (new * from, (new + 1) * from);
        (start / to..end.div_ceil(to))
            .map(|old| (old, (end.min((old + 1) * to) - start.max(old * to)) as f32))
            .collect()
    };
    (0..to).map(share).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shape_stays_and_growth_is_by_whole_factors() {
        for (size, room, expected) in [
            // A tall and a wide one in a strip.
            ((150, 180), (24, 16), (13, 16)),
            ((192, 60), (24, 16), (24, 8)),
            ((192, 208), (24, 26), (24, 26)),
            // Small ones grow only by whole factors.
            ((10, 12), (24, 26), (20, 24)),
            ((9, 14), (24, 16), (9, 14)),
            ((24, 16), (24, 16), (24, 16)),
            // Nothing disappears, however thin.
            ((2, 208), (24, 16), (1, 16)),
            ((60, 80), (1, 2), (1, 1)),
            ((60, 80), (0, 16), (0, 0)),
            ((60, 80), (24, 0), (0, 0)),
        ] {
            assert_eq!(fit(size, room), expected, "{size:?} in {room:?}");
        }
    }

    #[test]
    fn shrinking_averages_and_growing_repeats() {
        let row = [
            [200, 0, 0, 255],
            [100, 0, 0, 255],
            [80, 90, 100, 255],
            [255, 255, 255, 0],
        ];
        // The color under the transparent pixel does not count, its transparency does.
        let half = scale(row.as_flattened(), (4, 1), (2, 1));
        assert_eq!(half.pixels, [[150, 0, 0, 255], [80, 90, 100, 128]]);
        // A pixel over an edge takes its share of both sides.
        let third = scale(row[..3].as_flattened(), (3, 1), (2, 1));
        assert_eq!(third.pixels[0], [167, 0, 0, 255]);
        let double = scale(row[..2].as_flattened(), (2, 1), (4, 2));
        let [a, b] = [row[0], row[1]];
        assert_eq!(double.pixels, [a, a, b, b, a, a, b, b]);
    }
}
