//! The "z"s that rise from a Buddy that naps, drawn in pixels like everything else.

use crate::pet::VISIBLE;

/// How long each step of their way up lasts, in milliseconds.
pub const STEP: u64 = 1500;
/// In the first two steps both stand there, which is also what a still picture shows. In the last one, a new
/// small one is alone.
pub const STEPS: usize = 3;
/// How opaque a pixel of a pet is to count as filled, unless most of the pet is fainter.
const SOLID: u8 = 128;

/// How many pixels of a letter all of them may move away from the head to find room. Farther than that, one
/// at the head looks better.
const NEAR: i32 = 3;

/// One "z". `out` and `up` tell how far it starts from the corner at which they all begin.
struct Letter {
    rows: &'static [&'static str],
    out: i32,
    up: i32,
}

const LETTERS: [Letter; 2] = [
    Letter {
        rows: &["ZZZZ", "..Z.", ".Z..", "ZZZZ"],
        out: 0,
        up: 0,
    },
    Letter {
        rows: &["ZZZZZ", "...Z.", "..Z..", ".Z...", "ZZZZZ"],
        out: 2,
        // Without a row between them, the two look like one mark.
        up: 5,
    },
];

impl Letter {
    fn size(&self) -> i32 {
        self.rows.len() as i32
    }

    /// The columns and rows it ever covers, seen from the corner.
    fn reach(&self) -> (i32, i32) {
        (self.out + self.size(), self.up + self.size())
    }
}

/// Where the "z"s are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The pixel of the corner from which they rise, up and to one side.
    pub x: i32,
    pub y: i32,
    pub is_left: bool,
    /// Pixels to a pixel of a letter.
    pub scale: i32,
    /// How many of them there is room for, the small one first.
    pub letters: usize,
}

/// The pixels they may take, without the right and the lower end.
#[derive(Clone, Copy)]
pub struct Room {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Place {
    /// With as many letters as fit below `top`.
    pub fn below(self, top: i32) -> Self {
        let fits = |letter: &&Letter| self.y + 1 - letter.reach().1 * self.scale >= top;
        Self {
            letters: LETTERS.iter().take_while(fits).count(),
            ..self
        }
    }

    pub fn is_drawn(self, x: i32, y: i32, step: usize) -> bool {
        let out = if self.is_left { self.x - x } else { x - self.x };
        let out = out.div_euclid(self.scale);
        let up = (self.y - y).div_euclid(self.scale);
        let letters = if step % STEPS == STEPS - 1 {
            1
        } else {
            LETTERS.len()
        };
        LETTERS
            .iter()
            .take(letters.min(self.letters))
            .any(|letter| {
                let size = letter.size();
                let (out, up) = (out - letter.out, up - letter.up);
                if !(0..size).contains(&out) || !(0..size).contains(&up) {
                    return false;
                }
                // A letter is never mirrored, only its place.
                let column = if self.is_left { size - 1 - out } else { out };
                letter.rows[(size - 1 - up) as usize].as_bytes()[column as usize] == b'Z'
            })
    }

    /// What a letter ever covers: left, top, and the ends to the right and below.
    fn cover(self, letter: &Letter) -> [i32; 4] {
        let (wide, high) = letter.reach();
        let (near, far) = (letter.out * self.scale, wide * self.scale);
        let (left, right) = if self.is_left {
            (self.x + 1 - far, self.x + 1 - near)
        } else {
            (self.x + near, self.x + far)
        };
        let bottom = self.y + 1 - letter.up * self.scale;
        [left, self.y + 1 - high * self.scale, right, bottom]
    }
}

/// Counts of pixels in any rectangle.
struct Counts {
    width: i32,
    height: i32,
    sums: Vec<i32>,
}

impl Counts {
    fn new((width, height): (i32, i32), holds: impl Fn(i32, i32) -> bool) -> Self {
        let line = width as usize + 1;
        let mut sums = vec![0; line * (height as usize + 1)];
        for y in 0..height {
            let mut row = 0;
            for x in 0..width {
                row += i32::from(holds(x, y));
                let at = (y as usize + 1) * line + x as usize + 1;
                sums[at] = sums[at - line] + row;
            }
        }
        Self {
            width,
            height,
            sums,
        }
    }

