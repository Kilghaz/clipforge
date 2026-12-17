//! Collages: several photos or videos shown together in one clip
//! (ADR-0015).
//!
//! A collage is a clip like any other (it has a duration, a transition in
//! and a place on the timeline). Its pictures sit in the cells of a
//! [`CollageLayout`]; which picture goes into which cell is the order of
//! [`Collage::slots`]. Videos in a collage always play from their start
//! and without sound, so a collage lasts at most as long as its shortest
//! video.

use serde::{Deserialize, Serialize};

use crate::ids::MediaId;
use crate::project::{Quarter, TitleBackground, is_no_turn};
use crate::transform::Transform;

/// Fewest pictures "Make collage" combines, and most a collage holds. A
/// collage being filled or emptied may hold fewer (one, or none: it then
/// shows its background).
pub const MIN_SLOTS: usize = 2;
pub const MAX_SLOTS: usize = 6;

/// Layout grid unit: cells are given in 1/600 of the frame (600 divides
/// into halves, thirds, quarters, fifths and sixths).
pub const GRID: u16 = 600;

/// One cell of a layout in [`GRID`] units of the frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

const fn c(x: u16, y: u16, w: u16, h: u16) -> Cell {
    Cell { x, y, w, h }
}

/// Arrangement of the cells. Serialised names are stable; new layouts are
/// appended, never renamed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollageLayout {
    TwoSideBySide,
    TwoStacked,
    TwoBigLeft,
    ThreeColumns,
    ThreeBigLeft,
    ThreeBigTop,
    ThreeRows,
    FourGrid,
    FourBigLeft,
    FourBigTop,
    FourColumns,
    FiveTwoThree,
    FiveThreeTwo,
    FiveBigLeft,
    SixGrid,
    SixTall,
    SixBigCorner,
    /// One picture filling the frame (a collage being filled or emptied).
    One,
    /// No pictures yet: only the background.
    Empty,
}

impl CollageLayout {
    /// Every layout, grouped by picture count, in picker order.
    pub const ALL: [CollageLayout; 19] = [
        CollageLayout::TwoSideBySide,
        CollageLayout::TwoStacked,
        CollageLayout::TwoBigLeft,
        CollageLayout::ThreeColumns,
        CollageLayout::ThreeBigLeft,
        CollageLayout::ThreeBigTop,
        CollageLayout::ThreeRows,
        CollageLayout::FourGrid,
        CollageLayout::FourBigLeft,
        CollageLayout::FourBigTop,
        CollageLayout::FourColumns,
        CollageLayout::FiveTwoThree,
        CollageLayout::FiveThreeTwo,
        CollageLayout::FiveBigLeft,
        CollageLayout::SixGrid,
        CollageLayout::SixTall,
        CollageLayout::SixBigCorner,
        CollageLayout::One,
        CollageLayout::Empty,
    ];

