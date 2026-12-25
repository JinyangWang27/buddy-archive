//! The beach where a Buddy lives. Every terminal cell holds two square pixels, drawn with `▀`.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::Span,
};

use crate::daylight::{DAYLIGHT, Light, Rgb, TimeOfDay, contrast, mix};
use crate::journal::{Journal, PAST, STAGES, Shell};
use crate::nap;
use crate::pet::{Mood, NAP_COLOR};
use crate::species::Look;
use crate::sprite::Picture;

/// What is written on the beach is dark or pale, whichever can be read better.
const DARK: Rgb = [44.0, 62.0, 58.0];
const PALE: Rgb = [250.0, 253.0, 250.0];
/// Less contrast than this makes a letter hard to read.
const LEGIBLE: f32 = 3.0;
const MOON: Rgb = [238.0, 238.0, 222.0];

/// Rows the quiet strip takes at the bottom of the pane.
const STRIP: u16 = 10;

/// Seconds a wave needs to carry a bottle in, unless one is about to arrive anyway.
const DRIFT: f32 = 3.0;
/// Bottles drawn at most, in panes wide enough.
const BERTHS: usize = 5;

/// The smallest pane with room for the level: the whole quiet strip, and the sky right of the Buddy.
const LEVEL_ROOM: (u16, u16) = (40, STRIP);
/// Steps of the bar beside the level.
pub const LEVEL_STEPS: u64 = 8;

/// A raised arm, starting at column `ARM_LEFT` with its last row at the shoulder.
/// It lies behind the body, so it fits every species.
const ARM: [[&str; 7]; 2] = [
    [
        "....GG.", //
        "....GG.", "...GGG.", "..GGG..", ".GGG...", "GGG....", "GG.....",
    ],
    [
        ".......", //
        ".....GG", "....GGG", "..GGGG.", ".GGG...", "GGG....", "GG.....",
    ],
];
const ARM_LEFT: f32 = 13.0;

/// Where the "z"s of a napping species start: this column, and this row counted from the feet.
const NAP: (i32, i32) = (12, 6);
/// Columns at the right end that the level may take, with a gap.
const LEVEL_COLUMNS: f32 = 17.0;

/// Size of the Buddy alone, in pixels. The raised arm takes the last four columns.
pub const PORTRAIT: (usize, usize) = (20, 16);

/// Room for a pet of the user's own per step in size, in pixels: four columns more on the left than the
/// portrait, which centers it where a species stands. The bottles begin right of it. The height is what a
/// whole frame of a sheet needs at this width.
const OWN_ROOM: (f32, f32) = (24.0, 26.0);
const OWN_LEFT: f32 = 4.0;

/// N is the note inside, see `glass` for the other keys.
const BOTTLE: [&str; 4] = [
    ".GGGG..", //
    "GLNNGGK", "GNNNGGK", ".GGGG..",
];

/// Boats drawn at most, in panes wide enough.
const FLEET: usize = 5;
/// S is the sail, H the hull, which stands in the sea. Four rows high, so that it fits between the horizon
/// and the foam of a strip, with its sail in the sky.
const BOAT: [&str; 4] = ["..S..", "..SS.", ".SSS.", "HHHHH"];
/// Columns per step in size that a boat needs at least, with the gap to the next one.
const BERTH: f32 = 6.0;
/// Columns kept free at the right edge for the number of boats that are not drawn.
const MORE: f32 = 4.0;
/// The lowest picture with boats, in pixels. Below that, the sea is no higher than the foam.
const LOWEST_SEA: f32 = 14.0;

/// The sandcastle from its first stage to the last. L is the side in the sun, S the front, D the shade, K an
/// opening, P the pole and F the flag. All have the same width, so that it grows in its place.
const CASTLES: [&[&str]; STAGES as usize] = [
    &[
        ".....LLS.....", //
        "...LLSSSDD...",
    ],
    &[
        "....L.S.D....", //
        "....LSKSD....",
        "....LSSSD....",
        "..LLSSSSSDD..",
    ],
    &[
        "....L.S.D....", //
        "L.S.LSKSD.S.D",
        "LSSSSSSSSSSSD",
        "LSSSSSKSSSSSD",
    ],
    &[
        "....L.S.D....", //
        "L.D.LSKSD.L.D",
        "LSD.LSSSD.LSD",
        "LKDSSSSSSSLKD",
        "LSDSSSKSSSLSD",
    ],
    &[
        "....L.S.D....", //
        "L.D.LSSSD.L.D",
        "LSD.LSKSD.LSD",
        "LKD.LSSSD.LKD",
        "LSDSSSKSSSLSD",
        "LSDSSSKSSSLSD",
    ],
    &[
        "......PFFF...", //
        "......PFF....",
        "....L.P.D....",
        "L.D.LSSSD.L.D",
        "LSD.LSKSD.LSD",
        "LKD.LSSSD.LKD",
        "LSDSSSKSSSLSD",
        "LSDSSSKSSSLSD",
    ],
];
/// Columns and rows of the largest castle.
const CASTLE: (f32, f32) = (13.0, 8.0);
/// A scallop from the front, W with the ribs T and the hinge R, and the starfish of a big day, N with the light M on it.
const SCALLOP: [&str; 4] = [
    ".TWT.", //
    "WTWTW", ".WTW.", "..R..",
];
const STARFISH: [&str; 4] = [
    "..N..", //
    "NNMNN", ".NNN.", ".N.N.",
];
/// Columns and rows of both.
const SHELL: (f32, f32) = (5.0, 4.0);

/// What the agents' news looks like on the beach.
#[derive(Default)]
pub struct Scene {
    pub time: TimeOfDay,
    pub mood: Mood,
    /// Most urgent first. The first ones are drawn when there is not enough room.
    pub bottles: Vec<Bottle>,
    /// One line of text from complete to shortest. The first that fits is shown.
    pub message: Vec<String>,
    /// Left out where there is no room.
    pub level: Option<Level>,
    pub boats: Boats,
    /// Left out in quiet panes.
    pub journal: Journal,
}

/// The sessions that work, out at sea.
#[derive(Default)]
pub struct Boats {
    /// Their places, all below `boat_room`.
    pub slots: Vec<usize>,
    /// Sessions that work and have no boat, told as a number.
    pub more: usize,
}

pub struct Level {
    pub number: u64,
    /// How many of `LEVEL_STEPS` are done.
    pub steps: u64,
    /// It was reached a moment ago.
    pub is_new: bool,
}

pub struct Bottle {
    pub urgent: bool,
    /// Its place in the row, unique among the bottles.
    pub slot: usize,
    /// When it drifted into view, or `None` when it already lay there.
    pub arrival: Option<f32>,
}

/// A bottle placed in the picture. `rows` counts what sticks out of the water.
struct Placed {
    left: f32,
    bottom: f32,
    rows: f32,
    urgent: bool,
}

/// Something made of sand or washed ashore, placed in the picture.
struct Find {
    art: &'static [&'static str],
    left: f32,
    top: f32,
    scale: f32,
}

/// Who stands on the beach.
#[derive(Clone, Copy)]
pub enum Body<'a> {
    Species(&'static Look),
    /// A pet of the user's own, scaled to fit into `room`.
    Own(&'a Picture),
}

#[derive(Clone, Copy)]
struct View<'a> {
    w: f32,
    h: f32,
    t: f32,
    quiet: bool,
    body: Body<'a>,
    mood: Mood,
    /// Where the "z"s are, during a nap.
    nap: Option<nap::Place>,
    /// The color of the "z"s.
    ink: Rgb,
    light: &'a Light,
    bottles: &'a [Placed],
    finds: &'a [Find],
    /// The left edge and the row of the hull of each boat.
    boats: &'a [(f32, f32)],
    boat_scale: f32,
    /// How far a bottle's wave lifts the water above its usual tide, from 0 to 1.
    surge: f32,
}

/// Small panes sit beside work, so they get a calm strip instead of the full beach.
pub fn is_quiet(area: Rect) -> bool {
    area.width < 80 || area.height < 24
}

/// The part of a pane that is drawn.
fn drawn(mut area: Rect) -> Rect {
    if is_quiet(area) {
        let height = area.height.min(STRIP);
        area.y += area.height - height;
        area.height = height;
    }
    area
}

/// Width and height in pixels.
fn pixels(area: Rect) -> (f32, f32) {
    (f32::from(area.width), f32::from(area.height) * 2.0)
}

/// Pixels a pet of the user's own may take in a pane, as width and height.
pub fn room(area: Rect) -> (usize, usize) {
    let (w, h) = pixels(drawn(area));
    let (_, width, height) = own_room(w, h, is_quiet(area));
    (width as usize, height as usize)
}

/// The same with the left edge. In a quiet pane it is as high as the pane.
fn own_room(w: f32, h: f32, quiet: bool) -> (f32, f32, f32) {
    let (scale, buddy) = stance(w, h);
    let left = (buddy - OWN_LEFT * scale).max(0.0);
    let right = (buddy + (OWN_ROOM.0 - OWN_LEFT) * scale).min(w);
    let height = if quiet { h } else { OWN_ROOM.1 * scale };
    (left, right - left, height)
}

/// How many boats a pane has room for.
pub fn boat_room(area: Rect) -> usize {
    let (w, h) = pixels(drawn(area));
    sea_room(w, h).count
}

/// Where boats lie: to the right of the room for the Buddy, up to that for the number.
struct Sea {
    /// Boats there is room for.
    count: usize,
    /// The left edge of the first place, and the width of each.
    start: f32,
    width: f32,
    scale: f32,
}

fn sea_room(w: f32, h: f32) -> Sea {
    let (mut scale, buddy) = stance(w, h);
    let start = buddy + 20.0 * scale;
    let free = w - MORE - start;
    // A Buddy that has just grown leaves little sea. Then boats are smaller than it, so that one fits.
    while scale > 1.0 && free < BERTH * scale {
        scale -= 1.0;
    }
    // A negative number becomes 0.
    let count = match h >= LOWEST_SEA {
        true => ((free / (BERTH * scale)) as usize).min(FLEET),
        false => 0,
    };
    Sea {
        count,
        start,
        width: (free / count.max(1) as f32).floor(),
        scale,
    }
}

