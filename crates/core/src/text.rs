//! Text on its own track above the clips: titles, captions and labels that
//! sit anywhere in time and anywhere in the frame, independent of clips.
//!
//! Geometry is stored as integer fractions of the frame (1/10 000) so the
//! model stays `Eq`/`Hash` and a text looks the same at every resolution.
//! Items later in `Project::texts` are drawn on top.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::time::Ticks;

/// Fractions of the frame are stored in these units (10 000 = whole frame).
pub const FRAME_UNITS: i32 = 10_000;

/// Identity of a text item. Survives moves and undo.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TextId(Uuid);

impl TextId {
    #[must_use]
    pub fn new() -> Self {
        TextId(Uuid::new_v4())
    }
}

impl Default for TextId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for TextId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

/// Font family used when none is chosen (bundled, so always available).
pub const DEFAULT_FONT: &str = "Inter Variable";

/// Fonts that ship with the app (SIL Open Font License); every machine has
/// them, so a project using only these looks the same everywhere.
pub const BUNDLED_FONTS: [&str; 6] = [
    "Inter Variable",
    "Montserrat",
    "Playfair Display",
    "Bebas Neue",
    "Dancing Script",
    "Caveat",
];

fn default_font() -> String {
    DEFAULT_FONT.to_owned()
}

/// Reads a font family, accepting the identifiers of the first text-track
/// format (`"playfair_display"` …) as the family names they stood for.
fn font_family<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let name = String::deserialize(d)?;
    Ok(match name.as_str() {
        "inter" => "Inter Variable",
        "montserrat" => "Montserrat",
        "playfair_display" => "Playfair Display",
        "bebas_neue" => "Bebas Neue",
        "dancing_script" => "Dancing Script",
        "caveat" => "Caveat",
        other => other,
    }
    .to_owned())
}

/// Horizontal alignment of the lines inside the text box.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl TextAlign {
    pub const ALL: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(1)
    }

    #[must_use]
    pub fn from_index(index: usize) -> TextAlign {
        Self::ALL.get(index).copied().unwrap_or_default()
    }
}

/// How a text looks.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextStyle {
    /// Font family name: a bundled font or one installed on this machine.
    /// A missing family falls back to the default font.
    #[serde(default = "default_font", deserialize_with = "font_family")]
    pub font: String,
    /// Font size in points on a 1080-line frame (scaled with the frame's
    /// short side, so 64 pt is the same share of a 4K or a portrait frame).
    #[serde(default = "default_points")]
    pub points: u16,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    /// Straight-alpha RGBA.
    #[serde(default = "white")]
    pub color: [u8; 4],
    #[serde(default)]
    pub align: TextAlign,
    /// A box behind the text (straight-alpha RGBA), or none.
    #[serde(default)]
    pub background: Option<[u8; 4]>,
    /// Soft drop shadow for legibility over pictures.
    #[serde(default = "yes")]
    pub shadow: bool,
}

fn default_points() -> u16 {
    TextStyle::DEFAULT_POINTS
}

fn white() -> [u8; 4] {
    [255, 255, 255, 255]
}

fn yes() -> bool {
    true
}

impl TextStyle {
    pub const DEFAULT_POINTS: u16 = 64;
    pub const MIN_POINTS: u16 = 8;
    pub const MAX_POINTS: u16 = 400;
    /// Frame height the point size refers to.
    pub const REFERENCE_LINES: u16 = 1080;
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font: default_font(),
            points: Self::DEFAULT_POINTS,
            bold: false,
            italic: false,
            underline: false,
            color: white(),
            align: TextAlign::Center,
            background: None,
            shadow: true,
        }
    }
}