    /// The cells, left to right and top to bottom (slot order).
    #[must_use]
    pub const fn cells(self) -> &'static [Cell] {
        match self {
            CollageLayout::TwoSideBySide => {
                const CELLS: &[Cell] = &[c(0, 0, 300, 600), c(300, 0, 300, 600)];
                CELLS
            }
            CollageLayout::TwoStacked => {
                const CELLS: &[Cell] = &[c(0, 0, 600, 300), c(0, 300, 600, 300)];
                CELLS
            }
            CollageLayout::TwoBigLeft => {
                const CELLS: &[Cell] = &[c(0, 0, 400, 600), c(400, 0, 200, 600)];
                CELLS
            }
            CollageLayout::ThreeColumns => {
                const CELLS: &[Cell] =
                    &[c(0, 0, 200, 600), c(200, 0, 200, 600), c(400, 0, 200, 600)];
                CELLS
            }
            CollageLayout::ThreeBigLeft => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 300, 600),
                    c(300, 0, 300, 300),
                    c(300, 300, 300, 300),
                ];
                CELLS
            }
            CollageLayout::ThreeBigTop => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 600, 300),
                    c(0, 300, 300, 300),
                    c(300, 300, 300, 300),
                ];
                CELLS
            }
            CollageLayout::ThreeRows => {
                const CELLS: &[Cell] =
                    &[c(0, 0, 600, 200), c(0, 200, 600, 200), c(0, 400, 600, 200)];
                CELLS
            }
            CollageLayout::FourGrid => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 300, 300),
                    c(300, 0, 300, 300),
                    c(0, 300, 300, 300),
                    c(300, 300, 300, 300),
                ];
                CELLS
            }
            CollageLayout::FourBigLeft => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 400, 600),
                    c(400, 0, 200, 200),
                    c(400, 200, 200, 200),
                    c(400, 400, 200, 200),
                ];
                CELLS
            }
            CollageLayout::FourBigTop => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 600, 400),
                    c(0, 400, 200, 200),
                    c(200, 400, 200, 200),
                    c(400, 400, 200, 200),
                ];
                CELLS
            }
            CollageLayout::FourColumns => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 150, 600),
                    c(150, 0, 150, 600),
                    c(300, 0, 150, 600),
                    c(450, 0, 150, 600),
                ];
                CELLS
            }
            CollageLayout::FiveTwoThree => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 300, 300),
                    c(300, 0, 300, 300),
                    c(0, 300, 200, 300),
                    c(200, 300, 200, 300),
                    c(400, 300, 200, 300),
                ];
                CELLS
            }
            CollageLayout::FiveThreeTwo => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 200, 300),
                    c(200, 0, 200, 300),
                    c(400, 0, 200, 300),
                    c(0, 300, 300, 300),
                    c(300, 300, 300, 300),
                ];
                CELLS
            }
            CollageLayout::FiveBigLeft => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 300, 600),
                    c(300, 0, 150, 300),
                    c(450, 0, 150, 300),
                    c(300, 300, 150, 300),
                    c(450, 300, 150, 300),
                ];
                CELLS
            }
            CollageLayout::SixGrid => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 200, 300),
                    c(200, 0, 200, 300),
                    c(400, 0, 200, 300),
                    c(0, 300, 200, 300),
                    c(200, 300, 200, 300),
                    c(400, 300, 200, 300),
                ];
                CELLS
            }
            CollageLayout::SixTall => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 300, 200),
                    c(300, 0, 300, 200),
                    c(0, 200, 300, 200),
                    c(300, 200, 300, 200),
                    c(0, 400, 300, 200),
                    c(300, 400, 300, 200),
                ];
                CELLS
            }
            CollageLayout::SixBigCorner => {
                const CELLS: &[Cell] = &[
                    c(0, 0, 400, 400),
                    c(400, 0, 200, 200),
                    c(400, 200, 200, 200),
                    c(0, 400, 200, 200),
                    c(200, 400, 200, 200),
                    c(400, 400, 200, 200),
                ];
                CELLS
            }
            CollageLayout::One => {
                const CELLS: &[Cell] = &[c(0, 0, 600, 600)];
                CELLS
            }
            CollageLayout::Empty => &[],
        }
    }

    /// How many pictures the layout holds.
    #[must_use]
    pub const fn slot_count(self) -> usize {
        self.cells().len()
    }

    /// The layouts for `count` pictures, in picker order (empty above
    /// [`MAX_SLOTS`]).
    #[must_use]
    pub fn for_count(count: usize) -> Vec<CollageLayout> {
        Self::ALL
            .iter()
            .copied()
            .filter(|l| l.slot_count() == count)
            .collect()
    }

    /// Position among the layouts of the same count (the picker index).
    #[must_use]
    pub fn index(self) -> usize {
        Self::for_count(self.slot_count())
            .iter()
            .position(|l| *l == self)
            .unwrap_or(0)
    }
}

/// Space between the cells (and around them), on the collage background.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollageSpacing {
    None,
    #[default]
    Thin,
    Wide,
}