/// Puts the boats just behind the horizon in a quiet pane, else at different distances. There they also bob,
/// each at its own pace.
fn sail(slots: &[usize], w: f32, h: f32, t: f32, quiet: bool) -> Vec<(f32, f32)> {
    let Sea {
        count,
        start,
        width,
        scale,
    } = sea_room(w, h);
    let place = |&slot: &usize| {
        let left = start + slot as f32 * width + ((width - 5.0 * scale) / 2.0).floor();
        let near = horizon(h) + 1.0;
        if quiet {
            // In the lowest sea, bottles lie one row below the horizon.
            let up = if h == LOWEST_SEA { 1.0 } else { 0.0 };
            return (left, near - up);
        }
        let away = [2.0, 0.0, 3.0, 1.0, 2.0][slot % FLEET] * scale;
        let bob = (t * (0.5 + 0.07 * slot as f32)).sin().round();
        (left, near + 1.0 + away + bob)
    };
    slots
        .iter()
        .filter(|slot| **slot < count)
        .map(place)
        .collect()
}

fn boat(x: f32, y: f32, view: View) -> Option<Rgb> {
    let scale = view.boat_scale;
    view.boats.iter().find_map(|(left, hull)| {
        let row = ((y - hull) / scale).floor() + 3.0;
        let row = BOAT.get(usize::try_from(row as i32).ok()?)?;
        match key_at(row, ((x - left) / scale).floor())? {
            b'S' => Some([255.0, 250.0, 240.0]),
            b'H' => Some([120.0, 72.0, 52.0]),
            _ => None,
        }
    })
}

/// The first pixel row of the sea.
fn horizon(h: f32) -> f32 {
    (h * 0.42).floor()
}

/// Tells how many sessions work beyond those with a boat, in the first whole row of the sea. It waits while
/// a bottle floats by there.
fn write_more(area: Rect, buf: &mut Buffer, more: usize, view: View) {
    if more == 0 || sea_room(view.w, view.h).count == 0 {
        return;
    }
    let style = Style::new()
        .fg(color(PALE))
        .bg(color(subdue(view.light.sea[0], view.quiet)))
        .bold();
    let text = format!("+{}", more.min(99));
    let left = area.width - 1 - text.len() as u16;
    let row = (horizon(view.h) / 2.0).ceil() as u16;
    let mut pixels = (left..area.width - 1).flat_map(|x| [(x, row * 2), (x, row * 2 + 1)]);
    if pixels.any(|(x, y)| bottle(f32::from(x), f32::from(y), view).is_some()) {
        return;
    }
    buf.set_string(area.x + left, area.y + row, text, style);
}

// shortcut: needs a truecolor terminal, add a 256-color palette when someone lacks one
pub fn render(area: Rect, buf: &mut Buffer, t: f32, body: Body, scene: &Scene) {
    let quiet = is_quiet(area);
    let area = drawn(area);
    let (w, h) = pixels(area);
    let bottles = place(&scene.bottles, w, h, t, quiet);
    let boats = sail(&scene.boats.slots, w, h, t, quiet);
    let finds = if quiet {
        Vec::new()
    } else {
        lay_out(&scene.journal, w, h)
    };
    let surges = scene.bottles.iter().filter_map(|b| b.arrival);
    let light = Light::at(scene.time);
    let mut view = View {
        w,
        h,
        t,
        quiet,
        body,
        mood: scene.mood,
        nap: (scene.mood == Mood::Napping)
            .then(|| nap_place(body, w, h, quiet))
            .flatten(),
        ink: DARK,
        light: &light,
        bottles: &bottles,
        finds: &finds,
        boats: &boats,
        boat_scale: sea_room(w, h).scale,
        surge: surges.map(|a| surge(t, a, quiet)).fold(0.0, f32::max),
    };
    if let Some(nap) = view.nap {
        view.ink = nap_ink(nap, view);
    }
    for row in 0..area.height {
        for col in 0..area.width {
            let (x, y) = (f32::from(col), f32::from(row) * 2.0);
            buf[(area.x + col, area.y + row)]
                .set_symbol("▀")
                .set_fg(color(pixel(x, y, view)))
                .set_bg(color(pixel(x, y + 1.0, view)));
        }
    }
    if let Some(level) = &scene.level {
        write_level(area, buf, level, view);
    }
    write_more(area, buf, scene.boats.more, view);
    write_message(area, buf, &scene.message);
}

/// Writes the level into the right end of the sky, below the row of the message. Neither the Buddy nor a
/// bottle ever gets there.
fn write_level(area: Rect, buf: &mut Buffer, level: &Level, view: View) {
    if area.width < LEVEL_ROOM.0 || area.height < LEVEL_ROOM.1 {
        return;
    }
    let (text, style) = if level.is_new {
        let style = Style::new()
            .fg(color(PALE))
            .bg(color([176.0, 38.0, 120.0]))
            .bold();
        (format!(" Level {}! ", level.number), style)
    } else {
        let steps: String = (0..LEVEL_STEPS)
            .map(|step| if step < level.steps { '▰' } else { '▱' })
            .collect();
        (format!("Lv {} {steps}", level.number), Style::new())
    };
    let room = usize::from(area.width) - 1;
    let left = room.saturating_sub(Span::raw(&text).width());
    let (left, y) = (area.x + left as u16, area.y + 1);
    buf.set_stringn(left, y, text, room, style);
    if level.is_new {
        return;
    }
    // The sky shows behind it. Where the sun, the moon, a star or a cloud there hides the text, the sky is
    // drawn without them.
    let clear = open_sky(3.0, view);
    let ink = better_ink([clear]);
    for x in left..area.right() - 1 {
        let cell = &mut buf[(x, y)];
        let behind = match cell.bg {
            Color::Rgb(r, g, b) => [r, g, b].map(f32::from),
            _ => clear,
        };
        if contrast(ink, behind) < LEGIBLE.min(contrast(ink, clear)) {
            cell.bg = color(clear);
        }
        cell.fg = color(ink);
    }
}

/// The dark or the pale ink, whichever stands out more from all of these together.
fn better_ink(behind: impl IntoIterator<Item = Rgb>) -> Rgb {
    let gain = |c: Rgb| contrast(DARK, c).ln() - contrast(PALE, c).ln();
    if behind.into_iter().map(gain).sum::<f32>() >= 0.0 {
        DARK
    } else {
        PALE
    }
}

/// The color for the "z"s of a nap. It is chosen by the beach at rest, so that no wave changes it.
fn nap_ink(nap: nap::Place, view: View) -> Rgb {
    let still = View {
        t: 0.0,
        surge: 0.0,
        ..view
    };
    let pixels = (0..view.h as i32).flat_map(|y| (0..view.w as i32).map(move |x| (x, y)));
    let covered = pixels.filter(|&(x, y)| nap.is_drawn(x, y, 0));
    better_ink(covered.map(|(x, y)| backdrop(x as f32, y as f32, still)))
}

/// Writes the longest version that fits into the sky.
fn write_message(area: Rect, buf: &mut Buffer, lines: &[String]) {
    let room = usize::from(area.width);
    let mut padded = lines.iter().map(|line| format!(" {line} "));
    let fits = |line: &String| Span::raw(line).width() <= room;
    let Some(line) = padded.clone().find(fits).or(padded.next_back()) else {
        return;
    };
    if area.is_empty() {
        return;
    }
    let style = Style::new()
        .fg(color(DARK))
        .bg(color([250.0, 244.0, 226.0]));
    let margin = room.saturating_sub(Span::raw(&line).width()) / 2;
    buf.set_stringn(area.x + margin as u16, area.y, line, room, style);
}

fn pixel(x: f32, y: f32, view: View) -> Rgb {
    let behind = || backdrop(x, y, view);
    let (c, alpha) = match bottle(x, y, view) {
        Some(c) => (c, 1.0),
        None => match buddy(x, y, view) {
            Some(drawn) => drawn,
            None => match boat(x, y, view) {
                Some(c) => (c, 1.0),
                None => return behind(),
            },
        },
    };
    let c = if view.quiet { soften(c, 0.08, 0.92) } else { c };
    if alpha < 1.0 {
        return mix(behind(), c, alpha);
    }
    c
}

/// The scenery as it is drawn, calmer in a quiet pane.
fn backdrop(x: f32, y: f32, view: View) -> Rgb {
    subdue(scenery(x, y, view), view.quiet)
}

fn subdue(c: Rgb, quiet: bool) -> Rgb {
    if quiet { soften(c, 0.18, 0.82) } else { c }
}

fn soften(c: Rgb, gray: f32, brightness: f32) -> Rgb {
    let average = c.iter().sum::<f32>() / 3.0;
    mix(c, [average; 3], gray).map(|v| v * brightness)
}

/// Wind strength between 0 and 1, with slow gusts.
fn wind(t: f32) -> f32 {
    0.5 + 0.35 * (t * 0.6).sin() + 0.15 * (t * 1.7).sin()
}

/// How far a lone wave has come in, from 0 to 1. One arrives every 24 seconds.
fn lone_wave(t: f32) -> f32 {
    let phase = (t % 24.0 - 18.0) / 6.0;
    (phase.max(0.0) * PI).sin()
}

/// The tide on the full beach, from -1 to 1.
fn tide(t: f32) -> f32 {
    (t * 0.45).sin()
}

/// When a bottle seen at `arrival` comes to rest: with the next high water if that is near,
/// otherwise with a wave of its own.
fn landing(arrival: f32, quiet: bool) -> f32 {
    let (high, period) = if quiet {
        (21.0, 24.0)
    } else {
        (FRAC_PI_2 / 0.45, TAU / 0.45)
    };
    let wait = (high - arrival).rem_euclid(period);
    arrival
        + if (1.5..4.5).contains(&wait) {
            wait
        } else {
            DRIFT
        }
}

/// How far a bottle has drifted in, from 0 to 1.
fn drifted(t: f32, arrival: f32, quiet: bool) -> f32 {
    let progress = (t - arrival) / (landing(arrival, quiet) - arrival);
    (progress.clamp(0.0, 1.0) * FRAC_PI_2).sin()
}

/// The wave that carries a bottle: up until it lands, then back out.
fn surge(t: f32, arrival: f32, quiet: bool) -> f32 {
    let since = ((t - landing(arrival, quiet)) / DRIFT).clamp(0.0, 1.0);
    drifted(t, arrival, quiet) * (since * FRAC_PI_2).cos()
}

/// How far above the middle of the beach a bottle's wave reaches.
fn reach(h: f32, scale: f32, quiet: bool) -> f32 {
    if quiet { 2.5 } else { h * 0.025 + 3.0 * scale }
}

