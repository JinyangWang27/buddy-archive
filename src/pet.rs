//! A pet of the user's own: a sprite sheet cut into pictures, and which one to show when.
//!
//! The sheet has the layout of Codex and ChatGPT pets, one row of frames for each action. The caller
//! supplies the files and the time.

use std::io::Cursor;
use std::ops::Range;
use std::time::Duration;

use image_webp::WebPDecoder;
use png::{ColorType, Decoder, Transformations};
use serde::Deserialize;

use crate::nap;

/// Size of a frame in the sheet, in pixels.
const FRAME: (usize, usize) = (192, 208);
const COLUMNS: usize = 8;
/// Sheets exist with 9, 11 and 17 rows.
const ROWS: Range<usize> = 9..18;

/// Longest files that are read, in bytes. The largest sheet takes 21 MB as plain pixels.
const LONGEST_MANIFEST: u64 = 64 * 1024;
const LONGEST_SHEET: u64 = 32 * 1024 * 1024;
const LONGEST_ID: usize = 64;

/// A pixel with less alpha counts as empty.
pub const VISIBLE: u8 = 16;
/// A frame with fewer visible pixels is empty. Image tools leave specks behind.
const SPECKS: usize = 64;

/// The "z"s over a napping pet. Between light and dark, because nobody knows what is behind them.
pub const NAP_COLOR: [u8; 3] = [146, 130, 214];
/// The height of a picture in pixels of the "z"s.
const NAP_SCALE: usize = 28;

/// What the pet is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mood {
    #[default]
    Idle,
    Waiting,
    Working,
    Review,
    Napping,
}

impl Mood {
    const ALL: [Self; 5] = [
        Self::Idle,
        Self::Waiting,
        Self::Working,
        Self::Review,
        Self::Napping,
    ];

    /// What needs the user comes first: a blocked session, then a result nobody has looked at. After a while
    /// without any news, that result does not keep the pet awake.
    pub fn new(is_waiting: bool, is_napping: bool, has_finished: bool, is_working: bool) -> Self {
        if is_waiting {
            Self::Waiting
        } else if is_napping {
            Self::Napping
        } else if has_finished {
            Self::Review
        } else if is_working {
            Self::Working
        } else {
            Self::Idle
        }
    }

    fn row(self) -> usize {
        match self {
            // The layout has no row for a nap.
            Self::Idle | Self::Napping => 0,
            Self::Waiting => 6,
            Self::Working => 7,
            Self::Review => 8,
        }
    }

    /// How long one frame stays, and how long the first one rests after each round, in milliseconds.
    fn pace(self) -> (u64, u64) {
        match self {
            Self::Idle => (250, 4000),
            Self::Waiting | Self::Working => (250, 0),
            Self::Review => (500, 0),
            Self::Napping => (nap::STEP, 0),
        }
    }
}

#[derive(Debug)]
pub struct Pet {
    /// Size of every picture, in pixels.
    pub width: usize,
    pub height: usize,
    /// Red, green, blue and alpha of each pixel, row by row from the top. No two are equal.
    pub pictures: Vec<Vec<u8>>,
    /// The pictures of each mood in the order of `Mood::ALL`, as positions in `pictures`.
    moods: [Vec<usize>; 5],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    spritesheet_path: String,
}

/// Reads a pet, or says in a few words why that is impossible.
///
/// `read` gets a file name inside the pet's folder and the most bytes to accept. The name of the sheet
/// comes from the pet, so `read` must keep it from leading elsewhere.
pub fn load(read: impl Fn(&str, u64) -> Result<Vec<u8>, String>) -> Result<Pet, String> {
    let manifest = read("pet.json", LONGEST_MANIFEST).map_err(|e| format!("pet.json {e}"))?;
    let manifest: Manifest = serde_json::from_slice(&manifest)
        .map_err(|_| "pet.json does not name a spritesheetPath")?;
    let sheet = read(&manifest.spritesheet_path, LONGEST_SHEET)
        .map_err(|e| format!("its sprite sheet {e}"))?;
    Ok(cut(&decode(&sheet)?)?)
}