impl CollageSpacing {
    pub const ALL: [CollageSpacing; 3] = [
        CollageSpacing::None,
        CollageSpacing::Thin,
        CollageSpacing::Wide,
    ];

    /// Gap as a fraction of the frame's shorter side.
    #[must_use]
    pub const fn fraction(self) -> f64 {
        match self {
            CollageSpacing::None => 0.0,
            CollageSpacing::Thin => 0.012,
            CollageSpacing::Wide => 0.03,
        }
    }

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(1)
    }

    #[must_use]
    pub fn from_index(index: usize) -> CollageSpacing {
        Self::ALL.get(index).copied().unwrap_or_default()
    }
}

/// What a collage clip shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Collage {
    pub layout: CollageLayout,
    /// The picture in each cell, in the layout's cell order.
    pub slots: Vec<MediaId>,
    #[serde(default)]
    pub background: TitleBackground,
    #[serde(default)]
    pub spacing: CollageSpacing,
    /// Per cell, parallel to `slots`; missing entries are PLAIN. Trailing
    /// PLAIN entries are trimmed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub framing: Vec<CellFraming>,
}

fn identity() -> Transform {
    Transform::IDENTITY
}

/// A cell's own framing (#34, ADR-0023): a quarter turn on top of the
/// library turn, and a free transform relative to the cell (ADR-0021
/// units; the cell is the frame).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellFraming {
    #[serde(default, skip_serializing_if = "is_no_turn")]
    pub turn: Quarter,
    #[serde(default = "identity", skip_serializing_if = "Transform::is_identity")]
    pub transform: Transform,
}

impl CellFraming {
    /// No turn, identity transform.
    pub const PLAIN: CellFraming = CellFraming {
        turn: Quarter::None,
        transform: Transform::IDENTITY,
    };

    #[must_use]
    pub fn is_plain(&self) -> bool {
        *self == Self::PLAIN
    }
}

/// A cell in frame pixels (whole pixels, so every renderer cuts alike).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CellRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl CellRect {
    /// Width / height.
    #[must_use]
    pub fn aspect(self) -> f64 {
        if self.height > 0.0 {
            self.width / self.height
        } else {
            1.0
        }
    }
}

impl Collage {
    /// The framing of `cell`; PLAIN beyond the stored entries.
    #[must_use]
    pub fn framing_of(&self, cell: usize) -> CellFraming {
        self.framing
            .get(cell)
            .copied()
            .unwrap_or(CellFraming::PLAIN)
    }

    /// Sets the framing of `cell` (padding with PLAIN) and normalises.
    pub fn set_framing(&mut self, cell: usize, f: CellFraming) {
        if cell >= self.framing.len() {
            if f.is_plain() {
                return;
            }
            self.framing.resize(cell + 1, CellFraming::PLAIN);
        }
        self.framing[cell] = f;
        self.normalise_framing();
    }

    /// Truncates to the number of slots and trims trailing PLAIN entries.
    pub fn normalise_framing(&mut self) {
        self.framing.truncate(self.slots.len());
        while self.framing.last().is_some_and(CellFraming::is_plain) {
            self.framing.pop();
        }
    }

    /// Swaps the framing of two cells (with their pictures).
    pub fn swap_framing(&mut self, a: usize, b: usize) {
        let (fa, fb) = (self.framing_of(a), self.framing_of(b));
        let n = a.max(b) + 1;
        if self.framing.len() < n {
            if fa == fb {
                return;
            }
            self.framing.resize(n, CellFraming::PLAIN);
        }
        self.framing[a] = fb;
        self.framing[b] = fa;
        self.normalise_framing();
    }

    /// Makes room for a new cell at `cell`: later entries shift up.
    pub fn insert_framing(&mut self, cell: usize) {
        if cell < self.framing.len() {
            self.framing.insert(cell, CellFraming::PLAIN);
            self.normalise_framing();
        }
    }

