//! The beach where a Buddy lives. Every terminal cell holds two square pixels, drawn with `▀`.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::Span,
};

use crate::species::Look;
use crate::sprite::Picture;

type Rgb = [f32; 3];

const FOAM: Rgb = [250.0, 253.0, 250.0];
const SHADOW: Rgb = [204.0, 176.0, 128.0];
const SAND: Rgb = [242.0, 216.0, 164.0];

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

/// What the agents' news looks like on the beach.
#[derive(Default)]
pub struct Scene {
    pub waving: bool,
    /// Most urgent first. The first ones are drawn when there is not enough room.
    pub bottles: Vec<Bottle>,
    /// One line of text from complete to shortest. The first that fits is shown.
    pub message: Vec<String>,
    /// Left out where there is no room.
    pub level: Option<Level>,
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
    waving: bool,
    bottles: &'a [Placed],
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

// shortcut: needs a truecolor terminal, add a 256-color palette when someone lacks one
pub fn render(area: Rect, buf: &mut Buffer, t: f32, body: Body, scene: &Scene) {
    let quiet = is_quiet(area);
    let area = drawn(area);
    let (w, h) = pixels(area);
    let bottles = place(&scene.bottles, w, h, t, quiet);
    let surges = scene.bottles.iter().filter_map(|b| b.arrival);
    let view = View {
        w,
        h,
        t,
        quiet,
        body,
        waving: scene.waving,
        bottles: &bottles,
        surge: surges.map(|a| surge(t, a, quiet)).fold(0.0, f32::max),
    };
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
        write_level(area, buf, level);
    }
    write_message(area, buf, &scene.message);
}

/// Writes the level into the right end of the sky, below the row of the message. Neither the Buddy nor a
/// bottle ever gets there.
fn write_level(area: Rect, buf: &mut Buffer, level: &Level) {
    if area.width < LEVEL_ROOM.0 || area.height < LEVEL_ROOM.1 {
        return;
    }
    let (text, style) = if level.is_new {
        let style = Style::new()
            .fg(color(FOAM))
            .bg(color([176.0, 38.0, 120.0]))
            .bold();
        (format!(" Level {}! ", level.number), style)
    } else {
        let steps: String = (0..LEVEL_STEPS)
            .map(|step| if step < level.steps { '▰' } else { '▱' })
            .collect();
        // The sky shows behind it.
        let style = Style::new().fg(color([44.0, 62.0, 58.0]));
        (format!("Lv {} {steps}", level.number), style)
    };
    let room = usize::from(area.width) - 1;
    let left = room.saturating_sub(Span::raw(&text).width());
    buf.set_stringn(area.x + left as u16, area.y + 1, text, room, style);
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
        .fg(color([44.0, 62.0, 58.0]))
        .bg(color([250.0, 244.0, 226.0]));
    let margin = room.saturating_sub(Span::raw(&line).width()) / 2;
    buf.set_stringn(area.x + margin as u16, area.y, line, room, style);
}

fn pixel(x: f32, y: f32, view: View) -> Rgb {
    let behind = || match scenery(x, y, view) {
        c if view.quiet => soften(c, 0.18, 0.82),
        c => c,
    };
    let (c, alpha) = match bottle(x, y, view) {
        Some(c) => (c, 1.0),
        None => match buddy(x, y, view) {
            Some(drawn) => drawn,
            None => return behind(),
        },
    };
    let c = if view.quiet { soften(c, 0.08, 0.92) } else { c };
    if alpha < 1.0 {
        return mix(behind(), c, alpha);
    }
    c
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
    let View { w, h, quiet, .. } = view;
    // In the quiet strip everything but the lone wave holds still.
    let t = if quiet { 0.0 } else { view.t };
    let horizon = (h * 0.42).floor();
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
        let sea = mix([38.0, 128.0, 176.0], [122.0, 218.0, 208.0], depth);
        if shore - y < 1.5 {
            return FOAM;
        }
        if quiet {
            return sea;
        }
        // Swells roll toward the beach, wider apart as they get closer.
        let swell = (depth.sqrt() * 22.0 - t * 0.9 + (x * 0.09 + t * 0.15).sin()).sin();
        let sea = mix(sea, FOAM, (swell - 0.72).max(0.0) * 1.1);
        let glint = noise(x, y, (t * 2.0).floor());
        let spread = 2.0 + depth * w * 0.09;
        if (x - sun_x).abs() < spread && glint > 0.72 {
            return mix(sea, [255.0, 240.0, 190.0], 0.75);
        }
        return sea;
    }

    let speckle = (noise(x, y, 0.0) - 0.5) * 12.0;
    let sand = SAND.map(|c| c + speckle);
    // The sand stays damp as far up as the highest tide.
    let damp = 1.0 - (y - shore) / (h * 0.07).max(1.0);
    mix(sand, [196.0, 166.0, 122.0], damp.clamp(0.0, 1.0) * 0.8)
}