/// An ID becomes the name of a folder, so it cannot be a path.
pub fn is_id(id: &str) -> bool {
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (1..=LONGEST_ID).contains(&id.len()) && id.bytes().all(is_plain)
}

impl Pet {
    /// Draws the "z"s into pictures of their own for a nap, for a reader that only shows pictures.
    pub fn add_naps(&mut self) {
        let still = self.pictures[self.moods[Mood::Napping as usize][0]].clone();
        let scale = (self.height / NAP_SCALE).max(1);
        let alpha: Vec<u8> = still.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let room = nap::Room {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        };
        let place = nap::beside_head(&alpha, (self.width, self.height), scale, room);
        // Without a place there are none, and it only holds still.
        let Some(place) = place else { return };
        let [red, green, blue] = NAP_COLOR;
        let first = self.pictures.len();
        let ids = (0..nap::STEPS).map(|step| {
            let mut picture = still.clone();
            for (i, pixel) in picture.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = ((i % self.width) as i32, (i / self.width) as i32);
                if place.is_drawn(x, y, step) {
                    *pixel = [red, green, blue, 255];
                }
            }
            // With a single letter, all steps look the same.
            let known = self.pictures[first..].iter().position(|p| *p == picture);
            known.map_or_else(
                || {
                    self.pictures.push(picture);
                    self.pictures.len() - 1
                },
                |id| first + id,
            )
        });
        self.moods[Mood::Napping as usize] = ids.collect();
    }

    /// The picture to show after a mood has lasted for some time, as its position in `pictures`.
    fn picture(&self, mood: Mood, elapsed: Duration) -> usize {
        let frames = &self.moods[mood as usize];
        let (step, rest) = mood.pace();
        let round = frames.len() as u64 * step + rest;
        let at = elapsed.as_millis() as u64 % round / step;
        frames.get(at as usize).copied().unwrap_or(frames[0])
    }
}

/// Plays a pet. Every mood starts with its first picture.
#[derive(Default)]
pub struct Play {
    mood: Mood,
    /// When the mood began.
    since: Duration,
}

impl Play {
    /// The picture to show now, as its position in `Pet::pictures`.
    pub fn picture(&mut self, pet: &Pet, mood: Mood, now: Duration) -> usize {
        if mood != self.mood {
            (self.mood, self.since) = (mood, now);
        }
        pet.picture(mood, now.saturating_sub(self.since))
    }
}

const NOT_A_SHEET: &str = "its sprite sheet is damaged, or neither PNG nor WebP";
const OPAQUE: &str = "its sprite sheet has no transparent background";

/// The pixels of a sheet, whose size is checked before anything is unpacked.
fn decode(file: &[u8]) -> Result<Vec<u8>, &'static str> {
    if file.starts_with(b"\x89PNG") {
        let mut decoder = Decoder::new(Cursor::new(file));
        decoder
            .set_transformations(Transformations::normalize_to_color8() | Transformations::ALPHA);
        let mut reader = decoder.read_info().map_err(|_| NOT_A_SHEET)?;
        let (width, height) = reader.info().size();
        check_size(width, height)?;
        let mut pixels = vec![0; reader.output_buffer_size().ok_or(NOT_A_SHEET)?];
        let info = reader.next_frame(&mut pixels).map_err(|_| NOT_A_SHEET)?;
        return match info.color_type {
            ColorType::Rgba => Ok(pixels),
            ColorType::GrayscaleAlpha => {
                let pairs = pixels.as_chunks::<2>().0;
                Ok(pairs.iter().flat_map(|&[l, a]| [l, l, l, a]).collect())
            }
            _ => Err(NOT_A_SHEET),
        };
    }
    let mut decoder = WebPDecoder::new(Cursor::new(file)).map_err(|_| NOT_A_SHEET)?;
    let (width, height) = decoder.dimensions();
    check_size(width, height)?;
    if decoder.is_animated() || decoder.is_lossy() {
        return Err("its sprite sheet is a lossy or animated WebP");
    }
    if !decoder.has_alpha() {
        return Err(OPAQUE);
    }
    let mut pixels = vec![0; decoder.output_buffer_size().ok_or(NOT_A_SHEET)?];
    decoder.read_image(&mut pixels).map_err(|_| NOT_A_SHEET)?;
    Ok(pixels)
}

