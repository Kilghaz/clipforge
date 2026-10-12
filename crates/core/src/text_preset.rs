//! Ready-made text blocks for the text gallery (#16): a look, a place in
//! the frame, an entrance and an exit and a default length. A block is data;
//! a text made from it is an independent copy, and applying a block to a
//! text replaces the look and keeps the wording and timing.
//!
//! Names and sample wording are user-facing and live in the UI
//! (`Strings.text-blocks`), in the order of [`presets`], matched by `key`.

use crate::text::{TextAlign, TextAnimation, TextItem, TextMotion, TextStyle};
use crate::time::Ticks;

/// Heading a block is shown under.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PresetCategory {
    Titles,
    Captions,
    LowerThirds,
    Credits,
    Effects,
}

impl PresetCategory {
    /// Gallery order.
    pub const ALL: [PresetCategory; 5] = [
        PresetCategory::Titles,
        PresetCategory::Captions,
        PresetCategory::LowerThirds,
        PresetCategory::Credits,
        PresetCategory::Effects,
    ];

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
}

/// One gallery block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextPreset {
    /// Stable identifier (matches the UI's string table).
    pub key: &'static str,
    pub category: PresetCategory,
    pub style: TextStyle,
    /// Centre and width of the text box in frame units (see `TextItem`).
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub enter: TextAnimation,
    pub exit: TextAnimation,
    /// Length of a text added from the block.
    pub duration: Ticks,
}

impl TextPreset {
    /// A new text with this block's look and `wording`, starting at
    /// `start`, in lane 0 and without an anchor (the caller places it).
    #[must_use]
    pub fn text(&self, wording: &str, start: Ticks) -> TextItem {
        let mut item = TextItem::new(wording, start, self.duration);
        self.restyle(&mut item);
        item
    }

    /// `item` with this block's look, position and animations; its wording,
    /// identity, start, length, lane and anchor stay.
    #[must_use]
    pub fn apply_to(&self, item: &TextItem) -> TextItem {
        let mut out = item.clone();
        self.restyle(&mut out);
        out
    }

    fn restyle(&self, item: &mut TextItem) {
        item.style = self.style.clone();
        (item.x, item.y, item.width) = (self.x, self.y, self.width);
        (item.enter, item.exit) = (self.enter, self.exit);
    }
}

const INTER: &str = "Inter Variable";
const MONTSERRAT: &str = "Montserrat";
const PLAYFAIR: &str = "Playfair Display";
const BEBAS: &str = "Bebas Neue";
const DANCING: &str = "Dancing Script";
const CAVEAT: &str = "Caveat";

const WHITE: [u8; 4] = [255, 255, 255, 255];
const INK: [u8; 4] = [20, 20, 22, 255];
const YELLOW: [u8; 4] = [255, 214, 10, 255];
const ORANGE: [u8; 4] = [255, 146, 48, 255];
const PINK: [u8; 4] = [255, 105, 180, 255];
const DARK_BOX: [u8; 4] = [0, 0, 0, 170];

fn anim(kind: TextMotion, millis: i64) -> TextAnimation {
    TextAnimation {
        kind,
        duration: Ticks::from_millis(millis),
    }
}

fn style(font: &str, points: u16, color: [u8; 4]) -> TextStyle {
    TextStyle {
        font: font.to_owned(),
        points,
        color,
        ..TextStyle::default()
    }
}

/// Builder for the table below.
struct P(TextPreset);

impl P {
    fn new(key: &'static str, category: PresetCategory, style: TextStyle) -> P {
        P(TextPreset {
            key,
            category,
            style,
            x: 5000,
            y: 5000,
            width: 8000,
            enter: TextAnimation::default(),
            exit: TextAnimation::default(),
            duration: Ticks::from_seconds(4),
        })
    }
    fn at(mut self, x: i32, y: i32, width: i32) -> P {
        (self.0.x, self.0.y, self.0.width) = (x, y, width);
        self
    }
    fn motion(mut self, enter: TextAnimation, exit: TextAnimation) -> P {
        (self.0.enter, self.0.exit) = (enter, exit);
        self
    }
    fn seconds(mut self, s: i64) -> P {
        self.0.duration = Ticks::from_seconds(s);
        self
    }
    fn bold(mut self) -> P {
        self.0.style.bold = true;
        self
    }
    fn italic(mut self) -> P {
        self.0.style.italic = true;
        self
    }
    fn left(mut self) -> P {
        self.0.style.align = TextAlign::Left;
        self
    }
    fn boxed(mut self, colour: [u8; 4]) -> P {
        self.0.style.background = Some(colour);
        self
    }
    fn no_shadow(mut self) -> P {
        self.0.style.shadow = false;
        self
    }
}