fn waterline(x: f32, h: f32, t: f32, tide: f32) -> f32 {
    h * 0.66 + tide + (x * 0.11 + t * 0.35).sin() + (x * 0.05 - t * 0.2).sin()
}

/// The lowest that `waterline` can be without a tide.
fn waterline_limit(h: f32) -> f32 {
    h * 0.66 + 2.0
}

/// Size and left edge of a 16-pixel Buddy. Left of center, it needs 27 columns per step in size.
fn stance(w: f32, h: f32) -> (f32, f32) {
    let scale = (h / 44.0).min(w / 27.0).floor().max(1.0);
    (scale, (w * 0.3 - 8.0 * scale).floor().max(0.0))
}

/// Lines the bottles up on the sand to the right of the Buddy.
fn place(bottles: &[Bottle], w: f32, h: f32, t: f32, quiet: bool) -> Vec<Placed> {
    let (scale, buddy) = stance(w, h);
    let (width, step) = (7.0 * scale, 8.0 * scale);
    // Narrow panes have no free sand, so the bottle lies in front of the Buddy.
    let start = (buddy + 20.0 * scale).min(w - width).max(0.0);
    let room = (((w - start + scale) / step) as usize).clamp(1, BERTHS);
    let shown = &bottles[..bottles.len().min(room)];
    let mut free = (0..room).filter(|slot| shown.iter().all(|b| b.slot != *slot));
    let mut placed = Vec::new();
    for bottle in shown {
        let slot = if bottle.slot < room {
            bottle.slot
        } else {
            free.next().unwrap_or_default()
        };
        let left = start + slot as f32 * step;
        let (progress, landed) = match bottle.arrival {
            Some(arrival) => (drifted(t, arrival, quiet), landing(arrival, quiet)),
            None => (1.0, 0.0),
        };
        let landed = if quiet { 0.0 } else { landed };
        // It stays where its wave reached, until then it floats further out.
        let high = waterline(left + width / 2.0, h, landed, reach(h, scale, quiet));
        let rest = (high + 1.0).min(h);
        placed.push(Placed {
            left,
            bottom: (rest - (1.0 - progress) * h * 0.22).floor(),
            rows: (progress * 8.0).ceil().min(4.0),
            urgent: bottle.urgent,
        });
    }
    placed
}

/// Places the castle at the right end of the sand, below the bottles, where no water gets. The shells lie in one
/// row beside it, yesterday first. The row goes on beyond the Buddy, or in front of its feet where there is room.
fn lay_out(journal: &Journal, w: f32, h: f32) -> Vec<Find> {
    let (size, buddy) = stance(w, h);
    // No wave reaches further up, and a bottle lies one row below its wave.
    let dry = (waterline_limit(h) + reach(h, size, false) + 1.0).ceil();
    let sizes = || (1..=size as usize).rev().map(|scale| scale as f32);
    let (width, height) = (w - (buddy + 20.0 * size), h - dry);
    let fits =
        |scale: &f32| (CASTLE.0 + 1.0) * scale <= width && (CASTLE.1 + 1.0) * scale <= height;
    let Some(castle) = sizes().find(fits) else {
        return Vec::new();
    };
    let left = w - (CASTLE.0 + 1.0) * castle;
    let spare = height - (CASTLE.1 + 1.0) * castle;
    let ground = h - castle - (spare / 2.0).floor();
    let mut finds = Vec::new();
    if let Some(stage) = journal.castle().checked_sub(1) {
        let art = CASTLES[stage as usize];
        finds.push(Find {
            art,
            left,
            top: ground - art.len() as f32 * castle,
            scale: castle,
        });
    }

    let Some((places, ground, scale)) = sizes().find_map(|scale| {
        let (places, ground) = shell_places(left, ground, scale, w, h)?;
        Some((places, ground, scale))
    }) else {
        return finds;
    };
    for (shell, left) in journal.shells().into_iter().rev().zip(places) {
        let art: &[&str] = match shell {
            None => continue,
            Some(Shell::Scallop) => &SCALLOP,
            Some(Shell::Starfish) => &STARFISH,
        };
        finds.push(Find {
            art,
            left,
            top: ground - SHELL.1 * scale,
            scale,
        });
    }
    finds
}

/// The left edge of each shell from yesterday back, starting left of `end`, and the row they stand on.
/// `None` if they are too large for that.
fn shell_places(end: f32, ground: f32, scale: f32, w: f32, h: f32) -> Option<([f32; PAST], f32)> {
    let (size, _) = stance(w, h);
    let (room, room_width, _) = own_room(w, h, false);
    // In front of the feet and the shadow, with a row of sand below.
    let front = feet(h) + 1.0 + size + SHELL.1 * scale;
    let has_front = front < h;
    let ground = if has_front { ground.max(front) } else { ground };
    let mut next = end;
    let places = std::array::from_fn(|_| {
        next -= (SHELL.0 + 1.0) * scale;
        let is_behind = next < room + room_width && next + SHELL.0 * scale > room;
        if is_behind && !has_front {
            next = room - SHELL.0 * scale;
        }
        next
    });
    (next >= 0.0).then_some((places, ground))
}

/// A pixel of the castle or a shell, in the light of the hour.
fn found(x: f32, y: f32, view: View) -> Option<Rgb> {
    let (c, own_light) = view.finds.iter().find_map(|find| {
        let row = ((y - find.top) / find.scale).floor();
        let row = find.art.get(usize::try_from(row as i32).ok()?)?;
        let px = ((x - find.left) / find.scale).floor();
        let key = key_at(row, px)?;
        let c = match key {
            b'L' => [228.0, 190.0, 130.0],
            b'S' => [204.0, 162.0, 104.0],
            b'D' => [166.0, 122.0, 76.0],
            b'K' => [104.0, 74.0, 52.0],
            b'P' => [120.0, 84.0, 60.0],
            b'F' => [226.0, 74.0, 66.0],
            b'W' => [255.0, 250.0, 240.0],
            b'T' => [222.0, 158.0, 130.0],
            b'R' => [186.0, 112.0, 92.0],
            b'M' => [255.0, 190.0, 110.0],
            b'N' => [236.0, 112.0, 40.0],
            _ => return None,
        };
        // All dim less than the sand, so that they can still be made out at night. Shells are small and need more.
        let own_light = if matches!(key, b'W' | b'T' | b'R' | b'M' | b'N') {
            0.75
        } else {
            0.4
        };
        Some((c, own_light))
    })?;
    let (now, noon) = (view.light.sand, DAYLIGHT.sand);
    Some(std::array::from_fn(|i| {
        c[i] * (own_light + (1.0 - own_light) * now[i] / noon[i])
    }))
}

fn bottle(x: f32, y: f32, view: View) -> Option<Rgb> {
    let (scale, _) = stance(view.w, view.h);
    view.bottles.iter().find_map(|bottle| {
        let row = ((y - bottle.bottom) / scale).floor() + bottle.rows;
        if row < 0.0 || row >= bottle.rows {
            return None;
        }
        let px = ((x - bottle.left) / scale).floor();
        glass(key_at(BOTTLE[row as usize], px)?, bottle.urgent)
    })
}

fn glass(key: u8, urgent: bool) -> Option<Rgb> {
    match key {
        b'G' => Some([92.0, 168.0, 146.0]),
        b'L' => Some([224.0, 248.0, 238.0]),
        b'K' => Some([150.0, 92.0, 56.0]),
        b'N' if urgent => Some([240.0, 104.0, 88.0]),
        b'N' => Some([255.0, 250.0, 230.0]),
        _ => None,
    }
}

fn scenery(x: f32, y: f32, view: View) -> Rgb {
    let View {
        w, h, quiet, light, ..
    } = view;
    // In the quiet strip everything but the lone wave holds still.
    let t = if quiet { 0.0 } else { view.t };
    let horizon = horizon(h);
    let sun_x = w * 0.76;
    if y < horizon {
        return sky(x, y, View { t, ..view }, horizon, sun_x);
    }

    let usual = if quiet {
        lone_wave(view.t) * 2.5
    } else {
        tide(t) * h * 0.025
    };
    let high = reach(h, stance(w, h).0, quiet);
    let shore = waterline(x, h, t, usual + (high - usual) * view.surge);
    if y < shore {
        let depth = (y - horizon) / (shore - horizon);
        let sea = mix(light.sea[0], light.sea[1], depth);
        if shore - y < 1.5 {
            return light.foam;
        }
        if quiet {
            return sea;
        }
        // Swells roll toward the beach, wider apart as they get closer.
        let swell = (depth.sqrt() * 22.0 - t * 0.9 + (x * 0.09 + t * 0.15).sin()).sin();
        let sea = mix(sea, light.foam, (swell - 0.72).max(0.0) * 1.1);
        let glint = noise(x, y, (t * 2.0).floor());
        let spread = 2.0 + depth * w * 0.09;
        if (x - sun_x).abs() < spread && glint > 0.72 {
            return mix(sea, light.glint, 0.75);
        }
        return sea;
    }

    if let Some(c) = found(x, y, view) {
        return c;
    }
    let speckle = (noise(x, y, 0.0) - 0.5) * 12.0;
    let sand = light.sand.map(|c| c + speckle);
    // The sand stays damp as far up as the highest tide.
    let damp = 1.0 - (y - shore) / (h * 0.07).max(1.0);
    mix(sand, light.damp, damp.clamp(0.0, 1.0) * 0.8)
}

/// The color of the sky without anything in it, as it is drawn.
fn open_sky(y: f32, view: View) -> Rgb {
    let [top, low] = view.light.sky;
    subdue(mix(top, low, y / horizon(view.h)), view.quiet)
}

fn sky(x: f32, y: f32, view: View, horizon: f32, sun_x: f32) -> Rgb {
    let View {
        w,
        h,
        t,
        quiet,
        light,
        ..
    } = view;
    let mut c = mix(light.sky[0], light.sky[1], y / horizon);
    let radius = (h * 0.075).max(2.0);
    let from_sun = (x - sun_x).hypot(y - h * light.sun_height);
    if from_sun < radius {
        return light.sun;
    }
    let glow = 1.0 - (from_sun - radius) / (radius * 3.0);
    c = mix(c, light.glow, glow.clamp(0.0, 1.0) * light.glow_strength);
    if light.night > 0.0 {
        c = night_sky(x, y, view, c, (sun_x, radius));
    }

    if quiet {
        return c;
    }

    // Each cloud: start, height, half width, speed.
    for (start, height, size, speed) in [(0.1, 0.12, 9.0, 0.7), (0.55, 0.24, 6.0, 0.45)] {
        let span = w + size * 4.0;
        let cx = (start * w + t * speed) % span - size * 2.0;
        for (dx, dy, r) in [(0.0, 0.0, 1.0), (-0.5, -1.0, 0.45), (0.3, -1.6, 0.5)] {
            let d = ((x - cx - dx * size) / (size * r)).hypot((y - h * height - dy) / 1.7);
            c = mix(c, light.cloud, ((1.0 - d) * 2.0).clamp(0.0, 0.85));
        }
    }
    c
}

