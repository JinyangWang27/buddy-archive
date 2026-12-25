//! How each species looks. One letter is one pixel, see `Look::color` for the keys.

use clap::ValueEnum;

type Rgb = [f32; 3];

/// One species for each of the five elements.
#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Species {
    /// Metal: a little bell with a golden ring
    Glint,
    /// Wood: a seedling with a leaf
    #[default]
    Sprout,
    /// Water: a droplet with a curl
    Ripple,
    /// Fire: a warm coal with a flame
    Ember,
    /// Earth: a stone balancing smaller stones
    Pebble,
}

pub struct Look {
    /// What sits on the head and moves in the wind.
    pub top: [&'static str; 5],
    /// Row 3 must be plain, breathing out hides it.
    pub body: [&'static str; 11],
    /// Lying down with closed eyes, with what sits on the head.
    pub nap: [&'static str; 10],
    /// Columns the top leans per row in full wind.
    pub sway: f32,
    skin: Rgb,
    belly: Rgb,
    feet: Rgb,
    top_main: Rgb,
    top_light: Rgb,
}

impl Look {
    pub fn color(&self, key: u8, peeking: bool) -> Option<Rgb> {
        const EYES: Rgb = [44.0, 62.0, 58.0];
        match key {
            b'G' => Some(self.skin),
            b'C' => Some(self.belly),
            b'D' => Some(self.feet),
            b'T' => Some(self.top_main),
            b'L' => Some(self.top_light),
            b'P' => Some([246.0, 168.0, 160.0]),
            b'K' => Some(EYES),
            b'o' => Some(if peeking { EYES } else { self.skin }),
            _ => None,
        }
    }
}

impl Species {
    /// Its name on the command line and in the logs. It must never change.
    pub fn key(self) -> String {
        self.to_possible_value()
            .map_or_else(String::new, |value| value.get_name().into())
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::from_str(key, false).ok()
    }

    pub fn look(self) -> &'static Look {
        match self {
            Self::Glint => &GLINT,
            Self::Sprout => &SPROUT,
            Self::Ripple => &RIPPLE,
            Self::Ember => &EMBER,
            Self::Pebble => &PEBBLE,
        }
    }
}

const GLINT: Look = Look {
    top: [
        "................",
        ".......TT.......",
        "......L..T......",
        "......T..T......",
        ".......TT.......",
    ],
    body: [
        ".....GGGGGG.....",
        "....GCCGGGGG....",
        "...GGCGGGGGGG...",
        "...GGGGGGGGGG...",
        "..GGooGGGGooGG..",
        "..GGKKGGGGKKGG..",
        "..PPGGKGGKGGPP..",
        "..GGGGGKKGGGGG..",
        ".GGGGGGGGGGGGGG.",
        "TTTTTTTTTTTTTTTT",
        "...DDD....DDD...",
    ],
    nap: [
        "................",
        "......TT........",
        ".....T..T.......",
        "......TT........",
        "....GGGGGGGG....",
        "...GCCGGGGGGG...",
        "..GGCGGGGGGGGG..",
        "..GKKKGGGGKKKG..",
        "..PPGGGKKGGGPP..",
        "TTTTTTTTTTTTTTTT",
    ],
    sway: 0.3,
    skin: [198.0, 208.0, 224.0],
    belly: [248.0, 252.0, 255.0],
    feet: [136.0, 148.0, 172.0],
    top_main: [226.0, 170.0, 48.0],
    top_light: [255.0, 236.0, 150.0],
};

const SPROUT: Look = Look {
    top: [
        "........TTTT....",
        "......T.TTT.....",
        ".......T........",
        ".......T........",
        ".......T........",
    ],
    body: [
        ".....GGGGGG.....",
        "...GGGGGGGGGG...",
        "..GGGGGGGGGGGG..",
        ".GGGGGGGGGGGGGG.",
        ".GGGooGGGGooGGG.",
        ".GGGKKGGGGKKGGG.",
        "GGPPGGKGGKGGPPGG",
        "GGGGGGGKKGGGGGGG",
        "GGGGCCCCCCCCGGGG",
        ".GGGCCCCCCCCGGG.",
        "..DDDD....DDDD..",
    ],
    nap: [
        "...TTTT.........",
        "..TTTTTT........",
        "......TT........",
        "....GGGGGGGG....",
        "..GGGGGGGGGGGG..",
        ".GGGGGGGGGGGGGG.",
        "GGGKKKGGGGKKKGGG",
        "GPPGGGGKKGGGGPPG",
        "GGGCCCCCCCCCCGGG",
        ".GGCCCCCCCCCCGG.",
    ],
    sway: 0.6,
    skin: [142.0, 208.0, 128.0],
    belly: [234.0, 244.0, 204.0],
    feet: [104.0, 172.0, 98.0],
    top_main: [70.0, 160.0, 80.0],
    top_light: [70.0, 160.0, 80.0],
};

const RIPPLE: Look = Look {
    top: [
        "........TTT.....",
        ".......TL..T....",
        ".......T..T.....",
        ".......TT.......",
        ".......TT.......",
    ],
    body: [
        "......GGGG......",
        ".....GGGGGG.....",
        "...GGGGGGGGGG...",
        "..GGGGGGGGGGGG..",
        ".GGGooGGGGooGGG.",
        ".GGGKKGGGGKKGGG.",
        "GGPPGGKGGKGGPPGG",
        "GGGGGGGKKGGGGGGG",
        "GGGGCCCCCCCCGGGG",
        ".GGGCCCCCCCCGGG.",
        "...DDDDDDDDDD...",
    ],
    nap: [
        "................",
        "......TTT.......",
        ".....TL..T......",
        ".....TT.........",
        "....GGGGGGGG....",
        "..GGGGGGGGGGGG..",
        ".GGKKKGGGGKKKGG.",
        "GPPGGGGKKGGGGPPG",
        "GGGCCCCCCCCCCGGG",
        "DDDDDDDDDDDDDDDD",
    ],
    sway: 0.4,
    skin: [122.0, 168.0, 246.0],
    belly: [214.0, 234.0, 255.0],
    feet: [84.0, 124.0, 214.0],
    top_main: [122.0, 168.0, 246.0],
    top_light: [230.0, 244.0, 255.0],
};

const EMBER: Look = Look {
    top: [
        "........T.......",
        ".......TT.......",
        "......TLTT......",
        ".....TTLLTT.....",
        ".....TLLLLT.....",
    ],
    body: [
        ".....GGGGGG.....",
        "....GGGGGGGG....",
        "...GGGGGGGGGG...",
        "..GGGGGGGGGGGG..",
        "..GGooGGGGooGG..",
        ".GGGKKGGGGKKGGG.",
        ".GPPGGKGGKGGPPG.",
        ".GGGGGGKKGGGGGG.",
        ".GGGCCCCCCCCGGG.",
        "..GGCCCCCCCCGG..",
        "...DDD....DDD...",
    ],
    nap: [
        "................",
        "................",
        ".......T........",
        "......TLT.......",
        ".....TLLLT......",
        "...GGGGGGGGGG...",
        "..GGGGGGGGGGGG..",
        ".GGKKKGGGGKKKGG.",
        "GPPGGGGKKGGGGPPG",
        ".GGCCCCCCCCCCGG.",
    ],
    sway: 0.4,
    skin: [240.0, 132.0, 78.0],
    belly: [255.0, 218.0, 150.0],
    feet: [186.0, 82.0, 56.0],
    top_main: [234.0, 84.0, 48.0],
    top_light: [255.0, 214.0, 92.0],
};

const PEBBLE: Look = Look {
    top: [
        "................",
        ".......LL.......",
        "......TTTT......",
        ".....LLLLL......",
        "....TTTTTTTT....",
    ],
    body: [
        "....GGGGGGG.....",
        "..GGGGGGGGGGG...",
        ".GGGGGGGGGGGGG..",
        ".GGGGGGGGGGGGGG.",
        ".GGGooGGGGooGGG.",
        "GGGGKKGGGGKKGGGG",
        "GGPPGGKGGKGGPPGG",
        "GGGGGGGKKGGGGGGG",
        "GGGGCCCCCCCCGGGG",
        "GGGGCCCCCCCCGGGG",
        ".DDDD......DDDD.",
    ],
    nap: [
        "................",
        "................",
        ".......LL.......",
        "....TTTTTTTT....",
        "...GGGGGGGGG....",
        ".GGGGGGGGGGGGGG.",
        "GGGKKKGGGGKKKGGG",
        "GPPGGGGKKGGGGPPG",
        "GGGCCCCCCCCCCGGG",
        "GGGGGGGGGGGGGGGG",
    ],
    sway: 0.2,
    skin: [178.0, 134.0, 100.0],
    belly: [226.0, 196.0, 160.0],
    feet: [128.0, 92.0, 70.0],
    top_main: [122.0, 116.0, 116.0],
    top_light: [196.0, 188.0, 180.0],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_in_the_logs_stay_as_they_are() {
        let keys = Species::value_variants()
            .iter()
            .map(|species| species.key());
        let expected = ["glint", "sprout", "ripple", "ember", "pebble"];
        assert!(keys.eq(expected));
        for key in expected {
            assert_eq!(Species::from_key(key).unwrap().key(), key);
        }
    }

    #[test]
    fn every_picture_is_complete() {
        for species in Species::value_variants() {
            let look = species.look();
            for row in look.top.iter().chain(&look.body).chain(&look.nap) {
                assert_eq!(row.len(), 16, "{species:?}: {row}");
                for key in row.bytes().filter(|&key| key != b'.') {
                    assert!(look.color(key, true).is_some(), "{species:?}: {row}");
                }
            }
        }
    }
}