/// How a text appears or disappears; the same movements as clip
/// transitions, applied to the text alone.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextMotion {
    /// Appears / disappears at once.
    Cut,
    #[default]
    Fade,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    Zoom,
    // Whole block (added with the text gallery; names are file format).
    /// Starts large and shrinks to its size (the other way round from
    /// `Zoom`).
    ZoomOut,
    /// Grows from nothing past its size and settles.
    Pop,
    /// Drops in from above and bounces twice.
    Bounce,
    /// Falls a short way from above.
    Drop,
    /// Comes up a short way from below.
    Rise,
    /// One full turn while growing.
    Spin,
    /// Squeezed in from wide with an elastic overshoot.
    Stretch,
    /// Sharpens from a blur.
    Blur,
    /// Flickers on and off, then stays on.
    Flicker,
    /// Split colour channels and jumping slices, then settles.
    Glitch,
    // Letter, word or line at a time, staggered over the duration.
    /// Letters appear one by one, no fade.
    Typewriter,
    /// Letters fade in one after another with a slight rise.
    LetterByLetter,
    /// Letters pop one after another like a wave.
    LetterPop,
    /// Words fade in one after another.
    WordByWord,
    /// Lines slide up into view from under each line.
    LineByLine,
}

impl TextMotion {
    /// Inspector order (the list index): the motions from before keep their
    /// places, then whole-block motions, then the letter / word / line ones.
    pub const ALL: [TextMotion; 26] = [
        TextMotion::Cut,
        TextMotion::Fade,
        TextMotion::SlideLeft,
        TextMotion::SlideRight,
        TextMotion::SlideUp,
        TextMotion::SlideDown,
        TextMotion::WipeLeft,
        TextMotion::WipeRight,
        TextMotion::WipeUp,
        TextMotion::WipeDown,
        TextMotion::Zoom,
        TextMotion::ZoomOut,
        TextMotion::Pop,
        TextMotion::Bounce,
        TextMotion::Drop,
        TextMotion::Rise,
        TextMotion::Spin,
        TextMotion::Stretch,
        TextMotion::Blur,
        TextMotion::Flicker,
        TextMotion::Glitch,
        TextMotion::Typewriter,
        TextMotion::LetterByLetter,
        TextMotion::LetterPop,
        TextMotion::WordByWord,
        TextMotion::LineByLine,
    ];

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }

    #[must_use]
    pub fn from_index(index: usize) -> TextMotion {
        Self::ALL.get(index).copied().unwrap_or(TextMotion::Cut)
    }
}

/// An appearance or disappearance and how long it takes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextAnimation {
    pub kind: TextMotion,
    pub duration: Ticks,
}

impl Default for TextAnimation {
    fn default() -> Self {
        TextAnimation {
            kind: TextMotion::Fade,
            duration: Ticks::from_millis(500),
        }
    }
}

/// The clip a text belongs to (the one under most of its time): the text
/// starts `offset` after the clip's time origin (its start; for a video the
/// start of its source, so trimming the front keeps captions on their
/// frames). Clip edits move anchored texts with their clip; moving a text
/// anchors it anew.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextAnchor {
    pub clip: crate::project::ClipId,
    pub offset: Ticks,
}

/// One text on the text track.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextItem {
    pub id: TextId,
    /// Line breaks are kept.
    pub text: String,
    /// Timeline position.
    pub start: Ticks,
    pub duration: Ticks,
    /// Centre of the text box, in 1/10 000 of the frame width / height.
    pub x: i32,
    pub y: i32,
    /// Width of the text box (lines wrap inside), 1/10 000 of frame width.
    pub width: i32,
    #[serde(default)]
    pub style: TextStyle,
    #[serde(default)]
    pub enter: TextAnimation,
    #[serde(default)]
    pub exit: TextAnimation,
    /// Row on the text track, 0 at the top. Texts in one lane never overlap
    /// in time; upper lanes are drawn on top.
    #[serde(default)]
    pub lane: u8,
    /// The clip the text follows; `None` over a gap or past the clips.
    /// Commands that get a text without an anchor give it one.
    /// Always written (`null` when free), so files from before anchors
    /// can be told apart and migrated.
    #[serde(default)]
    pub anchor: Option<TextAnchor>,
}

/// Lanes on the text track at most.
pub const MAX_LANES: u8 = 8;