/// Stars and the moon, which stands where the sun does at noon. It is a crescent where that can be made out.
fn night_sky(x: f32, y: f32, view: View, sky: Rgb, (moon_x, radius): (f32, f32)) -> Rgb {
    let View { h, t, light, .. } = view;
    let (dx, dy) = (x - moon_x, y - h * 0.17);
    let from_moon = dx.hypot(dy);
    let is_lit = radius < 3.0 || (dx + radius * 0.6).hypot(dy + radius * 0.25) > radius * 0.85;
    if from_moon < radius && is_lit {
        return mix(sky, MOON, light.night);
    }
    let halo = 1.0 - from_moon / (radius * 4.0);
    let sky = mix(
        sky,
        [150.0, 166.0, 210.0],
        halo.max(0.0) * 0.3 * light.night,
    );
    let star = noise(x, y, 5.0);
    if star < 0.982 || from_moon < radius * 1.5 {
        return sky;
    }
    // Each twinkles at its own pace.
    let brightness = 0.7 + 0.25 * (t * (0.5 + noise(x, y, 6.0)) + star * 900.0).sin();
    mix(sky, [232.0, 238.0, 255.0], brightness * light.night)
}

/// The Buddy without the beach, row by row from the top, `None` where nothing is drawn.
pub fn portrait(t: f32, look: &'static Look, mood: Mood) -> Vec<Option<[u8; 3]>> {
    let (width, height) = PORTRAIT;
    let letters = species_nap(0, 0, 1);
    let pixel = |i: usize| {
        let (x, up) = (i % width, height - 1 - i / width);
        let (x, up) = (x as f32, up as f32);
        if mood == Mood::Napping && letters.is_drawn(x as i32, -up as i32, nap_step(t)) {
            return Some(NAP_COLOR);
        }
        figure(x, up, t, look, mood).map(|c| c.map(|v| v as u8))
    };
    (0..width * height).map(pixel).collect()
}

/// The pixel of whoever stands there, and how much it hides of what is behind, from 0 to 1.
fn buddy(x: f32, y: f32, mut view: View) -> Option<(Rgb, f32)> {
    if view.mood == Mood::Napping {
        // A nap in a quiet pane is a still picture.
        if view.quiet {
            view.t = 0.0;
        }
        if view
            .nap
            .is_some_and(|nap| nap.is_drawn(x as i32, y as i32, nap_step(view.t)))
        {
            return Some((view.ink, 1.0));
        }
    }
    match view.body {
        Body::Species(look) => species(x, y, look, view).map(|c| (c, 1.0)),
        Body::Own(picture) => own(x, y, picture, view),
    }
}

/// Where the "z"s rise: from the right shoulder of a species, and from the head of a pet of the user's own.
/// They leave out the first row and the level. Bottles lie lower, and boats are out only while it is awake.
fn nap_place(body: Body, w: f32, h: f32, quiet: bool) -> Option<nap::Place> {
    let (scale, buddy) = stance(w, h);
    match body {
        Body::Species(_) => {
            let place = species_nap(buddy as i32, feet(h) as i32, scale as i32);
            Some(place.below(1))
        }
        Body::Own(picture) => {
            let (left, top) = own_corner(picture, w, h, quiet);
            let end = if w < f32::from(LEVEL_ROOM.0) {
                w
            } else {
                w - LEVEL_COLUMNS
            };
            let room = nap::Room {
                left: -left as i32,
                top: 1 - top as i32,
                right: (end - left) as i32,
                bottom: (h - top) as i32,
            };
            let alpha: Vec<u8> = picture.pixels.iter().map(|p| p[3]).collect();
            let size = (picture.width, picture.height);
            let place = nap::beside_head(&alpha, size, scale as usize, room)?;
            Some(nap::Place {
                x: place.x + left as i32,
                y: place.y + top as i32,
                ..place
            })
        }
    }
}

/// The "z"s of a species whose left edge and lowest row are given.
fn species_nap(left: i32, feet: i32, scale: i32) -> nap::Place {
    nap::Place {
        x: left + NAP.0 * scale,
        y: feet - NAP.1 * scale,
        is_left: false,
        scale,
        letters: usize::MAX,
    }
}

fn nap_step(t: f32) -> usize {
    (t * 1000.0) as usize / nap::STEP as usize
}

/// The left and upper edge of a pet of the user's own.
fn own_corner(picture: &Picture, w: f32, h: f32, quiet: bool) -> (f32, f32) {
    let (left, room, _) = own_room(w, h, quiet);
    let ground = if quiet { h } else { feet(h) + 1.0 };
    (
        left + ((room - picture.width as f32) / 2.0).floor(),
        ground - picture.height as f32,
    )
}

/// It stands where a species does. In a quiet pane it uses every row instead, without a shadow.
fn own(x: f32, y: f32, picture: &Picture, view: View) -> Option<(Rgb, f32)> {
    let View { w, h, quiet, .. } = view;
    let (width, height) = (picture.width as f32, picture.height as f32);
    let (left, top) = own_corner(picture, w, h, quiet);
    let (px, py) = (x - left, y - top);
    if !(0.0..width).contains(&px) || py < 0.0 {
        return None;
    }
    if py >= height {
        let (scale, _) = stance(w, h);
        let shadow = !quiet && py < height + scale && (scale..width - scale).contains(&px);
        return shadow.then_some((view.light.shadow, 1.0));
    }
    let [r, g, b, a] = picture.pixels[py as usize * picture.width + px as usize];
    (a > 0).then(|| ([r, g, b].map(f32::from), f32::from(a) / 255.0))
}

/// The lowest pixel row of a species.
fn feet(h: f32) -> f32 {
    (h * 0.92).floor()
}

fn species(x: f32, y: f32, look: &Look, view: View) -> Option<Rgb> {
    let View { w, h, t, .. } = view;
    let (scale, left) = stance(w, h);
    let feet = feet(h);
    let px = ((x - left) / scale).floor();
    let up = ((feet - y) / scale).floor();
    if up < 0.0 {
        let shadow = up == -1.0 && (1.0..17.0).contains(&px);
        return shadow.then_some(view.light.shadow);
    }
    figure(px, up, t, look, view.mood)
}

/// One pixel of the Buddy. `up` counts from the feet, so breathing only moves what is above them.
fn figure(px: f32, up: f32, t: f32, look: &Look, mood: Mood) -> Option<Rgb> {
    if mood == Mood::Napping {
        return napping(px, up, t, look);
    }
    let waving = mood == Mood::Waiting;
    let breath_in = (t * 1.3).sin() > 0.0;
    let height = if breath_in { 11.0 } else { 10.0 };

    let peeking = t % 9.0 > 7.6;
    let arm = || {
        let frame = ARM[usize::from((t * 5.0).sin() > 0.0)];
        // The shoulder is three rows above the feet.
        let row = frame.get(9_usize.checked_sub(up as usize)?)?;
        look.color(key_at(row, px - ARM_LEFT)?, false)
    };
    let arm = || if waving { arm() } else { None };
    if up >= height {
        let above = up - height + 1.0;
        let row = look.top.get(5_usize.checked_sub(above as usize)?)?;
        let lean = (wind(t) * above * look.sway).round();
        return look.color(key_at(row, px - lean)?, peeking);
    }

    // Breathing out drops the plain forehead row and lets everything settle.
    let mut row = 10 - up as usize;
    if !breath_in && row <= 3 {
        row -= 1;
    }
    let key = key_at(look.body[row], px).unwrap_or(b'.');
    let key = if waving {
        turned(look.body[row], px, key)
    } else {
        key
    };
    look.color(key, peeking).or_else(arm)
}

/// One pixel of a species that lies down. Breathing in, slowly, shows the upper row of its body twice.
fn napping(px: f32, up: f32, t: f32, look: &Look) -> Option<Rgb> {
    let row = look.nap.len() - 1;
    let chest = look
        .nap
        .iter()
        .position(|row| row.contains('G'))
        .unwrap_or(row);
    let mut from_feet = up as usize;
    if (t * 0.8).sin() > 0.0 && from_feet > row - chest {
        from_feet -= 1;
    }
    look.color(key_at(look.nap[row.checked_sub(from_feet)?], px)?, false)
}

/// Moves the face two pixels toward the raised arm, which turns the head.
fn turned(row: &str, px: f32, key: u8) -> u8 {
    let is_face = |key: &u8| matches!(key, b'o' | b'K' | b'P');
    match key_at(row, px - 2.0).filter(is_face) {
        Some(face) if key != b'.' => face,
        _ if is_face(&key) => b'G',
        _ => key,
    }
}

fn key_at(row: &str, px: f32) -> Option<u8> {
    row.as_bytes()
        .get(usize::try_from(px as i32).ok()?)
        .copied()
}

/// Repeatable speckle between 0 and 1.
fn noise(x: f32, y: f32, seed: f32) -> f32 {
    ((x * 12.99 + y * 78.23 + seed * 37.72).sin() * 43_758.547)
        .fract()
        .abs()
}