fn check_size(width: u32, height: u32) -> Result<(), &'static str> {
    let (width, height) = (width as usize, height as usize);
    let is_sheet = width == COLUMNS * FRAME.0
        && height.is_multiple_of(FRAME.1)
        && ROWS.contains(&(height / FRAME.1));
    is_sheet
        .then_some(())
        .ok_or("its sprite sheet has the wrong size")
}

/// Cuts out the frames that are used. All lose the same empty margin, so the pet does not jump.
fn cut(sheet: &[u8]) -> Result<Pet, &'static str> {
    // A sheet without alpha is unpacked as opaque. Every frame would count as filled and show its
    // background.
    if sheet.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255) {
        return Err(OPAQUE);
    }
    let rows = Mood::ALL.map(|mood| filled(sheet, mood.row()));
    if rows[0] == 0 {
        return Err("its idle row is empty");
    }
    // A mood without frames of its own looks idle.
    let frames = Mood::ALL.map(|mood| match rows[mood as usize] {
        // It lies still. Who draws it adds the "z"s, at a size that suits the place.
        _ if mood == Mood::Napping => (mood.row(), 1),
        0 => (Mood::Idle.row(), rows[0]),
        count => (mood.row(), count),
    });
    let (mut left, mut right, mut top, mut bottom) = (FRAME.0, 0, FRAME.1, 0);
    for (row, count) in frames {
        for column in 0..count {
            for (x, y) in visible(sheet, row, column) {
                (left, right) = (left.min(x), right.max(x + 1));
                (top, bottom) = (top.min(y), bottom.max(y + 1));
            }
        }
    }
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    let moods = frames.map(|(row, count)| {
        let frame = |column| {
            let line = |y| {
                let start = offset(row, column, left, y);
                &sheet[start..start + (right - left) * 4]
            };
            let picture = (top..bottom).flat_map(line).copied().collect();
            let known = pictures.iter().position(|p| *p == picture);
            known.unwrap_or_else(|| {
                pictures.push(picture);
                pictures.len() - 1
            })
        };
        (0..count).map(frame).collect()
    });
    Ok(Pet {
        width: right - left,
        height: bottom - top,
        pictures,
        moods,
    })
}

/// Frames in a row before the first empty one. Some sheets keep a single pose behind the gap.
fn filled(sheet: &[u8], row: usize) -> usize {
    (0..COLUMNS)
        .take_while(|&column| visible(sheet, row, column).nth(SPECKS - 1).is_some())
        .count()
}

/// Where a frame has something to show.
fn visible(sheet: &[u8], row: usize, column: usize) -> impl Iterator<Item = (usize, usize)> {
    let places = (0..FRAME.1).flat_map(|y| (0..FRAME.0).map(move |x| (x, y)));
    places.filter(move |&(x, y)| sheet[offset(row, column, x, y) + 3] >= VISIBLE)
}