    /// Outside of the picture there are none.
    fn within(&self, [left, top, right, bottom]: [i32; 4]) -> i32 {
        let sum = |x: i32, y: i32| {
            let (x, y) = (x.clamp(0, self.width), y.clamp(0, self.height));
            self.sums[y as usize * (self.width as usize + 1) + x as usize]
        };
        sum(right, bottom) - sum(left, bottom) - sum(right, top) + sum(left, top)
    }
}

/// The head of a pet, as the filled pixels found for it.
struct Head {
    pixels: Vec<(i32, i32)>,
    /// All filled pixels of the pet: without feelers and other thin parts.
    filled: Counts,
    /// The height of the filled pet.
    height: i32,
}

/// The head is the connected area in the upper third of the filled pet that is nearest to its middle.
/// Raised wings lie to its sides, and specks are not looked at.
fn head(opaque: &Counts) -> Option<Head> {
    let (width, height) = (opaque.width, opaque.height);
    let size = (width.min(height) / 12).max(2);
    let square = |x: i32, y: i32| [x, y, x + size, y + size];
    let starts = Counts::new((width, height), |x, y| {
        opaque.within(square(x, y)) == size * size
    });
    let is_filled = |x: i32, y: i32| starts.within([x + 1 - size, y + 1 - size, x + 1, y + 1]) > 0;
    let mut filled = Counts::new((width, height), is_filled);
    if filled.within([0, 0, width, height]) == 0 {
        filled = Counts::new((width, height), |x, y| {
            opaque.within([x, y, x + 1, y + 1]) > 0
        });
    }
    let holds = |x: i32, y: i32| filled.within([x, y, x + 1, y + 1]) > 0;
    let in_row = |y: &i32| filled.within([0, *y, width, y + 1]) > 0;
    let top = (0..height).find(in_row)?;
    let bottom = (0..height).rfind(in_row)? + 1;
    let end = top + ((bottom - top) / 3).max(1);
    let columns = (0..width).filter(|&x| filled.within([x, 0, x + 1, height]) > 0);
    let (first, last) = (columns.clone().min()?, columns.max()?);

    let mut seen = vec![false; (width * height) as usize];
    let mut areas = Vec::new();
    for (x, y) in (top..end).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let mut area = Vec::new();
        let mut open = vec![(x, y)];
        while let Some((x, y)) = open.pop() {
            let is_inside = (0..width).contains(&x) && (top..end).contains(&y);
            if !is_inside || !holds(x, y) || seen[(y * width + x) as usize] {
                continue;
            }
            seen[(y * width + x) as usize] = true;
            area.push((x, y));
            open.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]);
        }
        if !area.is_empty() {
            areas.push(area);
        }
    }
    let largest = areas.iter().map(Vec::len).max()?;
    let from_middle = |area: &Vec<(i32, i32)>| {
        let sum: i32 = area.iter().map(|p| p.0).sum();
        (2 * sum / area.len() as i32 - first - last).abs()
    };
    let pixels = areas
        .into_iter()
        .filter(|area| area.len() * 4 >= largest)
        .min_by_key(from_middle)?;
    Some(Head {
        pixels,
        filled,
        height: bottom - top,
    })
}