/// Whether `lane` is free over `start..end`, ignoring the texts at `except`.
#[must_use]
pub fn lane_free(texts: &[TextItem], lane: u8, start: Ticks, end: Ticks, except: &[usize]) -> bool {
    texts
        .iter()
        .enumerate()
        .filter(|(i, t)| t.lane == lane && !except.contains(i))
        .all(|(_, t)| t.end() <= start || t.start >= end)
}

/// The first lane free over `start..end` (a new one below the others if
/// none is; the last allowed lane when all are taken).
#[must_use]
pub fn first_free_lane(texts: &[TextItem], start: Ticks, end: Ticks) -> u8 {
    (0..MAX_LANES)
        .find(|l| lane_free(texts, *l, start, end, &[]))
        .unwrap_or(MAX_LANES - 1)
}

/// Gives every text a lane, in timeline order, each in the first lane that
/// is free (for projects written before lanes were stored).
pub fn assign_lanes(texts: &mut [TextItem]) {
    let mut order: Vec<usize> = (0..texts.len()).collect();
    order.sort_by_key(|&i| (texts[i].start, i));
    for t in texts.iter_mut() {
        t.lane = MAX_LANES; // not placed yet
    }
    for i in order {
        let (start, end) = (texts[i].start, texts[i].end());
        let lane = (0..MAX_LANES)
            .find(|l| lane_free(texts, *l, start, end, &[i]))
            .unwrap_or(MAX_LANES - 1);
        texts[i].lane = lane;
    }
}

/// Lane changes that close empty lanes: used lanes become 0, 1, 2, … in
/// their old order (every text keeps its order relative to the others, so
/// the paint order is unchanged). Returns `(index, text with its new lane)`
/// for every text whose lane changes, ascending by index; empty when the
/// lanes are already compact.
#[must_use]
pub fn compact_lanes(texts: &[TextItem]) -> Vec<(usize, TextItem)> {
    let used: std::collections::BTreeSet<u8> = texts.iter().map(|t| t.lane).collect();
    let used: Vec<u8> = used.into_iter().collect();
    texts
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let rank = used.iter().position(|l| *l == t.lane)?;
            let lane = u8::try_from(rank).ok()?;
            (lane != t.lane).then(|| {
                let mut moved = t.clone();
                moved.lane = lane;
                (i, moved)
            })
        })
        .collect()
}

/// Texts on screen at `t` in drawing order: lower lanes first, so the top
/// lane ends up on top; within a lane, track order.
#[must_use]
pub fn paint_order(texts: &[TextItem], t: Ticks) -> Vec<&TextItem> {
    let mut visible: Vec<&TextItem> = texts.iter().filter(|i| i.visible_at(t)).collect();
    visible.sort_by_key(|i| std::cmp::Reverse(i.lane));
    visible
}

impl TextItem {
    pub const MIN_DURATION: Ticks = Ticks::from_millis(200);
    pub const MIN_WIDTH: i32 = 500;

    /// A centred text with the default style.
    #[must_use]
    pub fn new(text: impl Into<String>, start: Ticks, duration: Ticks) -> TextItem {
        TextItem {
            id: TextId::new(),
            text: text.into(),
            start,
            duration,
            x: FRAME_UNITS / 2,
            y: FRAME_UNITS / 2,
            width: FRAME_UNITS * 8 / 10,
            style: TextStyle::default(),
            enter: TextAnimation::default(),
            exit: TextAnimation::default(),
            lane: 0,
            anchor: None,
        }
    }

    #[must_use]
    pub fn end(&self) -> Ticks {
        self.start + self.duration
    }

    /// Whether the item is on screen at `t`.
    #[must_use]
    pub fn visible_at(&self, t: Ticks) -> bool {
        t >= self.start && t < self.end()
    }

    /// Animation state at `t`: how far the entrance and the exit have come
    /// (`1` = fully shown). Each animation takes at most half the item.
    #[must_use]
    pub fn phase_at(&self, t: Ticks) -> TextPhase {
        let local = t - self.start;
        let half = self.duration / 2;
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let progress = |elapsed: Ticks, anim: TextAnimation| -> f32 {
            let d = anim.duration.min(half);
            if anim.kind == TextMotion::Cut || d <= Ticks::ZERO {
                1.0
            } else {
                (elapsed.flicks() as f64 / d.flicks() as f64).clamp(0.0, 1.0) as f32
            }
        };
        TextPhase {
            enter: (self.enter.kind, progress(local, self.enter)),
            exit: (self.exit.kind, progress(self.end() - t, self.exit)),
        }
    }