fn color([r, g, b]: Rgb) -> Color {
    Color::Rgb(r as u8, g as u8, b as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::species::Species;
    use clap::ValueEnum;

    fn frame(w: u16, h: u16, t: f32) -> Buffer {
        frame_of(Species::Sprout, w, h, t)
    }

    fn frame_of(species: Species, w: u16, h: u16, t: f32) -> Buffer {
        frame_with(species, w, h, t, &Scene::default())
    }

    fn frame_with(species: Species, w: u16, h: u16, t: f32, scene: &Scene) -> Buffer {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        render(area, &mut buf, t, Body::Species(species.look()), scene);
        buf
    }

    fn bottles(count: usize, arrival: Option<f32>) -> Scene {
        let bottle = |slot| Bottle {
            urgent: slot == 0,
            slot,
            arrival,
        };
        Scene {
            bottles: (0..count).map(bottle).collect(),
            ..Scene::default()
        }
    }

    /// Every pixel of a color, as column and row.
    fn find(buf: &Buffer, wanted: Rgb) -> Vec<(u16, u16)> {
        let quiet = is_quiet(buf.area);
        let wanted = color(if quiet {
            soften(wanted, 0.08, 0.92)
        } else {
            wanted
        });
        let mut found = Vec::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let cell = &buf[(x, y)];
                found.extend((cell.fg == wanted).then_some((x, y * 2)));
                found.extend((cell.bg == wanted).then_some((x, y * 2 + 1)));
            }
        }
        found
    }

    fn corks(buf: &Buffer) -> Vec<(u16, u16)> {
        find(buf, glass(b'K', false).unwrap())
    }

    #[test]
    fn survives_any_pane_size() {
        for w in [0, 1, 7, 80, 300] {
            for h in [0, 1, 2, 5, 24, 100] {
                for second in 0..20 {
                    let mut scene = bottles(9, Some(3.0));
                    scene.mood = Mood::Waiting;
                    scene.message = vec!["claude · 海 — finished".into(), "海".into()];
                    frame(w, h, second as f32);
                    frame_with(Species::Sprout, w, h, second as f32, &scene);
                    scene.mood = Mood::Napping;
                    frame_with(Species::Sprout, w, h, second as f32, &scene);
                    own_frame(&block(w, h, [9, 9, 9, 255]), w, h, &scene);
                }
            }
        }
    }

    #[test]
    fn every_species_is_visible_and_the_beach_moves() {
        let cheek = color([246.0, 168.0, 160.0]);
        for &species in Species::value_variants() {
            let buf = frame_of(species, 80, 24, 0.0);
            assert!(buf.content.iter().any(|c| c.fg == cheek || c.bg == cheek));
            assert_ne!(buf, frame_of(species, 80, 24, 1.0));
        }
    }

    #[test]
    fn the_whole_buddy_fits_in_panes_of_any_shape() {
        let cheek = color([246.0, 168.0, 160.0]);
        for (w, h) in [(80, 24), (80, 200), (100, 300), (300, 100)] {
            let buf = frame(w, h, 0.0);
            let has_cheek = |x| (0..h).any(|y| buf[(x, y)].fg == cheek || buf[(x, y)].bg == cheek);
            let columns: Vec<u16> = (0..w).filter(|&x| has_cheek(x)).collect();
            let gaps = columns.windows(2).filter(|c| c[1] - c[0] > 1).count();
            assert_eq!(gaps, 1, "{w}x{h} should show both cheeks");
        }
    }

    #[test]
    fn small_panes_stay_quiet() {
        let changed = |a: Buffer, b: Buffer| a.diff(&b).len();
        // Away from the lone wave, only the Buddy may move.
        for second in 0..17 {
            let t = second as f32;
            assert!(changed(frame(40, 10, t), frame(40, 10, t + 0.25)) < 80);
        }
        assert!(changed(frame(40, 10, 17.0), frame(40, 10, 21.0)) > 0);
        // Rows above the strip are left to the terminal.
        let tall = frame(40, 50, 0.0);
        assert_eq!(tall[(0, 39)].symbol(), " ");
        assert_eq!(tall[(0, 40)].symbol(), "▀");
    }

    #[test]
    fn bottles_lie_side_by_side_in_both_layouts() {
        for (w, h, room) in [(80, 24, 5), (40, 10, 2), (27, 10, 1), (12, 6, 1)] {
            for count in [1, 9] {
                let buf = frame_with(Species::Sprout, w, h, 0.0, &bottles(count, None));
                let shown = corks(&buf).len() / 2;
                assert_eq!(shown, count.min(room), "{count} bottles in {w}x{h}");
            }
        }
    }

    #[test]
    fn a_bottle_without_room_for_its_slot_still_shows_when_urgent() {
        let mut scene = bottles(2, None);
        scene.bottles[0].slot = 4;
        let buf = frame_with(Species::Sprout, 40, 10, 0.0, &scene);
        assert_eq!(corks(&buf).len(), 4);
        assert!(!find(&buf, glass(b'N', true).unwrap()).is_empty());
    }

    #[test]
    fn a_new_bottle_drifts_in_with_the_water_and_stays() {
        for (w, h) in [(80, 24), (40, 10)] {
            for arrival in 0..48 {
                let arrival = arrival as f32 / 2.0;
                let scene = bottles(1, Some(arrival));
                let at = |t| corks(&frame_with(Species::Sprout, w, h, t, &scene));
                assert!(at(arrival).is_empty(), "popped in at {arrival}");
                let landed = landing(arrival, is_quiet(Rect::new(0, 0, w, h)));
                assert!(landed - arrival <= 4.5);
                let (halfway, rest) = (at(arrival + 0.7), at(landed));
                assert!(halfway[0].1 < rest[0].1, "did not drift at {arrival}");
                for later in 1..30 {
                    assert_eq!(at(landed + later as f32), rest);
                }
            }
        }
    }

    #[test]
    fn a_resting_bottle_keeps_small_panes_quiet() {
        let scene = bottles(2, None);
        for second in 0..17 {
            let at = |t| frame_with(Species::Sprout, 40, 10, t, &scene);
            let t = second as f32;
            assert!(at(t).diff(&at(t + 0.25)).len() < 80);
        }
    }

    #[test]
    fn every_species_turns_and_waves() {
        let scene = Scene {
            mood: Mood::Waiting,
            ..Scene::default()
        };
        for &species in Species::value_variants() {
            for (w, h) in [(80, 24), (40, 10)] {
                let wave = |t| frame_with(species, w, h, t, &scene);
                let idle = frame_of(species, w, h, 0.2);
                let skin = species.look().color(b'G', false).unwrap();
                let right_edge = |buf| find(buf, skin).iter().map(|p| p.0).max();
                assert!(right_edge(&wave(0.2)) > right_edge(&idle), "{species:?}");
                // The hand moves between two frames while the rest of the pose is the same.
                assert_ne!(find(&wave(0.2), skin), find(&wave(0.8), skin));
                let eyes = species.look().color(b'K', false).unwrap();
                let moved = |p: (u16, u16)| (p.0 + 2, p.1);
                let expected: Vec<_> = find(&idle, eyes).into_iter().map(moved).collect();
                assert_eq!(find(&wave(0.2), eyes), expected, "{species:?}");
            }
        }
    }

    #[test]
    fn the_portrait_is_the_buddy_from_the_beach() {
        let (width, height) = PORTRAIT;
        for &species in Species::value_variants() {
            let moods = [Mood::Idle, Mood::Waiting, Mood::Napping];
            for (step, mood) in (0..200).flat_map(|step| moods.map(|mood| (step, mood))) {
                let t = step as f32 * 0.13;
                let scene = Scene {
                    mood,
                    ..Scene::default()
                };
                let beach = frame_with(species, 80, 24, t, &scene);
                for (i, pixel) in portrait(t, species.look(), mood).iter().enumerate() {
                    // At this size it stands 16 columns in, with its feet in pixel row 44.
                    let (x, y) = (16 + i % width, 44 + 1 - height + i / width);
                    let cell = &beach[(x as u16, y as u16 / 2)];
                    let drawn = if y % 2 == 0 { cell.fg } else { cell.bg };
                    if *pixel == Some(NAP_COLOR) {
                        assert_eq!(drawn, color(DARK), "{species:?} at {t}");
                    } else if let Some([r, g, b]) = *pixel {
                        assert_eq!(drawn, Color::Rgb(r, g, b), "{species:?} at {t}");
                    }
                }
                // Nothing sticks out of the canvas.
                for (px, up) in (-8..40).flat_map(|px| (0..40).map(move |up| (px, up))) {
                    let inside = (0..width as i32).contains(&px) && up < height as i32;
                    let drawn = figure(px as f32, up as f32, t, species.look(), mood);
                    assert!(inside || drawn.is_none(), "{species:?} at {t}: {px} {up}");
                }
            }
        }
    }

    fn napping_scene() -> Scene {
        Scene {
            mood: Mood::Napping,
            ..Scene::default()
        }
    }

    #[test]
    fn every_species_naps_lower_than_it_stands_and_with_closed_eyes() {
        for &species in Species::value_variants() {
            let look = species.look();
            let highest = |mood| {
                let is_pet = |p: &Option<[u8; 3]>| p.is_some_and(|c| c != NAP_COLOR);
                portrait(0.0, look, mood).iter().position(is_pet).unwrap() / PORTRAIT.0
            };
            assert!(highest(Mood::Napping) > highest(Mood::Idle), "{species:?}");
            // Closed eyes are a line, open ones are two rows high.
            let eyes = look.nap.iter().filter(|row| row.contains("KK"));
            let lids = look.nap.iter().filter(|row| row.contains("KKK"));
            assert_eq!((eyes.count(), lids.count()), (2, 1), "{species:?}");
        }
    }

    #[test]
    fn a_nap_moves_on_the_full_beach_and_stands_still_in_a_quiet_pane() {
        for &species in Species::value_variants() {
            let nap = |w, h, t| frame_with(species, w, h, t, &napping_scene());
            for (w, h) in [(40, 8), (80, 8), (40, 10)] {
                assert_ne!(nap(w, h, 0.0), frame_of(species, w, h, 0.0));
                // The lone wave comes later.
                for step in 1..34 {
                    let t = step as f32 / 2.0;
                    assert_eq!(nap(w, h, 0.0), nap(w, h, t), "{species:?} {w}x{h} at {t}");
                }
            }
            for (w, h) in [(80, 24), (100, 44)] {
                let seen: Vec<_> = [0.1, 1.6, 3.1].map(|t| find(&nap(w, h, t), DARK)).into();
                assert!(seen.iter().all(|z| !z.is_empty()));
                assert!(seen[0] == seen[1] && seen[2].len() < seen[1].len());
            }
        }
    }

    #[test]
    fn the_letters_of_a_nap_start_at_the_head_of_a_pet_of_the_users_own() {
        let pink = [255.0, 0.0, 200.0];
        for (w, h) in [(80, 8), (40, 8), (60, 10), (80, 24), (100, 44), (200, 60)] {
            let mut scene = with_level(false);
            let size = room(Rect::new(0, 0, w, h));
            let picture = shrunk(&nap::tests::dragon(), (192, 208), size);
            let idle = own_frame(&picture, w, h, &scene);
            scene.mood = Mood::Napping;
            let nap = own_frame(&picture, w, h, &scene);
            // The level is written in the same color.
            let mut drawn = find(&nap, DARK);
            let written = find(&idle, DARK);
            drawn.retain(|p| !written.contains(p));
            let (scale, _) = stance(f32::from(w), pixels(drawn_area(w, h)).1);
            let scale = scale as i32;
            // The small one is there, and on the full beach the other one too.
            assert!(drawn.len() as i32 >= 10 * scale * scale, "{w}x{h}");
            assert!(
                h < 24 || drawn.len() as i32 == 23 * scale * scale,
                "{w}x{h}"
            );
            let (left, top) = own_corner(
                &picture,
                f32::from(w),
                pixels(drawn_area(w, h)).1,
                is_quiet(Rect::new(0, 0, w, h)),
            );
            let above = i32::from(h * 2) - pixels(drawn_area(w, h)).1 as i32;
            let part = |at: usize, whole: usize, size: usize| (at * size) as i32 / whole as i32;
            let [head_left, head_top, head_right, _] = nap::tests::HEAD;
            let head_left = left as i32 + part(head_left, 192, picture.width);
            let head_right = left as i32 + part(head_right, 192, picture.width);
            let head_top = above + top as i32 + part(head_top, 208, picture.height);
            let lowest = drawn.iter().map(|p| i32::from(p.1)).max().unwrap();
            let small = drawn.iter().filter(|p| i32::from(p.1) > lowest - 4 * scale);
            let columns = || small.clone().map(|p| i32::from(p.0));
            let (first, last) = (columns().min().unwrap(), columns().max().unwrap());
            let apart = (first - head_right).max(head_left - last);
            assert!(apart <= 3 * scale, "{w}x{h}: {apart} columns from the head");
            assert!(
                (lowest - head_top).abs() <= 3 * scale,
                "{w}x{h}: {lowest} {head_top}"
            );
            // Nothing but a bit of a feeler or a wing is hidden.
            let before = find(&idle, pink);
            let hidden = before.iter().filter(|p| drawn.contains(p)).count();
            assert_eq!(find(&nap, pink).len(), before.len() - hidden, "{w}x{h}");
            assert!(hidden <= 3 * (scale * scale) as usize, "{w}x{h}: {hidden}");
            // The level stays readable.
            for y in 0..h {
                assert_eq!(row(&nap, y), row(&idle, y), "{w}x{h}");
            }
        }
    }

    #[test]
    fn a_translucent_pet_of_the_users_own_gets_its_letters_in_every_size() {
        for (w, h) in [(80, 8), (40, 8), (60, 10), (80, 24), (100, 44)] {
            for alpha in [127, 16] {
                let mut faint = nap::tests::dragon();
                for pixel in &mut faint {
                    pixel[3] = pixel[3].min(alpha);
                }
                let size = room(Rect::new(0, 0, w, h));
                let picture = shrunk(&faint, (192, 208), size);
                let nap = own_frame(&picture, w, h, &napping_scene());
                // The small one at least.
                assert!(find(&nap, DARK).len() >= 10, "{w}x{h}, alpha {alpha}");
            }
        }
    }

    fn drawn_area(w: u16, h: u16) -> Rect {
        drawn(Rect::new(0, 0, w, h))
    }

    /// A smaller picture of the same shape, from the pixel in the middle of each part.
    fn shrunk(from: &[[u8; 4]], (w, h): (usize, usize), room: (usize, usize)) -> Picture {
        let (width, height) = if room.0 * h < room.1 * w {
            (room.0, room.0 * h / w)
        } else {
            (room.1 * w / h, room.1)
        };
        let middle = |at: usize, size: usize, whole: usize| (at * 2 + 1) * whole / (size * 2);
        let pixel = |i: usize| from[middle(i / width, height, h) * w + middle(i % width, width, w)];
        Picture {
            width,
            height,
            pixels: (0..width * height).map(pixel).collect(),
        }
    }

    fn at_minute(minute: u16) -> Scene {
        Scene {
            time: TimeOfDay::from_minutes(minute),
            ..Scene::default()
        }
    }

    fn rgb(color: Color) -> Rgb {
        let Color::Rgb(r, g, b) = color else {
            panic!("{color}");
        };
        [r, g, b].map(f32::from)
    }

    /// Times all over the day, closer together than anything changes much.
    fn minutes() -> impl Iterator<Item = u16> {
        (0..24 * 60).step_by(6)
    }

    #[test]
    fn what_is_written_can_be_read_at_any_time() {
        for (w, h) in [(40, 10), (60, 10), (80, 24), (100, 44)] {
            for minute in minutes() {
                for t in [0.0, 60.0, 90.0] {
                    let mut scene = at_minute(minute);
                    scene.level = with_level(false).level;
                    scene.boats.more = 3;
                    let buf = frame_with(Species::Sprout, w, h, t, &scene);
                    let written = buf.content.iter().filter(|c| c.symbol().trim() != "▀");
                    let written: Vec<_> = written.filter(|c| c.symbol() != " ").collect();
                    assert_eq!(written.len(), "Lv6▰▰▱▱▱▱▱▱+3".chars().count());
                    for cell in written {
                        let contrast = contrast(rgb(cell.fg), rgb(cell.bg));
                        assert!(contrast >= LEGIBLE, "{contrast} at {minute} in {w}x{h}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_letters_of_a_nap_stand_out_at_any_time() {
        for (w, h) in [(80, 8), (60, 10), (80, 24), (100, 44)] {
            let area = Rect::new(0, 0, w, h);
            let own = shrunk(&nap::tests::dragon(), (192, 208), room(area));
            for body in [Body::Species(Species::Sprout.look()), Body::Own(&own)] {
                let (width, height) = pixels(drawn_area(w, h));
                let place = nap_place(body, width, height, is_quiet(area)).unwrap();
                let all = (0..w).flat_map(|x| (0..h * 2).map(move |y| (x, y)));
                let letters: Vec<_> = all
                    .filter(|&(x, y)| place.is_drawn(x.into(), y.into(), 0))
                    .collect();
                for minute in minutes() {
                    let draw = |mood| {
                        let mut buf = Buffer::empty(area);
                        let mut scene = at_minute(minute);
                        scene.mood = mood;
                        render(area, &mut buf, 0.0, body, &scene);
                        buf
                    };
                    let (awake, nap) = (draw(Mood::Idle), draw(Mood::Napping));
                    let at = |buf: &Buffer, (x, y): (u16, u16)| {
                        let cell = &buf[(x, y / 2)];
                        rgb(if y % 2 == 0 { cell.fg } else { cell.bg })
                    };
                    let pairs = letters
                        .iter()
                        .map(|&p| contrast(at(&nap, p), at(&awake, p)));
                    let mut found: Vec<f32> = pairs.collect();
                    found.sort_by(f32::total_cmp);
                    // The foam and the pet itself may be as bright as a pale letter, but never most of it.
                    let low = found[found.len() / 4];
                    assert!(low > 1.6, "{low} at {minute} in {w}x{h}");
                }
            }
        }
    }

    #[test]
    fn whoever_is_there_stands_out_at_any_time() {
        let things = [
            ("a dark pet", [20.0, 20.0, 30.0]),
            ("a pale pet", [250.0, 245.0, 235.0]),
            ("a bottle", glass(b'G', false).unwrap()),
            ("a sail", [255.0, 250.0, 240.0]),
            ("a hull", [120.0, 72.0, 52.0]),
        ];
        let distance = |a: Rgb, b: Rgb| {
            let squares = a.iter().zip(b).map(|(a, b)| (a - b).powi(2));
            squares.sum::<f32>().sqrt()
        };
        for minute in minutes() {
            let light = Light::at(TimeOfDay::from_minutes(minute));
            for (name, thing) in things {
                for behind in [light.sky[1], light.sea[0], light.sea[1], light.sand] {
                    // A pale pet on the sand or before the sky at noon was always the hardest to see.
                    let apart = distance(thing, behind);
                    assert!(apart > 40.0, "{name}: {apart} at {minute}, {behind:?}");
                }
            }
        }
    }

    #[test]
    fn only_the_time_of_day_makes_the_same_moment_look_different() {
        for (w, h) in [(80, 8), (40, 10), (80, 24)] {
            let draw = |minute| frame_with(Species::Sprout, w, h, 3.0, &at_minute(minute));
            assert_eq!(draw(12 * 60), frame(w, h, 3.0));
            for minute in [0, 390, 720, 1140] {
                assert_eq!(draw(minute), draw(minute));
                assert_eq!(draw(minute), draw(minute + 24 * 60));
            }
            let looks = [0, 390, 720, 1140].map(draw);
            for (i, look) in looks.iter().enumerate() {
                assert!(!looks[i + 1..].contains(look), "{w}x{h}");
            }
            // The pet has its own colors at any time.
            let look = Species::Sprout.look();
            for key in *b"GKP" {
                let of = |buf: &Buffer| find(buf, look.color(key, false).unwrap());
                assert_eq!(of(&looks[0]), of(&looks[2]), "{w}x{h}");
            }
        }
    }

    #[test]
    fn quiet_panes_are_as_quiet_at_any_time() {
        for minute in [0, 345, 390, 720, 1100, 1140, 1190] {
            let mut scene = at_minute(minute);
            scene.mood = Mood::Napping;
            let at = |t| frame_with(Species::Sprout, 40, 10, t, &scene);
            // The stars do not twinkle, and nothing blends between two looks at the clock.
            for second in 1..17 {
                assert_eq!(at(0.0), at(second as f32), "at {minute}");
            }
        }
    }

    /// A pet of one color that takes all the room it gets.
    fn block(w: u16, h: u16, color: [u8; 4]) -> Picture {
        let (width, height) = room(Rect::new(0, 0, w, h));
        Picture {
            width,
            height,
            pixels: vec![color; width * height],
        }
    }

    fn own_frame(picture: &Picture, w: u16, h: u16, scene: &Scene) -> Buffer {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        render(area, &mut buf, 0.0, Body::Own(picture), scene);
        buf
    }

    #[test]
    fn a_pet_of_the_users_own_has_a_room_that_nothing_else_needs() {
        const PINK: [u8; 4] = [255, 0, 200, 255];
        let pink = [255.0, 0.0, 200.0];
        for (w, h, expected) in [
            (80, 8, (24, 16)),
            (80, 10, (24, 20)),
            (40, 8, (24, 16)),
            // Panes on both sides of the full beach.
            (79, 24, (24, 20)),
            (80, 23, (24, 20)),
            (80, 24, (24, 26)),
            (200, 60, (48, 52)),
            (80, 200, (48, 52)),
            (27, 10, (20, 20)),
            (12, 6, (12, 12)),
            (1, 1, (1, 2)),
        ] {
            let area = Rect::new(0, 0, w, h);
            assert_eq!(room(area), expected, "{w}x{h}");
            let picture = block(w, h, PINK);
            let mut scene = with_level(false);
            scene.bottles = bottles(if w < 40 { 0 } else { 9 }, None).bottles;
            let buf = own_frame(&picture, w, h, &scene);
            // Every pixel is there, so nothing covers it and nothing sticks out.
            let shown = find(&buf, pink);
            assert_eq!(shown.len(), expected.0 * expected.1, "{w}x{h}");
            if is_quiet(area) {
                assert_eq!(shown.iter().map(|p| p.1).max(), Some(h * 2 - 1));
            }
        }
        for (w, h) in [(0, 0), (0, 8), (40, 0)] {
            own_frame(&block(w, h, PINK), w, h, &with_level(true));
        }
    }

    #[test]
    fn the_scene_shows_through_a_pet_of_the_users_own() {
        for (w, h) in [(80, 24), (40, 8)] {
            let scene = Scene::default();
            let hidden = own_frame(&block(w, h, [9, 9, 9, 0]), w, h, &scene);
            let solid = own_frame(&block(w, h, [0, 0, 0, 255]), w, h, &scene);
            let half = own_frame(&block(w, h, [0, 0, 0, 128]), w, h, &scene);
            let red = |buf: &Buffer, at| match buf[at].fg {
                Color::Rgb(r, ..) => i32::from(r),
                other => panic!("{other:?}"),
            };
            let at = (w * 3 / 10, h - 5);
            assert_eq!(red(&solid, at), 0);
            let behind = red(&hidden, at);
            assert!(behind > 20, "{behind}");
            assert!((red(&half, at) - behind / 2).abs() <= 2, "{w}x{h}");
            // Without the pet, the beach is that of a species.
            assert_eq!(hidden[(w - 1, h - 1)], frame(w, h, 0.0)[(w - 1, h - 1)]);
        }
    }

    const HULL: Rgb = [120.0, 72.0, 52.0];

    fn at_sea(slots: Vec<usize>, more: usize) -> Scene {
        Scene {
            boats: Boats { slots, more },
            ..Scene::default()
        }
    }

    /// The left ends of the hulls, each `length` pixels long, in any row.
    fn hulls(buf: &Buffer, length: u16) -> Vec<u16> {
        let mut found = find(buf, HULL);
        found.sort_by_key(|&(x, y)| (y, x));
        let starts = |&(x, y): &(u16, u16)| {
            !found.contains(&(x.wrapping_sub(1), y))
                && (0..length).all(|i| found.contains(&(x + i, y)))
        };
        let mut left: Vec<u16> = found.iter().filter(|p| starts(p)).map(|p| p.0).collect();
        left.sort_unstable();
        left.dedup();
        left
    }

    #[test]
    fn every_slot_has_a_boat_of_its_own_and_the_rest_is_a_number() {
        for (w, h, expected) in [
            (80, 24, 5),
            (120, 50, 4),
            (80, 8, 5),
            (60, 10, 4),
            (40, 10, 2),
            (40, 7, 2),
            (31, 8, 1),
            // Too narrow or too low.
            (30, 10, 0),
            (80, 6, 0),
            (0, 0, 0),
        ] {
            let area = Rect::new(0, 0, w, h);
            assert_eq!(boat_room(area), expected, "{w}x{h}");
            let scale = if (w, h) == (120, 50) { 2 } else { 1 };
            for count in 0..=expected {
                let scene = at_sea((0..count).collect(), 0);
                let buf = frame_with(Species::Sprout, w, h, 0.0, &scene);
                assert_eq!(hulls(&buf, 5 * scale).len(), count, "{count} in {w}x{h}");
            }
            // Beyond the room there is none, also right after the pane became smaller.
            let beyond = frame_with(Species::Sprout, w, h, 0.0, &at_sea(vec![expected], 0));
            assert_eq!(beyond, frame(w, h, 0.0), "{w}x{h}");
            for (more, text) in [(1, "+1"), (12, "+12"), (500, "+99")] {
                let buf = frame_with(Species::Sprout, w, h, 0.0, &at_sea(vec![], more));
                let shown = (0..h).any(|y| row(&buf, y).ends_with(&format!("▀{text}▀")));
                assert_eq!(shown, expected > 0, "{text} in {w}x{h}");
            }
        }
    }

    #[test]
    fn boats_hide_nothing_and_swim() {
        for (w, h) in [
            (80, 24),
            (100, 44),
            (81, 66),
            (200, 60),
            (80, 8),
            (80, 10),
            (40, 10),
            (40, 7),
        ] {
            let area = Rect::new(0, 0, w, h);
            let own = block(w, h, [255, 0, 200, 255]);
            for step in 0..40 {
                let t = step as f32 * 1.1;
                // With both arrivals, the waves carry the bottles over the place of the boats.
                for (arrival, own) in [None, Some(3.0)]
                    .into_iter()
                    .flat_map(|a| [(a, None), (a, Some(&own))])
                {
                    let mut scene = bottles(9, arrival);
                    scene.mood = Mood::Waiting;
                    scene.level = with_level(step % 2 == 0).level;
                    let draw = |scene: &Scene| {
                        let mut buf = Buffer::empty(area);
                        let body = own.map_or(Body::Species(Species::Sprout.look()), Body::Own);
                        render(area, &mut buf, t, body, scene);
                        buf
                    };
                    let bare = draw(&scene);
                    scene.boats = at_sea((0..boat_room(area)).collect(), 12).boats;
                    let with = draw(&scene);
                    let quiet = is_quiet(area);
                    let (pw, ph) = pixels(drawn(area));
                    let placed = place(&scene.bottles, pw, ph, t, quiet);
                    let view = View {
                        w: pw,
                        h: ph,
                        t,
                        quiet,
                        body: own.map_or(Body::Species(Species::Sprout.look()), Body::Own),
                        mood: Mood::Waiting,
                        nap: None,
                        ink: DARK,
                        light: &Light::at(TimeOfDay::NOON),
                        bottles: &placed,
                        finds: &[],
                        boats: &[],
                        boat_scale: 1.0,
                        surge: 0.0,
                    };
                    for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                        let (new, old) = (&with[(x, y)], &bare[(x, y)]);
                        if new == old {
                            continue;
                        }
                        // Not the level.
                        assert_eq!(old.symbol(), "▀", "{w}x{h} at {t}: {x} {y}");
                        for (drawn, was, y) in
                            [(new.fg, old.fg, y * 2), (new.bg, old.bg, y * 2 + 1)]
                        {
                            let (x, y) = (f32::from(x), f32::from(y));
                            let hidden =
                                bottle(x, y, view).is_some() || buddy(x, y, view).is_some();
                            assert!(!hidden || drawn == was, "{w}x{h} at {t}: {x} {y}");
                        }
                    }
                    // Under each hull there is water at any tide, not foam or sand.
                    let boats = sail(&scene.boats.slots, pw, ph, t, quiet);
                    let scale = sea_room(pw, ph).scale;
                    for (left, hull) in boats {
                        for x in 0..(5.0 * scale) as u16 {
                            let x = left + f32::from(x);
                            let shore = waterline(
                                x,
                                ph,
                                if quiet { 0.0 } else { t },
                                -ph * if quiet { 0.0 } else { 0.025 },
                            );
                            assert!(hull + scale - 1.0 < shore, "{w}x{h} at {t}");
                            assert!(hull >= horizon(ph), "{w}x{h} at {t}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn boats_bob_on_the_full_beach_and_lie_still_in_small_panes() {
        let scene = at_sea((0..5).collect(), 0);
        let hull = |w, h, t| find(&frame_with(Species::Sprout, w, h, t, &scene), HULL);
        for (w, h) in [(80, 8), (40, 10), (79, 24)] {
            for step in 1..100 {
                assert_eq!(hull(w, h, step as f32), hull(w, h, 0.0), "{w}x{h}");
            }
        }
        let rows: Vec<_> = (0..40).map(|t| hull(80, 24, t as f32)).collect();
        assert!(rows.iter().any(|row| *row != rows[0]));
        for (one, next) in rows.iter().zip(&rows[1..]) {
            // By a pixel at a time, and never sideways.
            for ((x, y), (next_x, next_y)) in columns(one).into_iter().zip(columns(next)) {
                assert_eq!(x, next_x);
                assert!(y.abs_diff(next_y) <= 1);
            }
        }
    }

    #[test]
    fn who_works_is_seen_in_every_pane_that_is_large_enough() {
        for w in 31..=200 {
            for h in 7..=80 {
                assert!(boat_room(Rect::new(0, 0, w, h)) > 0, "{w}x{h}");
            }
            for h in [7, 8, 10, 24, 44, 66] {
                let room = boat_room(Rect::new(0, 0, w, h));
                for working in [1, 9] {
                    // Bottles that lie there must not hide it.
                    let mut scene = bottles(9, None);
                    let boats = working.min(room);
                    scene.boats = at_sea((0..boats).collect(), working - boats).boats;
                    let buf = frame_with(Species::Sprout, w, h, 0.0, &scene);
                    // Every hull is whole.
                    let area = Rect::new(0, 0, w, h);
                    let (top, (pw, ph)) = ((h - drawn(area).height) * 2, pixels(drawn(area)));
                    let scale = sea_room(pw, ph).scale;
                    let hulls = find(&buf, HULL);
                    for (left, hull) in sail(&scene.boats.slots, pw, ph, 0.0, is_quiet(area)) {
                        let x = left as u16..(left + 5.0 * scale) as u16;
                        let y = top + hull as u16..top + (hull + scale) as u16;
                        let seen = hulls
                            .iter()
                            .filter(|p| x.contains(&p.0) && y.contains(&p.1));
                        let (seen, whole) = (seen.count(), x.len() * y.len());
                        assert_eq!(seen, whole, "{w}x{h}");
                    }
                    let number = format!("▀+{}▀", working - boats);
                    let is_told = (0..h).any(|y| row(&buf, y).ends_with(&number));
                    assert_eq!(is_told, working > boats, "{working} in {w}x{h}");
                }
            }
        }
    }

    fn columns(pixels: &[(u16, u16)]) -> Vec<(u16, u16)> {
        let mut pixels = pixels.to_vec();
        pixels.sort_unstable();
        pixels
    }

    fn row(buf: &Buffer, y: u16) -> String {
        (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()
    }

    fn with_level(is_new: bool) -> Scene {
        Scene {
            level: Some(Level {
                number: 6,
                steps: 2,
                is_new,
            }),
            ..Scene::default()
        }
    }

    #[test]
    fn the_level_stands_in_the_sky_where_there_is_room() {
        for (is_new, text) in [(false, "Lv 6 ▰▰▱▱▱▱▱▱"), (true, " Level 6! ")] {
            for (w, h, y) in [(80, 24, 1), (40, 10, 1), (40, 50, 41), (200, 10, 1)] {
                let buf = frame_with(Species::Sprout, w, h, 0.0, &with_level(is_new));
                let row = row(&buf, y);
                assert!(row.ends_with(&format!("▀{text}▀")), "{w}x{h}: {row}");
            }
            // As low as the strip, or too narrow.
            for (w, h) in [(200, 8), (200, 9), (39, 10), (39, 50), (12, 6)] {
                let buf = frame_with(Species::Sprout, w, h, 0.0, &with_level(is_new));
                assert_eq!(buf, frame(w, h, 0.0), "{w}x{h}");
            }
        }
    }

    #[test]
    fn the_level_covers_neither_the_buddy_nor_bottles_nor_the_message() {
        for &species in Species::value_variants() {
            for (w, h) in [(40, 10), (80, 10), (80, 24), (100, 60)] {
                for step in 0..20 {
                    let t = step as f32 * 1.7;
                    let mut scene = bottles(9, Some(3.0));
                    scene.mood = Mood::Waiting;
                    let bare = frame_with(species, w, h, t, &scene);
                    let message = "m".repeat(usize::from(w) - 2);
                    scene.message = vec![message.clone()];
                    // The longest text it can have for a long time.
                    let number = 999;
                    scene.level = Some(Level {
                        number,
                        steps: 0,
                        is_new: step % 2 == 0,
                    });
                    let buf = frame_with(species, w, h, t, &scene);
                    assert_eq!(row(&buf, 0), format!(" {message} "));
                    let view = View {
                        w: f32::from(w),
                        h: f32::from(h) * 2.0,
                        t,
                        quiet: is_quiet(buf.area),
                        body: Body::Species(species.look()),
                        mood: Mood::Waiting,
                        nap: None,
                        ink: DARK,
                        light: &Light::at(TimeOfDay::NOON),
                        bottles: &place(
                            &scene.bottles,
                            f32::from(w),
                            f32::from(h) * 2.0,
                            t,
                            is_quiet(buf.area),
                        ),
                        finds: &[],
                        boats: &[],
                        boat_scale: 1.0,
                        surge: 0.0,
                    };
                    for (x, y) in (1..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                        if buf[(x, y)] == bare[(x, y)] {
                            continue;
                        }
                        for y in [f32::from(y) * 2.0, f32::from(y) * 2.0 + 1.0] {
                            let x = f32::from(x);
                            let hidden = bottle(x, y, view).or(buddy(x, y, view).map(|(c, _)| c));
                            assert!(hidden.is_none(), "{species:?} {w}x{h} at {t}: {x} {y}");
                        }
                    }
                }
            }
        }
    }

    /// A castle of the last stage and a big shell for each day.
    fn remembering(minute: u16) -> Scene {
        let journal = Journal::of([99; PAST + 1]);
        Scene {
            journal,
            ..at_minute(minute)
        }
    }

    /// Every pixel in which two pictures differ.
    fn difference(a: &Buffer, b: &Buffer) -> Vec<(u16, u16)> {
        let cells = (0..a.area.height).flat_map(|y| (0..a.area.width).map(move |x| (x, y)));
        cells
            .flat_map(|at| {
                let (a, b) = (&a[at], &b[at]);
                let upper = (a.fg != b.fg).then_some((at.0, at.1 * 2));
                let lower = (a.bg != b.bg).then_some((at.0, at.1 * 2 + 1));
                upper.into_iter().chain(lower)
            })
            .collect()
    }

    #[test]
    fn the_castle_grows_in_its_place_and_a_day_without_work_leaves_a_gap() {
        for (w, h, scale) in [(80, 24, 1), (100, 44, 2)] {
            let empty = frame(w, h, 0.0);
            let drawn = |counts| {
                let journal = Journal::of(counts);
                let scene = Scene {
                    journal,
                    ..Scene::default()
                };
                difference(&frame_with(Species::Sprout, w, h, 0.0, &scene), &empty)
            };
            assert_eq!(drawn([0; 8]), []);
            let mut size = 0;
            for today in [1, 4, 9, 16, 25, 36] {
                let castle = drawn([0, 0, 0, 0, 0, 0, 0, today]);
                assert!(castle.len() > size, "{today} in {w}x{h}");
                assert!(castle.iter().all(|(x, _)| *x >= w - 14 * scale));
                size = castle.len();
            }
            // Each day has its place, whatever the others are.
            let day = |day: usize, count| {
                let mut counts = [0; 8];
                counts[day] = count;
                drawn(counts)
            };
            let left = |shell: &[(u16, u16)]| shell.iter().map(|p| p.0).min().unwrap();
            for of_day in 0..PAST {
                let (small, big) = (day(of_day, 1), day(of_day, 25));
                assert_ne!(big, small);
                assert_eq!(left(&big), left(&small));
                // They do not touch, and stand on the same row.
                let end = big.iter().map(|p| p.0).max().unwrap();
                let next = if of_day + 1 < PAST {
                    day(of_day + 1, 25)
                } else {
                    drawn([0, 0, 0, 0, 0, 0, 0, 99])
                };
                assert!(left(&next) > end + 1, "{of_day} in {w}x{h}");
                let ground = |shell: &[(u16, u16)]| shell.iter().map(|p| p.1).max();
                assert_eq!(ground(&big), ground(&small));
                assert_eq!(ground(&big), ground(&day(0, 1)));
            }
            let mut week: Vec<_> = [day(0, 5), day(3, 30), day(6, 14)].concat();
            week.sort_by_key(|(x, y)| (y / 2, *x, *y));
            assert_eq!(drawn([5, 0, 0, 30, 0, 0, 14, 0]), week);
        }
    }

    #[test]
    fn the_journal_lies_on_dry_sand_and_hides_nothing_at_any_time() {
        let sizes = [
            (80, 24),
            (100, 44),
            (80, 60),
            (120, 40),
            (200, 60),
            (300, 24),
        ];
        for (w, h) in sizes {
            let pet = block(w, h, [255, 0, 200, 255]);
            for minute in [390, 720, 1140, 1380] {
                for step in 0..16 {
                    let t = step as f32 * 1.7;
                    let with = |journal| {
                        let mut scene = bottles(9, Some(3.0));
                        scene.time = TimeOfDay::from_minutes(minute);
                        scene.level = with_level(false).level;
                        scene.boats = at_sea(vec![0, 1], 3).boats;
                        scene.message = vec!["m".repeat(usize::from(w) - 2)];
                        scene.journal = journal;
                        let area = Rect::new(0, 0, w, h);
                        let mut buf = Buffer::empty(area);
                        render(area, &mut buf, t, Body::Own(&pet), &scene);
                        buf
                    };
                    let (full, bare) = (with(remembering(0).journal), with(Journal::default()));
                    // All of it is there, so nothing hides it either.
                    let quiet_beach = frame_with(Species::Sprout, w, h, 0.0, &at_minute(minute));
                    let alone = frame_with(Species::Sprout, w, h, 0.0, &remembering(minute));
                    let shown = difference(&full, &bare);
                    let expected = difference(&alone, &quiet_beach);
                    assert_eq!(shown, expected, "{w}x{h} at {minute}, {t}");
                    // On the sand, with sand below.
                    let sand = f32::from(h) * 2.0 * 0.7;
                    for (x, y) in &shown {
                        assert!(f32::from(*y) > sand && *y < h * 2 - 1, "{w}x{h}: {x} {y}");
                    }
                    assert!(shown.len() > 100, "{w}x{h}");
                }
            }
        }
    }

    #[test]
    fn shells_and_starfish_stand_out_at_any_time() {
        for minute in minutes() {
            let sand = Light::at(TimeOfDay::from_minutes(minute)).sand;
            let empty = frame_with(Species::Sprout, 80, 24, 0.0, &at_minute(minute));
            for count in [1, 25] {
                let mut scene = at_minute(minute);
                scene.journal = Journal::of([0, 0, 0, 0, 0, 0, count, 0]);
                let buf = frame_with(Species::Sprout, 80, 24, 0.0, &scene);
                let clear = difference(&buf, &empty).into_iter().filter(|(x, y)| {
                    let cell = &buf[(*x, y / 2)];
                    let c = rgb(if y % 2 == 0 { cell.fg } else { cell.bg });
                    (0..3).any(|i| (c[i] - sand[i]).abs() >= 60.0)
                });
                let clear = clear.count();
                assert!(clear >= 4, "{count} at {minute}: {clear}");
            }
        }
    }

    #[test]
    fn small_panes_leave_the_journal_out() {
        for (w, h) in [(80, 8), (80, 10), (60, 10), (40, 8), (79, 44), (200, 23)] {
            for minute in [390, 720, 1140, 1380] {
                let full = frame_with(Species::Sprout, w, h, 1.0, &remembering(minute));
                let bare = frame_with(Species::Sprout, w, h, 1.0, &at_minute(minute));
                assert_eq!(full, bare, "{w}x{h}");
            }
        }
    }

    #[test]
    fn the_message_uses_the_longest_version_that_fits() {
        let scene = Scene {
            message: vec!["claude · buddy — finished".into(), "finished".into()],
            ..Scene::default()
        };
        for (w, wanted) in [(80, " claude · buddy — finished "), (20, " finished ")] {
            let buf = frame_with(Species::Sprout, w, 10, 0.0, &scene);
            let row: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
            assert_eq!(row.trim_matches('▀'), wanted);
        }
    }
}