/// Finds the place at the head of a pet, given the alpha of its pixels row by row. Everything is counted from
/// the upper left corner of that picture, also `room`, which may be larger.
pub fn beside_head(
    alpha: &[u8],
    (width, height): (usize, usize),
    scale: usize,
    room: Room,
) -> Option<Place> {
    let scale = scale.max(1) as i32;
    // A translucent pet has a head as well. What the loader accepts can get still fainter when it is scaled.
    let count = |least: u8| alpha.iter().filter(|&&a| a >= least).count();
    let least = if count(SOLID) * 4 > count(VISIBLE) {
        SOLID
    } else if count(VISIBLE) > 0 {
        VISIBLE
    } else {
        1
    };
    let opaque = Counts::new((width as i32, height as i32), |x, y| {
        alpha[y as usize * width + x as usize] >= least
    });
    let head = head(&opaque)?;
    // Both sides of the head, each at the point that is farthest up and out. Height counts double, so that
    // it is not the end of a wing. What is up and out from there is free of the head.
    let sides = [false, true].map(|is_left| {
        let outward = |x: i32| if is_left { -x } else { x };
        let corner = head.pixels.iter().max_by_key(|p| outward(p.0) - 2 * p.1);
        let &(x, y) = corner.expect("a head has pixels");
        Place {
            x: x + outward(1),
            y,
            is_left,
            scale,
            letters: LETTERS.len(),
        }
    });
    let fits = |[left, top, right, bottom]: [i32; 4]| {
        left >= room.left && top >= room.top && right <= room.right && bottom <= room.bottom
    };
    // Where the picture ends above the head, they move down beside it, and out as far as that needs.
    let mut best = None;
    for letters in [LETTERS.len(), 1] {
        for side in sides {
            for down in 0..=head.height / 3 / scale {
                for out in 0..=opaque.width / 3 / scale {
                    if letters > 1 && down + out > NEAR {
                        continue;
                    }
                    let shift = if side.is_left { -out } else { out };
                    let place = Place {
                        x: side.x + shift * scale,
                        y: side.y + down * scale,
                        letters,
                        ..side
                    };
                    let covers = || LETTERS[..letters].iter().map(|l| place.cover(l));
                    if !covers().all(|cover| fits(cover) && head.filled.within(cover) == 0) {
                        continue;
                    }
                    let thin: i32 = covers().map(|cover| opaque.within(cover)).sum();
                    let free = if side.is_left {
                        place.x - room.left
                    } else {
                        room.right - 1 - place.x
                    };
                    let cost = (down + out, thin, -free);
                    if best.is_none_or(|(least, _)| cost < least) {
                        best = Some((cost, place));
                    }
                }
            }
        }
        if let Some((_, place)) = best {
            return Some(place);
        }
    }
    // The pet fills its picture. Then the small one covers a bit of it, as little as possible.
    let cramped = sides.map(|side| {
        let (wide, high) = LETTERS[0].reach();
        let (first, last) = if side.is_left {
            (room.left + wide * scale - 1, room.right - 1)
        } else {
            (room.left, room.right - wide * scale)
        };
        let place = Place {
            x: side.x.min(last).max(first),
            y: side.y.max(room.top + high * scale - 1),
            letters: 1,
            ..side
        };
        (head.filled.within(place.cover(&LETTERS[0])), place)
    });
    cramped.into_iter().min_by_key(|c| c.0).map(|c| c.1)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn every_letter_has_a_diagonal_and_the_next_one_is_larger_and_farther() {
        for letter in &LETTERS {
            let size = letter.rows.len();
            assert!(size >= 4);
            for (y, row) in letter.rows.iter().enumerate() {
                let expected: String = (0..size)
                    .map(|x| {
                        let is_bar = y == 0 || y == size - 1;
                        if is_bar || x == size - 1 - y {
                            'Z'
                        } else {
                            '.'
                        }
                    })
                    .collect();
                assert_eq!(*row, expected);
                let mirrored: String = row.chars().rev().collect();
                assert!(y == 0 || y == size - 1 || size - 1 == 2 * y || *row != mirrored);
            }
        }
        let [small, big] = &LETTERS;
        assert!(big.size() > small.size() && big.out > small.out);
        assert!(big.up > small.up + small.size());
    }

    #[test]
    fn letters_on_the_left_are_not_mirrored() {
        for is_left in [false, true] {
            let place = Place {
                x: 20,
                y: 20,
                is_left,
                scale: 1,
                letters: 1,
            };
            let left = if is_left { 17 } else { 20 };
            for (y, row) in LETTERS[0].rows.iter().enumerate() {
                let drawn: String = (left..left + 4)
                    .map(|x| {
                        if place.is_drawn(x, 17 + y as i32, 0) {
                            'Z'
                        } else {
                            '.'
                        }
                    })
                    .collect();
                assert_eq!(drawn, *row);
            }
        }
    }

    /// The parts of a made-up dragon, as left, top, right and bottom in 192 by 208 pixels: its head, a body,
    /// wings that rise a little less than the head, and two long feelers.
    pub const HEAD: [usize; 4] = [76, 70, 116, 110];
    const PARTS: [[usize; 4]; 7] = [
        HEAD,
        [70, 110, 122, 190],
        [8, 84, 60, 130],
        [132, 84, 184, 130],
        [60, 120, 132, 130],
        [82, 10, 86, 70],
        [106, 10, 110, 70],
    ];

    pub fn dragon() -> Vec<[u8; 4]> {
        let is_drawn = |x, y| {
            let holds = |p: &[usize; 4]| (p[0]..p[2]).contains(&x) && (p[1]..p[3]).contains(&y);
            PARTS.iter().any(holds)
        };
        (0..192 * 208)
            .map(|i| {
                if is_drawn(i % 192, i / 192) {
                    [255, 0, 200, 255]
                } else {
                    [0; 4]
                }
            })
            .collect()
    }

    fn place(alpha: &[u8], size: (usize, usize), scale: usize) -> Place {
        let room = Room {
            left: 0,
            top: 0,
            right: size.0 as i32,
            bottom: size.1 as i32,
        };
        beside_head(alpha, size, scale, room).unwrap()
    }

    #[test]
    fn they_start_at_the_head_and_not_at_a_wing_or_a_feeler() {
        let alpha: Vec<u8> = dragon().iter().map(|p| p[3]).collect();
        let place = place(&alpha, (192, 208), 7);
        assert_eq!(place.letters, 2);
        let [left, top, right, _] = HEAD.map(|v| v as i32);
        let corner = if place.is_left { left - 1 } else { right };
        assert_eq!((place.x, place.y), (corner, top));
    }

    #[test]
    fn a_faint_pet_has_its_head_at_the_same_place() {
        let alpha: Vec<u8> = dragon().iter().map(|p| p[3]).collect();
        let solid = place(&alpha, (192, 208), 7);
        for faint in [127, VISIBLE, 1] {
            let mut alpha: Vec<u8> = alpha.iter().map(|&a| a.min(faint)).collect();
            assert_eq!(place(&alpha, (192, 208), 7), solid, "alpha {faint}");
            // A few solid pixels, such as eyes, are not the head.
            for x in 85..89 {
                alpha[90 * 192 + x] = 255;
            }
            if faint >= VISIBLE {
                assert_eq!(place(&alpha, (192, 208), 7), solid, "eyes in {faint}");
            }
        }
    }

    #[test]
    fn a_pet_that_fills_its_picture_gets_a_letter_in_a_corner_and_an_empty_one_none() {
        let filled = place(&[255; 60 * 80], (60, 80), 2);
        assert_eq!(filled.letters, 1);
        let [left, top, right, bottom] = filled.cover(&LETTERS[0]);
        assert!(left >= 0 && top == 0 && right <= 60 && bottom <= 80);
        let room = Room {
            left: 0,
            top: 0,
            right: 60,
            bottom: 80,
        };
        assert_eq!(beside_head(&[0; 60 * 80], (60, 80), 2, room), None);
        assert_eq!(beside_head(&[], (0, 0), 1, room), None);
    }
}