    /// Removes the framing of `cell`; later entries shift down.
    pub fn remove_framing(&mut self, cell: usize) {
        if cell < self.framing.len() {
            self.framing.remove(cell);
            self.normalise_framing();
        }
    }

    /// Whether the slots fill the layout exactly.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.slots.len() == self.layout.slot_count()
    }

    /// The cells of `layout` in a `w × h` frame with `spacing` between them
    /// and around the edge.
    #[must_use]
    pub fn cell_rects(
        layout: CollageLayout,
        spacing: CollageSpacing,
        w: f64,
        h: f64,
    ) -> Vec<CellRect> {
        let gap = (w.min(h) * spacing.fraction()).round();
        let grid = f64::from(GRID);
        layout
            .cells()
            .iter()
            .map(|cell| {
                // Outer edges get a whole gap, inner edges half of one each
                // side, so every gap is the same width.
                let inset = |at: u16| {
                    if at == 0 || at == GRID {
                        gap
                    } else {
                        gap / 2.0
                    }
                };
                let x0 = (f64::from(cell.x) / grid * w).round() + inset(cell.x);
                let x1 = (f64::from(cell.x + cell.w) / grid * w).round() - inset(cell.x + cell.w);
                let y0 = (f64::from(cell.y) / grid * h).round() + inset(cell.y);
                let y1 = (f64::from(cell.y + cell.h) / grid * h).round() - inset(cell.y + cell.h);
                CellRect {
                    x: x0.floor(),
                    y: y0.floor(),
                    width: (x1.ceil() - x0.floor()).max(1.0),
                    height: (y1.ceil() - y0.floor()).max(1.0),
                }
            })
            .collect()
    }

    /// The cells of this collage in a `w × h` frame.
    #[must_use]
    pub fn rects(&self, w: f64, h: f64) -> Vec<CellRect> {
        Self::cell_rects(self.layout, self.spacing, w, h)
    }

    /// The layout for pictures of these aspect ratios in this order that
    /// crops least (the first on ties): after a picture was added or
    /// removed, the order stays the user's. `None` above [`MAX_SLOTS`].
    #[must_use]
    pub fn best_layout(aspects: &[f64], frame_aspect: f64) -> Option<CollageLayout> {
        let mut best: Option<(f64, CollageLayout)> = None;
        for layout in CollageLayout::for_count(aspects.len()) {
            let cells =
                Self::cell_rects(layout, CollageSpacing::None, frame_aspect * 1000.0, 1000.0);
            let loss: f64 = cells
                .iter()
                .zip(aspects)
                .map(|(cell, a)| crop_loss(*a, cell.aspect()))
                .sum();
            if best.is_none_or(|(b, _)| loss < b - 1e-9) {
                best = Some((loss, layout));
            }
        }
        best.map(|(_, l)| l)
    }

    /// The layout and slot order that crop the pictures least, for
    /// pictures of the given aspect ratios (width / height, in the order
    /// the user picked them) in a frame of `frame_aspect`. Ties keep the
    /// first layout and the user's order. `None` for an unsupported count.
    #[must_use]
    pub fn arrange(aspects: &[f64], frame_aspect: f64) -> Option<(CollageLayout, Vec<usize>)> {
        let n = aspects.len();
        let layouts = CollageLayout::for_count(n);
        let mut best: Option<(f64, CollageLayout, Vec<usize>)> = None;
        let mut perm: Vec<usize> = (0..n).collect();
        let mut perms = Vec::new();
        permutations(&mut perm, 0, &mut perms);
        for layout in layouts {
            let cells =
                Self::cell_rects(layout, CollageSpacing::None, frame_aspect * 1000.0, 1000.0);
            for p in &perms {
                let loss: f64 = cells
                    .iter()
                    .zip(p)
                    .map(|(cell, &i)| crop_loss(aspects[i], cell.aspect()))
                    .sum();
                if best.as_ref().is_none_or(|(b, ..)| loss < *b - 1e-9) {
                    best = Some((loss, layout, p.clone()));
                }
            }
        }
        best.map(|(_, l, p)| (l, p))
    }
}

