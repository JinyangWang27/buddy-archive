//! The beach where a Buddy lives. Every terminal cell holds two square pixels, drawn with `▀`.

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::species::Look;

type Rgb = [f32; 3];

const FOAM: Rgb = [250.0, 253.0, 250.0];
const SAND: Rgb = [242.0, 216.0, 164.0];

/// Rows the quiet strip takes at the bottom of the pane.
const STRIP: u16 = 10;

#[derive(Clone, Copy)]
struct View {
    w: f32,
    h: f32,
    t: f32,
    quiet: bool,
    look: &'static Look,
}

/// Small panes sit beside work, so they get a calm strip instead of the full beach.
pub fn is_quiet(area: Rect) -> bool {
    area.width < 80 || area.height < 24
}

// shortcut: needs a truecolor terminal, add a 256-color palette when someone lacks one
pub fn render(mut area: Rect, buf: &mut Buffer, t: f32, look: &'static Look) {
    let quiet = is_quiet(area);
    if quiet {
        let height = area.height.min(STRIP);
        area.y += area.height - height;
        area.height = height;
    }
    let view = View {
        w: f32::from(area.width),
        h: f32::from(area.height) * 2.0,
        t,
        quiet,
        look,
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
}

fn pixel(x: f32, y: f32, view: View) -> Rgb {
    match buddy(x, y, view) {
        Some(c) if view.quiet => soften(c, 0.08, 0.92),
        Some(c) => c,
        None if view.quiet => soften(scenery(x, y, view), 0.18, 0.82),
        None => scenery(x, y, view),
    }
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
    (phase.max(0.0) * std::f32::consts::PI).sin()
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

    let tide = if quiet {
        lone_wave(view.t) * 2.5
    } else {
        (t * 0.45).sin() * h * 0.025
    };
    let shore = h * 0.66 + tide + (x * 0.11 + t * 0.35).sin() + (x * 0.05 - t * 0.2).sin();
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

fn buddy(x: f32, y: f32, view: View) -> Option<Rgb> {
    let View { w, h, t, look, .. } = view;
    // Standing left of center, a 16-pixel Buddy needs 27 columns per step in size.
    let scale = (h / 44.0).min(w / 27.0).floor().max(1.0);
    let left = (w * 0.3 - 8.0 * scale).floor().max(0.0);
    let feet = (h * 0.92).floor();
    let px = ((x - left) / scale).floor();
    // Counted up from the feet, so breathing only moves what is above them.
    let up = ((feet - y) / scale).floor();

    let breath_in = (t * 1.3).sin() > 0.0;
    let height = if breath_in { 11.0 } else { 10.0 };

    let peeking = t % 9.0 > 7.6;
    if up >= height {
        let above = up - height + 1.0;
        let row = look.top.get(5_usize.checked_sub(above as usize)?)?;
        let lean = (wind(t) * above * look.sway).round();
        return look.color(key_at(row, px - lean)?, peeking);
    }
    if up < 0.0 {
        let shadow = up == -1.0 && (1.0..17.0).contains(&px);
        return shadow.then_some([204.0, 176.0, 128.0]);
    }

    // Breathing out drops the plain forehead row and lets everything settle.
    let mut row = 10 - up as usize;
    if !breath_in && row <= 3 {
        row -= 1;
    }
    look.color(key_at(look.body[row], px)?, peeking)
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
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        render(area, &mut buf, t, species.look());
        buf
    }

    #[test]
    fn survives_any_pane_size() {
        for w in [0, 1, 7, 80, 300] {
            for h in [0, 1, 2, 5, 24, 100] {
                for second in 0..20 {
                    frame(w, h, second as f32);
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
}