/// Lower thirds: a box from 6 % of the width, in the lower third.
const LT_WIDTH: i32 = 4800;
const LT_X: i32 = 600 + LT_WIDTH / 2;
const LT_Y: i32 = 8000;
/// Captions sit above the bottom safe margin.
const CAPTION_Y: i32 = 8600;

/// Every gallery block in gallery order (grouped by category).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn presets() -> Vec<TextPreset> {
    use PresetCategory::{Captions, Credits, Effects, LowerThirds, Titles};
    use TextMotion as M;
    vec![
        // Titles
        P::new("big-title", Titles, style(BEBAS, 180, WHITE))
            .motion(anim(M::Pop, 600), anim(M::Fade, 400)),
        P::new("elegant-title", Titles, style(PLAYFAIR, 110, WHITE))
            .italic()
            .motion(anim(M::LetterByLetter, 1200), anim(M::Fade, 600))
            .seconds(5),
        P::new("bold-title", Titles, style(MONTSERRAT, 120, YELLOW))
            .bold()
            .motion(anim(M::Bounce, 900), anim(M::Zoom, 400)),
        P::new("script-title", Titles, style(DANCING, 150, WHITE))
            .motion(anim(M::Blur, 900), anim(M::Blur, 600))
            .seconds(5),
        // Captions
        P::new("simple-caption", Captions, style(INTER, 52, WHITE))
            .at(5000, CAPTION_Y, 8000)
            .motion(anim(M::Fade, 300), anim(M::Fade, 300)),
        P::new("boxed-caption", Captions, style(INTER, 46, WHITE))
            .at(5000, CAPTION_Y, 8000)
            .boxed(DARK_BOX)
            .no_shadow()
            .motion(anim(M::WordByWord, 900), anim(M::Fade, 300)),
        P::new("typewriter-caption", Captions, style(INTER, 48, WHITE))
            .at(5000, CAPTION_Y, 8000)
            .motion(anim(M::Typewriter, 1500), anim(M::Fade, 300))
            .seconds(5),
        P::new("handwritten-note", Captions, style(CAVEAT, 80, INK))
            .at(5000, 8400, 7000)
            .boxed([255, 255, 255, 230])
            .no_shadow()
            .motion(anim(M::Rise, 500), anim(M::Fade, 400)),
        // Lower thirds
        P::new(
            "name-lower-third",
            LowerThirds,
            style(MONTSERRAT, 52, WHITE),
        )
        .at(LT_X, LT_Y, LT_WIDTH)
        .bold()
        .left()
        .boxed([64, 156, 255, 230])
        .no_shadow()
        .motion(anim(M::SlideRight, 500), anim(M::SlideLeft, 400))
        .seconds(5),
        P::new("clean-lower-third", LowerThirds, style(INTER, 48, WHITE))
            .at(LT_X, LT_Y, LT_WIDTH)
            .left()
            .motion(anim(M::LineByLine, 800), anim(M::Fade, 400))
            .seconds(5),
        P::new("marker-lower-third", LowerThirds, style(BEBAS, 72, INK))
            .at(LT_X, LT_Y, LT_WIDTH)
            .left()
            .boxed(YELLOW)
            .no_shadow()
            .motion(anim(M::WipeRight, 600), anim(M::WipeLeft, 400))
            .seconds(5),
        // Credits
        P::new("credits", Credits, style(INTER, 48, WHITE))
            .motion(anim(M::LineByLine, 1500), anim(M::Fade, 600))
            .seconds(6),
        P::new("the-end", Credits, style(PLAYFAIR, 130, WHITE))
            .motion(anim(M::Fade, 1200), anim(M::Fade, 1200))
            .seconds(5),
        P::new("thank-you", Credits, style(DANCING, 130, WHITE))
            .motion(anim(M::Rise, 800), anim(M::Fade, 800))
            .seconds(5),
        // Effects
        P::new("glitch", Effects, style(BEBAS, 170, WHITE))
            .motion(anim(M::Glitch, 800), anim(M::Glitch, 600)),
        P::new("neon", Effects, style(MONTSERRAT, 110, PINK))
            .bold()
            .motion(anim(M::Flicker, 900), anim(M::Flicker, 500)),
        P::new("letter-pop", Effects, style(MONTSERRAT, 110, WHITE))
            .bold()
            .motion(anim(M::LetterPop, 900), anim(M::Pop, 400)),
        P::new("spin", Effects, style(BEBAS, 150, ORANGE))
            .motion(anim(M::Spin, 700), anim(M::ZoomOut, 400)),
        P::new("stretch", Effects, style(INTER, 110, WHITE))
            .bold()
            .motion(anim(M::Stretch, 700), anim(M::Drop, 500)),
    ]
    .into_iter()
    .map(|p| p.0)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{BUNDLED_FONTS, TextAnchor};
    use crate::{ClipId, Command, History, Project};

    #[test]
    fn at_least_fifteen_blocks_in_every_category_in_order() {
        let all = presets();
        assert!(all.len() >= 15);
        for c in PresetCategory::ALL {
            assert!(all.iter().any(|p| p.category == c), "{c:?} is empty");
        }
        // Grouped: categories never come back.
        let order: Vec<usize> = all.iter().map(|p| p.category.index()).collect();
        assert!(order.windows(2).all(|w| w[0] <= w[1]), "{order:?}");
        let mut keys: Vec<&str> = all.iter().map(|p| p.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all.len(), "keys are unique");
    }

    #[test]
    fn blocks_use_bundled_fonts_and_valid_values() {
        for p in presets() {
            assert!(BUNDLED_FONTS.contains(&p.style.font.as_str()), "{}", p.key);
            let item = p.text("Sample", Ticks::ZERO);
            assert_eq!(item.validate(), Ok(()), "{}", p.key);
            // Entrance and exit fit into the default length.
            assert!(
                p.enter.duration + p.exit.duration <= p.duration,
                "{}",
                p.key
            );
        }
    }

    #[test]
    fn blocks_use_the_new_motions_too() {
        let kinds: Vec<TextMotion> = presets().iter().map(|p| p.enter.kind).collect();
        for m in [
            TextMotion::Typewriter,
            TextMotion::Pop,
            TextMotion::Glitch,
            TextMotion::LetterPop,
            TextMotion::LineByLine,
            TextMotion::Fade,
        ] {
            assert!(kinds.contains(&m), "{m:?}");
        }
    }

    #[test]
    fn block_to_text_takes_the_look() {
        let p = &presets()[2];
        let t = p.text("Hello", Ticks::from_seconds(3));
        assert_eq!(t.text, "Hello");
        assert_eq!(t.start, Ticks::from_seconds(3));
        assert_eq!(t.duration, p.duration);
        assert_eq!(t.style, p.style);
        assert_eq!((t.x, t.y, t.width), (p.x, p.y, p.width));
        assert_eq!((t.enter, t.exit), (p.enter, p.exit));
        assert_eq!((t.lane, t.anchor), (0, None));
    }

    fn placed() -> TextItem {
        let mut t = TextItem::new("Keep me", Ticks::from_seconds(7), Ticks::from_seconds(2));
        t.lane = 3;
        t.anchor = Some(TextAnchor {
            clip: ClipId::new(),
            offset: Ticks::from_millis(250),
        });
        t
    }

    #[test]
    fn apply_keeps_wording_timing_lane_anchor() {
        let before = placed();
        for p in presets() {
            let after = p.apply_to(&before);
            assert_eq!(after.id, before.id);
            assert_eq!(after.text, before.text);
            assert_eq!(
                (after.start, after.duration),
                (before.start, before.duration)
            );
            assert_eq!((after.lane, after.anchor), (before.lane, before.anchor));
        }
    }

    #[test]
    fn apply_takes_look_position_animations() {
        let p = presets()
            .into_iter()
            .find(|p| p.key == "name-lower-third")
            .unwrap();
        let after = p.apply_to(&placed());
        assert_eq!(after.style, p.style);
        assert_eq!((after.x, after.y, after.width), (p.x, p.y, p.width));
        assert_eq!((after.enter, after.exit), (p.enter, p.exit));
    }

    #[test]
    fn added_text_is_independent_of_the_block() {
        let mut project = Project::new();
        let mut history = History::new();
        let before = presets();
        let item = before[0].text("Mine", Ticks::ZERO);
        history
            .apply(
                &mut project,
                Command::InsertTexts {
                    entries: vec![(0, item)],
                },
            )
            .unwrap();
        let mut edited = project.texts[0].clone();
        edited.style.points = 20;
        edited.x = 100;
        edited.enter.kind = TextMotion::Cut;
        history
            .apply(
                &mut project,
                Command::SetTexts {
                    entries: vec![(0, edited)],
                },
            )
            .unwrap();
        assert_eq!(presets(), before, "the gallery never changes");
    }
}