    /// Whether the item is shown in full at `t`: no entrance or exit is
    /// running, so it looks the same until one starts.
    #[must_use]
    pub fn is_still_at(&self, t: Ticks) -> bool {
        let phase = self.phase_at(t);
        phase.enter.1 >= 1.0 && phase.exit.1 >= 1.0
    }

    /// Checks value ranges.
    pub fn validate(&self) -> Result<(), String> {
        if self.duration < Self::MIN_DURATION {
            return Err("text is too short".to_owned());
        }
        if self.start < Ticks::ZERO {
            return Err("text starts before the show".to_owned());
        }
        if self.width < Self::MIN_WIDTH || self.width > FRAME_UNITS * 2 {
            return Err("text box width out of range".to_owned());
        }
        if !(TextStyle::MIN_POINTS..=TextStyle::MAX_POINTS).contains(&self.style.points) {
            return Err("font size out of range".to_owned());
        }
        if !self.start.in_span() || !self.duration.in_span() {
            return Err("text time out of range".to_owned());
        }
        if self.lane >= MAX_LANES {
            return Err("lane out of range".to_owned());
        }
        if !self.enter.duration.in_span() || !self.exit.duration.in_span() {
            return Err("animation out of range".to_owned());
        }
        if self.anchor.is_some_and(|a| {
            a.offset
                .flicks()
                .checked_abs()
                .is_none_or(|o| !Ticks::from_flicks(o).in_span())
        }) {
            return Err("anchor out of range".to_owned());
        }
        Ok(())
    }
}