/// Where a pixel of a frame starts in the sheet.
fn offset(row: usize, column: usize, x: usize, y: usize) -> usize {
    ((row * FRAME.1 + y) * COLUMNS * FRAME.0 + column * FRAME.0 + x) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet with this many frames in each row. Each is a square of its own color, 100 pixels wide,
    /// 40 from the left and 60 from the top, and one pixel lower in odd columns.
    fn sheet(counts: &[usize]) -> Vec<u8> {
        let mut sheet = vec![0; counts.len() * COLUMNS * FRAME.0 * FRAME.1 * 4];
        for (row, &count) in counts.iter().enumerate() {
            for column in 0..count {
                paint(&mut sheet, row, column, [row as u8, column as u8, 9, 255]);
            }
        }
        sheet
    }

    fn paint(sheet: &mut [u8], row: usize, column: usize, color: [u8; 4]) {
        for (x, y) in (0..100).flat_map(|x| (0..100).map(move |y| (x, y))) {
            let at = offset(row, column, 40 + x, 60 + y + column % 2);
            sheet[at..at + 4].copy_from_slice(&color);
        }
    }

    /// Row and column of the frame shown at a time, read from its color.
    fn shown(pet: &Pet, mood: Mood, millis: u64) -> (u8, u8) {
        let picture = &pet.pictures[pet.picture(mood, Duration::from_millis(millis))];
        let pixel = picture.as_chunks::<4>().0.iter().find(|p| p[3] == 255);
        let [row, column, ..] = pixel.unwrap();
        (*row, *column)
    }

    #[test]
    fn what_needs_the_user_comes_first() {
        for (state, mood) in [
            ((true, true, true, true), Mood::Waiting),
            ((false, true, true, false), Mood::Napping),
            ((false, true, false, false), Mood::Napping),
            ((false, false, true, true), Mood::Review),
            ((false, false, false, true), Mood::Working),
            ((false, false, false, false), Mood::Idle),
        ] {
            assert_eq!(Mood::new(state.0, state.1, state.2, state.3), mood);
        }
    }

    #[test]
    fn every_mood_plays_the_filled_frames_of_its_row() {
        for rows in [9, 11, 17] {
            let mut counts = vec![8; rows];
            (counts[0], counts[6], counts[7], counts[8]) = (6, 1, 8, 3);
            let pet = cut(&sheet(&counts)).unwrap();
            for (mood, row, step, count) in [
                (Mood::Waiting, 6, 250, 1),
                (Mood::Working, 7, 250, 8),
                (Mood::Review, 8, 500, 3),
            ] {
                for i in 0..20 {
                    assert_eq!(shown(&pet, mood, i * step), (row, (i % count) as u8));
                    assert_eq!(shown(&pet, mood, i * step + step - 1).1, (i % count) as u8);
                }
            }
            // Idle plays once and then rests on its first frame.
            for (millis, column) in [(0, 0), (1250, 5), (1500, 0), (5499, 0), (5750, 1)] {
                assert_eq!(shown(&pet, Mood::Idle, millis), (0, column), "at {millis}");
            }
            assert_eq!(pet.pictures.len(), 6 + 1 + 8 + 3);
        }
    }

    #[test]
    fn a_nap_holds_the_first_idle_frame_whatever_the_other_rows_hold() {
        for counts in [vec![8; 9], vec![8; 17], [vec![3], vec![0; 8]].concat()] {
            let pet = cut(&sheet(&counts)).unwrap();
            for second in 0..20 {
                assert_eq!(shown(&pet, Mood::Napping, second * 1000), (0, 0));
            }
        }
    }

    #[test]
    fn naps_as_pictures_add_letters_at_the_head_and_change_nothing_else() {
        // One that fills its picture, and one with a wide margin around its head.
        let full = cut(&sheet(&[2; 9])).unwrap();
        let mut dragon = vec![0; 9 * COLUMNS * FRAME.0 * FRAME.1 * 4];
        for (i, pixel) in nap::tests::dragon().iter().enumerate() {
            let at = offset(0, 0, i % FRAME.0, i / FRAME.0);
            dragon[at..at + 4].copy_from_slice(pixel);
        }
        let dragon = cut(&dragon).unwrap();
        for (mut pet, count) in [(full, 1), (dragon, 2)] {
            let before = pet.pictures.clone();
            pet.add_naps();
            assert_eq!(pet.pictures[..before.len()], before);
            assert_eq!(pet.pictures.len(), before.len() + count);
            let at = |step| pet.picture(Mood::Napping, Duration::from_millis(step * nap::STEP));
            assert_eq!(at(0), at(nap::STEPS as u64));
            assert_eq!(at(0), at(1));
            assert_eq!(at(0) == at(2), count == 1);
            let still = before[0].as_chunks::<4>().0;
            for step in 0..nap::STEPS as u64 {
                let nap = pet.pictures[at(step)].as_chunks::<4>().0;
                let changed: Vec<_> = (0..nap.len()).filter(|&i| nap[i] != still[i]).collect();
                let [red, green, blue] = NAP_COLOR;
                assert!(!changed.is_empty());
                assert!(changed.iter().all(|&i| nap[i] == [red, green, blue, 255]));
                if count == 2 {
                    // The margin that was cut off is 8 columns and 10 rows.
                    let [left, top, right, _] = nap::tests::HEAD;
                    let (left, top, right) = (left - 8, top - 10, right - 8);
                    let lowest = changed.iter().map(|i| i / pet.width).max().unwrap();
                    let columns = || changed.iter().map(|i| i % pet.width);
                    let apart = if columns().min().unwrap() >= right {
                        columns().min().unwrap() - right
                    } else {
                        left - 1 - columns().max().unwrap()
                    };
                    assert_eq!(lowest, top);
                    assert!(apart <= pet.height / NAP_SCALE, "{apart}");
                }
            }
        }
    }

    #[test]
    fn a_translucent_pet_gets_its_letters_too() {
        for alpha in [VISIBLE, 127] {
            let mut sheet = sheet(&[1; 9]);
            for pixel in sheet.as_chunks_mut::<4>().0 {
                pixel[3] = pixel[3].min(alpha);
            }
            let mut pet = cut(&sheet).unwrap();
            let still = pet.pictures[0].clone();
            pet.add_naps();
            let nap = &pet.pictures[pet.picture(Mood::Napping, Duration::ZERO)];
            assert_ne!(*nap, still, "alpha {alpha}");
        }
    }

    #[test]
    fn the_common_margin_is_cut_off() {
        let pet = cut(&sheet(&[2; 9])).unwrap();
        // Odd columns are one pixel lower, which must stay visible.
        assert_eq!((pet.width, pet.height), (100, 101));
        assert_eq!(pet.pictures[0][3], 255);
        assert_eq!(pet.pictures[1][3], 0);
        assert!(pet.pictures.iter().all(|p| p.len() == 100 * 101 * 4));
    }

    #[test]
    fn specks_and_a_pose_behind_a_gap_are_no_frames() {
        let mut sheet = sheet(&[4, 0, 0, 0, 0, 0, 0, 0, 0]);
        paint(&mut sheet, 0, 6, [1, 2, 3, 255]);
        for x in 0..20 {
            sheet[offset(0, 4, x, 0) + 3] = 255;
        }
        for x in 0..FRAME.0 {
            sheet[offset(0, 4, x, 9) + 3] = VISIBLE - 1;
        }
        let pet = cut(&sheet).unwrap();
        assert_eq!(pet.pictures.len(), 4);
        // Rows without frames look idle.
        assert_eq!(shown(&pet, Mood::Waiting, 250), (0, 1));
    }

    #[test]
    fn equal_frames_are_one_picture() {
        let mut sheet = sheet(&[0; 9]);
        for column in [0, 2, 4] {
            paint(&mut sheet, 0, column, [1, 2, 3, 255]);
            paint(&mut sheet, 0, column + 1, [1, 2, 3, 255]);
        }
        assert_eq!(cut(&sheet).unwrap().pictures.len(), 2);
    }

    #[test]
    fn a_sheet_without_an_idle_row_is_refused() {
        assert!(cut(&sheet(&[0, 8, 8, 8, 8, 8, 8, 8, 8])).is_err());
    }

    #[test]
    fn a_sheet_without_a_transparent_background_is_refused() {
        let mut sheet = sheet(&[8; 9]);
        for pixel in sheet.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        assert_eq!(cut(&sheet).unwrap_err(), OPAQUE);
    }

    #[test]
    fn an_id_is_never_a_path() {
        for id in ["my-pet", "A-1_b", &"x".repeat(64)] {
            assert!(is_id(id), "{id}");
        }
        for id in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a b",
            "-\n",
            "\u{e9}",
            &"x".repeat(65),
        ] {
            assert!(!is_id(id), "{id}");
        }
    }
}