/// Fraction of a picture cut away when it fills a cell.
fn crop_loss(picture: f64, cell: f64) -> f64 {
    if !(picture > 0.0 && cell > 0.0) {
        return 0.0;
    }
    1.0 - (picture / cell).min(cell / picture)
}

/// Every order of `items[k..]`, identity first.
fn permutations(items: &mut Vec<usize>, k: usize, out: &mut Vec<Vec<usize>>) {
    if k == items.len() {
        out.push(items.clone());
        return;
    }
    for i in k..items.len() {
        items.swap(k, i);
        permutations(items, k + 1, out);
        items.swap(k, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layout_tiles_the_frame_exactly_once() {
        for layout in CollageLayout::ALL {
            if layout == CollageLayout::Empty {
                assert!(layout.cells().is_empty());
                continue;
            }
            let mut covered = vec![0u8; usize::from(GRID) * usize::from(GRID) / 100];
            let mut area = 0u32;
            for cell in layout.cells() {
                assert!(
                    cell.x + cell.w <= GRID && cell.y + cell.h <= GRID,
                    "{layout:?}"
                );
                area += u32::from(cell.w) * u32::from(cell.h);
                // Sample on a 10-unit grid: no cell overlaps another.
                for y in (cell.y..cell.y + cell.h).step_by(10) {
                    for x in (cell.x..cell.x + cell.w).step_by(10) {
                        let i = usize::from(y / 10) * 60 + usize::from(x / 10);
                        covered[i] += 1;
                    }
                }
            }
            assert_eq!(area, u32::from(GRID) * u32::from(GRID), "{layout:?} area");
            assert!(covered.iter().all(|c| *c == 1), "{layout:?} overlaps");
        }
    }

    #[test]
    fn each_supported_count_offers_layouts_and_indices_are_stable() {
        for n in MIN_SLOTS..=MAX_SLOTS {
            let ls = CollageLayout::for_count(n);
            assert!(ls.len() >= 3, "{n}: {ls:?}");
            for (i, l) in ls.iter().enumerate() {
                assert_eq!(l.index(), i);
            }
        }
        assert_eq!(CollageLayout::for_count(1), vec![CollageLayout::One]);
        assert_eq!(CollageLayout::for_count(0), vec![CollageLayout::Empty]);
        assert!(CollageLayout::for_count(7).is_empty());
        assert_eq!(
            serde_json::to_string(&CollageLayout::FiveBigLeft).unwrap(),
            "\"five_big_left\""
        );
    }

    #[test]
    fn spacing_leaves_equal_gaps_between_and_around_cells() {
        let r = Collage::cell_rects(
            CollageLayout::TwoSideBySide,
            CollageSpacing::Wide,
            1920.0,
            1080.0,
        );
        let gap = (1080.0f64 * 0.03).round();
        assert_eq!(r[0].x, gap);
        assert_eq!(r[1].x - (r[0].x + r[0].width), gap, "{r:?}");
        assert_eq!(1920.0 - (r[1].x + r[1].width), gap);
        assert_eq!(r[0].y, gap);
        let none = Collage::cell_rects(
            CollageLayout::FourGrid,
            CollageSpacing::None,
            1920.0,
            1080.0,
        );
        assert_eq!(none[3].x + none[3].width, 1920.0);
        assert_eq!(none[1].x, none[0].width);
    }

    #[test]
    fn arrange_puts_portraits_into_tall_cells() {
        // Landscape, portrait, landscape in a 16:9 frame: "big left" with
        // the portrait in the tall cell beats three thin columns.
        let (layout, order) = Collage::arrange(&[1.5, 0.66, 1.5], 16.0 / 9.0).unwrap();
        assert_eq!(layout, CollageLayout::ThreeBigLeft);
        assert_eq!(order[0], 1, "the portrait goes left: {order:?}");
        // Two portraits side by side keep the user's order.
        let (layout, order) = Collage::arrange(&[0.75, 0.75], 16.0 / 9.0).unwrap();
        assert_eq!(layout, CollageLayout::TwoSideBySide);
        assert_eq!(order, vec![0, 1]);
        assert_eq!(
            Collage::arrange(&[1.0], 1.0).map(|a| a.0),
            Some(CollageLayout::One)
        );
        // The order stays the user's; only the layout is chosen.
        assert_eq!(
            Collage::best_layout(&[0.66, 1.5, 1.5], 16.0 / 9.0),
            Some(CollageLayout::ThreeBigLeft)
        );
        assert_eq!(
            Collage::best_layout(&[0.75, 0.75], 16.0 / 9.0),
            Some(CollageLayout::TwoSideBySide)
        );
        assert_eq!(Collage::best_layout(&[], 1.0), Some(CollageLayout::Empty));
        assert!(Collage::best_layout(&[1.0; 7], 1.0).is_none());
        assert!(Collage::arrange(&[1.0; 7], 1.0).is_none());
    }

    fn framed_collage(n: usize) -> Collage {
        Collage {
            layout: CollageLayout::for_count(n)[0],
            slots: (0..n).map(|_| MediaId::new()).collect(),
            background: TitleBackground::Black,
            spacing: CollageSpacing::Thin,
            framing: Vec::new(),
        }
    }

    fn turned() -> CellFraming {
        CellFraming {
            turn: Quarter::Cw90,
            ..CellFraming::PLAIN
        }
    }

    fn zoomed() -> CellFraming {
        CellFraming {
            transform: Transform {
                zoom: 20_000,
                ..Transform::IDENTITY
            },
            ..CellFraming::PLAIN
        }
    }

    #[test]
    fn a_v04_collage_loads_with_empty_framing_and_saves_byte_identical() {
        let c = framed_collage(2);
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("framing"));
        let back: Collage = serde_json::from_str(&json).unwrap();
        assert!(back.framing.is_empty());
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    #[test]
    fn plain_is_not_written_and_a_turned_cell_writes_only_its_turn() {
        assert_eq!(CellFraming::default(), CellFraming::PLAIN);
        assert_eq!(serde_json::to_string(&CellFraming::PLAIN).unwrap(), "{}");
        let t = serde_json::to_string(&turned()).unwrap();
        assert_eq!(t, r#"{"turn":"cw90"}"#);
        assert_eq!(serde_json::from_str::<CellFraming>(&t).unwrap(), turned());
        assert_eq!(
            serde_json::from_str::<CellFraming>("{}").unwrap(),
            CellFraming::PLAIN
        );
    }

    #[test]
    fn framing_accessors_pad_trim_truncate_swap_and_shift() {
        let mut c = framed_collage(4);
        assert_eq!(c.framing_of(9), CellFraming::PLAIN);
        c.set_framing(3, turned());
        assert_eq!(c.framing.len(), 4);
        assert_eq!(c.framing_of(3), turned());
        assert_eq!(c.framing_of(1), CellFraming::PLAIN);
        c.set_framing(3, CellFraming::PLAIN);
        assert!(c.framing.is_empty());
        c.set_framing(0, turned());
        c.set_framing(2, zoomed());
        c.swap_framing(0, 2);
        assert_eq!((c.framing_of(0), c.framing_of(2)), (zoomed(), turned()));
        c.swap_framing(2, 3);
        assert_eq!(
            (c.framing_of(2), c.framing_of(3)),
            (CellFraming::PLAIN, turned())
        );
        c.remove_framing(1);
        assert_eq!((c.framing_of(0), c.framing_of(2)), (zoomed(), turned()));
        assert_eq!(c.framing.len(), 3);
        c.insert_framing(1);
        assert_eq!(c.framing_of(1), CellFraming::PLAIN);
        assert_eq!(c.framing_of(3), turned());
        c.insert_framing(9);
        assert_eq!(c.framing.len(), 4);
        c.slots.truncate(1);
        c.normalise_framing();
        assert_eq!(c.framing, vec![zoomed()]);
    }
}