/// Entrance and exit progress of a text at some instant (`1` = done / not
/// yet leaving).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TextPhase {
    pub enter: (TextMotion, f32),
    pub exit: (TextMotion, f32),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lanes_of(texts: &[TextItem]) -> Vec<u8> {
        texts.iter().map(|t| t.lane).collect()
    }

    fn apply(texts: &mut [TextItem], entries: Vec<(usize, TextItem)>) {
        for (i, t) in entries {
            texts[i] = t;
        }
    }

    #[test]
    fn compact_lanes_closes_a_gap_in_the_middle() {
        let texts = vec![at(0, 2, 0), at(0, 2, 2), at(5, 2, 2), at(0, 2, 3)];
        let moves = compact_lanes(&texts);
        assert_eq!(
            moves.iter().map(|(i, t)| (*i, t.lane)).collect::<Vec<_>>(),
            [(1, 1), (2, 1), (3, 2)]
        );
    }

    #[test]
    fn compact_lanes_moves_the_lowest_used_lane_to_zero() {
        let mut texts = vec![at(0, 2, 2), at(0, 2, 5)];
        let moves = compact_lanes(&texts);
        apply(&mut texts, moves);
        assert_eq!(lanes_of(&texts), [0, 1]);
    }

    #[test]
    fn compact_lanes_returns_nothing_when_lanes_are_compact() {
        assert!(compact_lanes(&[]).is_empty());
        assert!(compact_lanes(&[at(0, 2, 0), at(0, 2, 1), at(5, 1, 1)]).is_empty());
    }

    #[test]
    fn compact_lanes_keeps_the_paint_order() {
        let mut texts = vec![at(0, 9, 4), at(0, 9, 1), at(0, 9, 7), at(2, 3, 1)];
        let t = Ticks::from_seconds(3);
        let before: Vec<_> = paint_order(&texts, t).iter().map(|x| x.id).collect();
        let moves = compact_lanes(&texts);
        apply(&mut texts, moves);
        let after: Vec<_> = paint_order(&texts, t).iter().map(|x| x.id).collect();
        assert_eq!(before, after);
    }

    fn at(start: i64, len: i64, lane: u8) -> TextItem {
        let mut t = TextItem::new("t", Ticks::from_seconds(start), Ticks::from_seconds(len));
        t.lane = lane;
        t
    }

    #[test]
    fn lanes_are_assigned_like_the_old_rows_and_checked_for_room() {
        let mut texts = vec![at(0, 4, 0), at(2, 4, 0), at(5, 2, 0), at(3, 1, 0)];
        assign_lanes(&mut texts);
        assert_eq!(
            texts.iter().map(|t| t.lane).collect::<Vec<_>>(),
            [0, 1, 0, 2]
        );
        let s = Ticks::from_seconds;
        assert!(!lane_free(&texts, 0, s(1), s(2), &[]));
        assert!(
            lane_free(&texts, 0, s(1), s(2), &[0]),
            "ignoring the text itself"
        );
        assert!(lane_free(&texts, 0, s(4), s(5), &[]), "touching is fine");
        assert_eq!(first_free_lane(&texts, s(3), s(4)), 3);
        assert_eq!(first_free_lane(&texts, s(9), s(10)), 0);
    }

    #[test]
    fn the_top_lane_is_drawn_last() {
        let texts = vec![at(0, 4, 0), at(0, 4, 2), at(0, 4, 1)];
        let order: Vec<u8> = paint_order(&texts, Ticks::SECOND)
            .iter()
            .map(|t| t.lane)
            .collect();
        assert_eq!(order, [2, 1, 0]);
        assert!(paint_order(&texts, Ticks::from_seconds(9)).is_empty());
    }

    #[test]
    fn a_text_is_visible_over_its_span_only() {
        let t = TextItem::new("Hi", Ticks::from_seconds(2), Ticks::from_seconds(3));
        assert!(!t.visible_at(Ticks::from_millis(1_999)));
        assert!(t.visible_at(Ticks::from_seconds(2)));
        assert!(t.visible_at(Ticks::from_millis(4_999)));
        assert!(!t.visible_at(Ticks::from_seconds(5)));
        assert_eq!(t.end(), Ticks::from_seconds(5));
    }

    #[test]
    fn animations_run_at_both_ends_and_are_capped_at_half() {
        let t = TextItem::new("Hi", Ticks::ZERO, Ticks::from_seconds(4));
        let p = t.phase_at(Ticks::from_millis(250));
        assert_eq!(p.enter.0, TextMotion::Fade);
        assert!((p.enter.1 - 0.5).abs() < 1e-6 && (p.exit.1 - 1.0).abs() < 1e-6);
        let p = t.phase_at(Ticks::from_millis(3_750));
        assert!((p.exit.1 - 0.5).abs() < 1e-6 && (p.enter.1 - 1.0).abs() < 1e-6);
        let p = t.phase_at(Ticks::from_seconds(2));
        assert_eq!((p.enter.1, p.exit.1), (1.0, 1.0));
        // A 3 s entrance on a 1 s text takes half the text.
        let mut short = TextItem::new("Hi", Ticks::ZERO, Ticks::SECOND);
        short.enter.duration = Ticks::from_seconds(3);
        assert!((short.phase_at(Ticks::from_millis(250)).enter.1 - 0.5).abs() < 1e-6);
        // Cuts are always fully shown.
        short.enter.kind = TextMotion::Cut;
        assert_eq!(short.phase_at(Ticks::ZERO).enter.1, 1.0);
    }

    #[test]
    fn validation_rejects_out_of_range_values() {
        let ok = TextItem::new("Hi", Ticks::ZERO, Ticks::SECOND);
        assert!(ok.validate().is_ok());
        let mut t = ok.clone();
        t.duration = Ticks::from_millis(10);
        assert!(t.validate().is_err());
        let mut t = ok.clone();
        t.style.points = 2;
        assert!(t.validate().is_err());
        let mut t = ok;
        t.width = 10;
        assert!(t.validate().is_err());
    }

    #[test]
    fn catalogues_are_indexable_and_names_stable() {
        for (i, m) in TextMotion::ALL.iter().enumerate() {
            assert_eq!(TextMotion::from_index(i), *m);
        }
        let old: TextStyle = serde_json::from_str(r#"{"font":"playfair_display"}"#).unwrap();
        assert_eq!(old.font, "Playfair Display");
        let any: TextStyle = serde_json::from_str(r#"{"font":"Helvetica Neue"}"#).unwrap();
        assert_eq!(any.font, "Helvetica Neue");
        assert_eq!(
            serde_json::to_string(&TextMotion::SlideUp).unwrap(),
            "\"slide_up\""
        );
        let t: TextStyle = serde_json::from_str("{}").unwrap();
        assert_eq!(t, TextStyle::default());
    }

    #[test]
    fn every_motion_is_listed_once_with_todays_first() {
        assert_eq!(TextMotion::ALL.len(), 26);
        let mut seen = std::collections::HashSet::new();
        for m in TextMotion::ALL {
            assert!(seen.insert(m), "{m:?} listed twice");
        }
        // The inspector lists by index: the motions from before keep theirs.
        assert_eq!(TextMotion::from_index(1), TextMotion::Fade);
        assert_eq!(TextMotion::from_index(10), TextMotion::Zoom);
        assert_eq!(TextMotion::from_index(11), TextMotion::ZoomOut);
        assert_eq!(TextMotion::from_index(99), TextMotion::Cut);
    }

    #[test]
    fn new_motions_have_snake_case_names_and_round_trip() {
        let names = [
            (TextMotion::ZoomOut, "zoom_out"),
            (TextMotion::Pop, "pop"),
            (TextMotion::Bounce, "bounce"),
            (TextMotion::Drop, "drop"),
            (TextMotion::Rise, "rise"),
            (TextMotion::Spin, "spin"),
            (TextMotion::Stretch, "stretch"),
            (TextMotion::Blur, "blur"),
            (TextMotion::Flicker, "flicker"),
            (TextMotion::Glitch, "glitch"),
            (TextMotion::Typewriter, "typewriter"),
            (TextMotion::LetterByLetter, "letter_by_letter"),
            (TextMotion::LetterPop, "letter_pop"),
            (TextMotion::WordByWord, "word_by_word"),
            (TextMotion::LineByLine, "line_by_line"),
        ];
        for (m, name) in names {
            assert_eq!(serde_json::to_string(&m).unwrap(), format!("\"{name}\""));
            let back: TextMotion = serde_json::from_str(&format!("\"{name}\"")).unwrap();
            assert_eq!(back, m);
        }
    }

    #[test]
    fn texts_written_before_the_new_motions_load_unchanged() {
        // A text as an earlier version wrote it, every old motion name.
        let old = [
            ("cut", TextMotion::Cut),
            ("fade", TextMotion::Fade),
            ("slide_left", TextMotion::SlideLeft),
            ("slide_right", TextMotion::SlideRight),
            ("slide_up", TextMotion::SlideUp),
            ("slide_down", TextMotion::SlideDown),
            ("wipe_left", TextMotion::WipeLeft),
            ("wipe_right", TextMotion::WipeRight),
            ("wipe_up", TextMotion::WipeUp),
            ("wipe_down", TextMotion::WipeDown),
            ("zoom", TextMotion::Zoom),
        ];
        for (name, kind) in old {
            let json = format!(
                r#"{{"id":"6f2c1a8e-0d7b-4c39-9a51-2b7e4f0c9d13","text":"Rome","start":0,"duration":2822400000,
                "x":5000,"y":5000,"width":8000,"enter":{{"kind":"{name}","duration":352800000}},
                "exit":{{"kind":"fade","duration":352800000}},"lane":0,"anchor":null}}"#
            );
            let t: TextItem = serde_json::from_str(&json).unwrap();
            assert_eq!(t.enter.kind, kind);
            assert_eq!(t.enter.duration, Ticks::from_millis(500));
            assert_eq!(t.exit.kind, TextMotion::Fade);
            // Written back with the same name.
            let again = serde_json::to_string(&t).unwrap();
            assert!(again.contains(&format!(r#""kind":"{name}""#)), "{again}");
        }
    }
}
