//! What the time of day does to the beach: the colors of the scenery, the sun, the moon and the stars.

/// Red, green and blue from 0 to 255.
pub type Rgb = [f32; 3];

/// Minutes in a day.
const DAY: u16 = 24 * 60;

/// Minutes since midnight by the clock on the wall. Whole ones, so a beach that nobody touches changes its
/// colors at most once a minute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeOfDay(u16);

impl TimeOfDay {
    pub const NOON: Self = Self(12 * 60);

    /// Counts on into the next day.
    pub fn from_minutes(minutes: u16) -> Self {
        Self(minutes % DAY)
    }

    /// Reads a time like `21:30`.
    pub fn parse(text: &str) -> Option<Self> {
        let (hour, minute) = text.split_once(':')?;
        let number = |digits: &str| match digits.len() {
            1 | 2 if digits.bytes().all(|b| b.is_ascii_digit()) => digits.parse::<u16>().ok(),
            _ => None,
        };
        let (hour, minute) = (number(hour)?, number(minute)?);
        (hour < 24 && minute < 60).then(|| Self(hour * 60 + minute))
    }
}

impl Default for TimeOfDay {
    fn default() -> Self {
        Self::NOON
    }
}

/// How the scenery looks at a time. Whoever stands, floats or lies there keeps their own colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// The sky at the top and at the horizon.
    pub sky: [Rgb; 2],
    /// The sea at the horizon and at the shore.
    pub sea: [Rgb; 2],
    pub foam: Rgb,
    pub sand: Rgb,
    pub damp: Rgb,
    pub shadow: Rgb,
    pub cloud: Rgb,
    pub sun: Rgb,
    /// How far the middle of the sun is from the top, as a part of the picture. Below the horizon, it has set.
    pub sun_height: f32,
    /// The sky around the sun, and how strong that is.
    pub glow: Rgb,
    pub glow_strength: f32,
    /// What sun or moon leave on the water.
    pub glint: Rgb,
    /// How visible the moon and the stars are, from 0 to 1.
    pub night: f32,
}

pub const DAYLIGHT: Light = Light {
    sky: [[96.0, 182.0, 236.0], [255.0, 232.0, 196.0]],
    sea: [[38.0, 128.0, 176.0], [122.0, 218.0, 208.0]],
    foam: [250.0, 253.0, 250.0],
    sand: [242.0, 216.0, 164.0],
    damp: [196.0, 166.0, 122.0],
    shadow: [204.0, 176.0, 128.0],
    cloud: [255.0, 255.0, 255.0],
    sun: [255.0, 226.0, 112.0],
    sun_height: 0.17,
    glow: [255.0, 238.0, 170.0],
    glow_strength: 0.7,
    glint: [255.0, 240.0, 190.0],
    night: 0.0,
};

const DAWN: Light = Light {
    sky: [[132.0, 158.0, 212.0], [255.0, 200.0, 176.0]],
    sea: [[66.0, 108.0, 160.0], [186.0, 178.0, 192.0]],
    foam: [255.0, 240.0, 234.0],
    sand: [228.0, 192.0, 164.0],
    damp: [180.0, 142.0, 124.0],
    shadow: [184.0, 148.0, 126.0],
    cloud: [255.0, 218.0, 206.0],
    sun: [255.0, 214.0, 130.0],
    sun_height: 0.33,
    glow: [255.0, 212.0, 150.0],
    glow_strength: 0.8,
    glint: [255.0, 214.0, 170.0],
    night: 0.0,
};

const DUSK: Light = Light {
    sky: [[84.0, 78.0, 146.0], [255.0, 154.0, 96.0]],
    sea: [[58.0, 72.0, 128.0], [200.0, 128.0, 122.0]],
    foam: [255.0, 226.0, 208.0],
    sand: [210.0, 160.0, 128.0],
    damp: [160.0, 112.0, 98.0],
    shadow: [162.0, 116.0, 98.0],
    cloud: [228.0, 134.0, 136.0],
    sun: [255.0, 120.0, 64.0],
    sun_height: 0.33,
    glow: [255.0, 176.0, 96.0],
    glow_strength: 0.85,
    glint: [255.0, 184.0, 112.0],
    night: 0.0,
};

/// Bright enough that a dark pet stands out from it.
const NIGHT: Light = Light {
    sky: [[20.0, 27.0, 66.0], [58.0, 74.0, 128.0]],
    sea: [[30.0, 54.0, 106.0], [54.0, 94.0, 136.0]],
    foam: [172.0, 190.0, 218.0],
    sand: [100.0, 100.0, 132.0],
    damp: [74.0, 76.0, 110.0],
    shadow: [68.0, 68.0, 100.0],
    cloud: [64.0, 74.0, 116.0],
    sun: [255.0, 110.0, 60.0],
    sun_height: 0.55,
    glow: [255.0, 160.0, 100.0],
    glow_strength: 0.0,
    glint: [214.0, 224.0, 240.0],
    night: 1.0,
};

/// When the beach looks exactly like this. In between, it changes from one to the next. The same hours all
/// year, because Buddy does not know where it is.
const SCHEDULE: [(u16, Light); 6] = [
    (5 * 60, NIGHT),
    (6 * 60 + 30, DAWN),
    (8 * 60, DAYLIGHT),
    (17 * 60 + 30, DAYLIGHT),
    (19 * 60, DUSK),
    (20 * 60 + 30, NIGHT),
];