fn sky(x: f32, y: f32, view: View, horizon: f32, sun_x: f32) -> Rgb {
    let View { w, h, t, quiet, .. } = view;
    let mut c = mix([96.0, 182.0, 236.0], [255.0, 232.0, 196.0], y / horizon);
    let radius = (h * 0.075).max(2.0);
    let from_sun = (x - sun_x).hypot(y - h * 0.17);
    if from_sun < radius {
        return [255.0, 226.0, 112.0];
    }
    let glow = 1.0 - (from_sun - radius) / (radius * 3.0);
    c = mix(c, [255.0, 238.0, 170.0], glow.clamp(0.0, 1.0) * 0.7);

    if quiet {
        return c;
    }

    // Each cloud: start, height, half width, speed.
    for (start, height, size, speed) in [(0.1, 0.12, 9.0, 0.7), (0.55, 0.24, 6.0, 0.45)] {
        let span = w + size * 4.0;
        let cx = (start * w + t * speed) % span - size * 2.0;
        for (dx, dy, r) in [(0.0, 0.0, 1.0), (-0.5, -1.0, 0.45), (0.3, -1.6, 0.5)] {
            let d = ((x - cx - dx * size) / (size * r)).hypot((y - h * height - dy) / 1.7);
            c = mix(c, [255.0, 255.0, 255.0], ((1.0 - d) * 2.0).clamp(0.0, 0.85));
        }
    }
    c
}

/// The Buddy without the beach, row by row from the top, `None` where nothing is drawn.
pub fn portrait(t: f32, look: &'static Look, waving: bool) -> Vec<Option<[u8; 3]>> {
    let (width, height) = PORTRAIT;
    let pixel = |i: usize| {
        let (x, up) = (i % width, height - 1 - i / width);
        figure(x as f32, up as f32, t, look, waving).map(|c| c.map(|v| v as u8))
    };
    (0..width * height).map(pixel).collect()
}

/// The pixel of whoever stands there, and how much it hides of what is behind, from 0 to 1.
fn buddy(x: f32, y: f32, view: View) -> Option<(Rgb, f32)> {
    match view.body {
        Body::Species(look) => species(x, y, look, view).map(|c| (c, 1.0)),
        Body::Own(picture) => own(x, y, picture, view),
    }
}

/// It stands where a species does. In a quiet pane it uses every row instead, without a shadow.
fn own(x: f32, y: f32, picture: &Picture, view: View) -> Option<(Rgb, f32)> {
    let View { w, h, quiet, .. } = view;
    let (width, height) = (picture.width as f32, picture.height as f32);
    let (left, room, _) = own_room(w, h, quiet);
    let ground = if quiet { h } else { feet(h) + 1.0 };
    let px = x - (left + (room - width) / 2.0).floor();
    let py = y - (ground - height);
    if !(0.0..width).contains(&px) || py < 0.0 {
        return None;
    }
    if py >= height {
        let (scale, _) = stance(w, h);
        let shadow = !quiet && py < height + scale && (scale..width - scale).contains(&px);
        return shadow.then_some((SHADOW, 1.0));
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
        return shadow.then_some(SHADOW);
    }
    figure(px, up, t, look, view.waving)
}

/// One pixel of the Buddy. `up` counts from the feet, so breathing only moves what is above them.
fn figure(px: f32, up: f32, t: f32, look: &Look, waving: bool) -> Option<Rgb> {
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

fn mix(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount)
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
                    scene.waving = true;
                    scene.message = vec!["claude · 海 — finished".into(), "海".into()];
                    frame(w, h, second as f32);
                    frame_with(Species::Sprout, w, h, second as f32, &scene);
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
            waving: true,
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
            for (step, waving) in (0..200).flat_map(|step| [(step, false), (step, true)]) {
                let t = step as f32 * 0.13;
                let scene = Scene {
                    waving,
                    ..Scene::default()
                };
                let beach = frame_with(species, 80, 24, t, &scene);
                for (i, pixel) in portrait(t, species.look(), waving).iter().enumerate() {
                    // At this size it stands 16 columns in, with its feet in pixel row 44.
                    let (x, y) = (16 + i % width, 44 + 1 - height + i / width);
                    let cell = &beach[(x as u16, y as u16 / 2)];
                    let drawn = if y % 2 == 0 { cell.fg } else { cell.bg };
                    if let Some([r, g, b]) = *pixel {
                        assert_eq!(drawn, Color::Rgb(r, g, b), "{species:?} at {t}");
                    }
                }
                // Nothing sticks out of the canvas.
                for (px, up) in (-8..40).flat_map(|px| (0..40).map(move |up| (px, up))) {
                    let inside = (0..width as i32).contains(&px) && up < height as i32;
                    let drawn = figure(px as f32, up as f32, t, species.look(), waving);
                    assert!(inside || drawn.is_none(), "{species:?} at {t}: {px} {up}");
                }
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
                    scene.waving = true;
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
                        waving: true,
                        bottles: &place(
                            &scene.bottles,
                            f32::from(w),
                            f32::from(h) * 2.0,
                            t,
                            is_quiet(buf.area),
                        ),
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