impl Light {
    pub fn at(TimeOfDay(minute): TimeOfDay) -> Self {
        let next = SCHEDULE.iter().position(|(start, _)| *start > minute);
        // Before the first and after the last one, it is the same night.
        let Some(next) = next.filter(|next| *next > 0) else {
            return NIGHT;
        };
        let ((start, from), (end, to)) = (SCHEDULE[next - 1], SCHEDULE[next]);
        let part = f32::from(minute - start) / f32::from(end - start);
        // Slow at both ends.
        from.toward(&to, part * part * (3.0 - 2.0 * part))
    }

    fn toward(&self, other: &Self, part: f32) -> Self {
        let color = |of: fn(&Self) -> Rgb| mix(of(self), of(other), part);
        let number = |of: fn(&Self) -> f32| of(self) + (of(other) - of(self)) * part;
        Self {
            sky: [color(|l| l.sky[0]), color(|l| l.sky[1])],
            sea: [color(|l| l.sea[0]), color(|l| l.sea[1])],
            foam: color(|l| l.foam),
            sand: color(|l| l.sand),
            damp: color(|l| l.damp),
            shadow: color(|l| l.shadow),
            cloud: color(|l| l.cloud),
            sun: color(|l| l.sun),
            sun_height: number(|l| l.sun_height),
            glow: color(|l| l.glow),
            glow_strength: number(|l| l.glow_strength),
            glint: color(|l| l.glint),
            night: number(|l| l.night),
        }
    }
}

pub fn mix(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount)
}

/// How well two colors can be told apart, from 1 to 21, as the accessibility guidelines for the web count it.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let luminance = |c: Rgb| {
        let [r, g, b] = c.map(|v| {
            let v = v.clamp(0.0, 255.0) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (luminance(a), luminance(b));
    a.max(b) / a.min(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u16, minute: u16) -> Light {
        Light::at(TimeOfDay(hour * 60 + minute))
    }

    #[test]
    fn each_part_of_the_day_has_its_hours() {
        for (hour, minute, light) in [
            (0, 0, NIGHT),
            (4, 59, NIGHT),
            (5, 0, NIGHT),
            (6, 30, DAWN),
            (8, 0, DAYLIGHT),
            (12, 0, DAYLIGHT),
            (17, 30, DAYLIGHT),
            (19, 0, DUSK),
            (20, 30, NIGHT),
            (23, 59, NIGHT),
        ] {
            assert_eq!(at(hour, minute), light, "{hour}:{minute:02}");
        }
        // It is on its way right after one and right before the next.
        for (hour, minute) in [
            (5, 2),
            (6, 28),
            (6, 32),
            (7, 58),
            (17, 32),
            (18, 58),
            (19, 2),
            (20, 28),
        ] {
            let light = at(hour, minute);
            assert!(
                [NIGHT, DAWN, DAYLIGHT, DUSK].iter().all(|l| *l != light),
                "{hour}:{minute}"
            );
        }
    }

    #[test]
    fn nothing_jumps_from_one_minute_to_the_next() {
        for minute in 0..DAY {
            let (now, next) = (TimeOfDay(minute), TimeOfDay::from_minutes(minute + 1));
            let (now, next) = (Light::at(now), Light::at(next));
            let colors = |l: Light| {
                let [top, low] = l.sky;
                let [far, near] = l.sea;
                [
                    top, low, far, near, l.foam, l.sand, l.damp, l.shadow, l.cloud, l.sun, l.glint,
                ]
            };
            for (a, b) in colors(now)
                .iter()
                .flatten()
                .zip(colors(next).iter().flatten())
            {
                assert!((a - b).abs() < 4.0, "{a} {b} after {minute}");
            }
            assert!((now.sun_height - next.sun_height).abs() < 0.01);
            assert!((now.night - next.night).abs() < 0.02);
        }
    }

    #[test]
    fn the_sun_is_gone_before_the_sky_is_dark() {
        for minute in 0..DAY {
            let light = Light::at(TimeOfDay(minute));
            assert!(light.night < 1.0 || light.sun_height > 0.5);
            assert!(light.night == 0.0 || light.sun_height > 0.33);
        }
    }

    #[test]
    fn a_time_is_read_or_refused() {
        for (text, minutes) in [
            ("00:00", 0),
            ("6:30", 390),
            ("21:05", 1265),
            ("23:59", 1439),
        ] {
            assert_eq!(TimeOfDay::parse(text), Some(TimeOfDay(minutes)));
        }
        for text in [
            "", "24:00", "12:60", "noon", "12", "+1:00", "12:00:00", " 1:00", ":", "012:00",
        ] {
            assert_eq!(TimeOfDay::parse(text), None, "{text}");
        }
        assert_eq!(TimeOfDay::from_minutes(DAY), TimeOfDay(0));
    }

    #[test]
    fn contrast_is_that_of_the_guidelines() {
        assert!((contrast([0.0; 3], [255.0; 3]) - 21.0).abs() < 0.01);
        assert!((contrast([255.0; 3], [118.0; 3]) - 4.54).abs() < 0.01);
        assert_eq!(contrast([9.0; 3], [9.0; 3]), 1.0);
    }
}
