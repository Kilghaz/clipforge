//! Pure view logic for the text block gallery (#16,
//! docs/ux/decisions/text-gallery.md): texts made from blocks, where a
//! dropped block lands, which texts a drop restyles, and the preview loop.
//! No Slint here; the actions live in `editor_ui/gallery.rs`.

use std::time::Duration;

use clipforge_core::Ticks;
use clipforge_core::text::{TextId, TextItem, first_free_lane, lane_free};
use clipforge_core::text_preset::TextPreset;

use crate::text_view::TextBlock;

pub(crate) mod tiles;

/// What a block dropped on the timeline does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GalleryDrop {
    /// Restyle these texts (indices into the project's texts).
    Restyle(Vec<usize>),
    /// Add a new text at this time; in `lane` if it is free there. On a
    /// clip it takes the clip's start and end.
    Insert {
        start: Ticks,
        lane: Option<u8>,
        on_clip: bool,
    },
}

/// A text from `preset` at the playhead (at 0 past the end of the show) in
/// the first free lane (double-click or Enter in the gallery).
#[must_use]
pub(crate) fn text_at_playhead(
    preset: &TextPreset,
    wording: &str,
    playhead: Ticks,
    show_end: Ticks,
    texts: &[TextItem],
) -> TextItem {
    let start = if playhead < show_end {
        playhead
    } else {
        Ticks::ZERO
    };
    dropped_text(preset, wording, start, None, texts)
}

/// A text from `preset` starting at `start`: in `lane` if that lane is free
/// for it, else in the first free lane.
#[must_use]
pub(crate) fn dropped_text(
    preset: &TextPreset,
    wording: &str,
    start: Ticks,
    lane: Option<u8>,
    texts: &[TextItem],
) -> TextItem {
    let mut item = preset.text(wording, start.max(Ticks::ZERO));
    item.lane = match lane {
        Some(l) if lane_free(texts, l, item.start, item.end(), &[]) => l,
        _ => first_free_lane(texts, item.start, item.end()),
    };
    item
}

/// The texts a drop on the text at `hit` restyles: the whole selection
/// when the text is selected, else that text alone. Ascending.
#[must_use]
pub(crate) fn restyle_targets(texts: &[TextItem], selection: &[TextId], hit: usize) -> Vec<usize> {
    let Some(target) = texts.get(hit) else {
        return Vec::new();
    };
    if selection.contains(&target.id) {
        let mut v: Vec<usize> = texts
            .iter()
            .enumerate()
            .filter(|(_, t)| selection.contains(&t.id))
            .map(|(i, _)| i)
            .collect();
        v.sort_unstable();
        v
    } else {
        vec![hit]
    }
}

/// `SetTexts` entries giving the texts at `indices` the block's look;
/// texts that already have it are left out (empty: nothing to do).
#[must_use]
pub(crate) fn apply_entries(
    preset: &TextPreset,
    texts: &[TextItem],
    indices: &[usize],
) -> Vec<(usize, TextItem)> {
    indices
        .iter()
        .filter_map(|&i| {
            let t = texts.get(i)?;
            let after = preset.apply_to(t);
            (after != *t).then_some((i, after))
        })
        .collect()
}

/// The text lane under strip-local `y` (px from the strip's top), if any.
#[must_use]
pub(crate) fn lane_at_y(y: f32, text_top: f32, row_height: f32, rows: usize) -> Option<u8> {
    if row_height <= 0.0 || y < text_top {
        return None;
    }
    let row = crate::text_view::lane_from_row((y - text_top) / row_height);
    usize::try_from(row)
        .ok()
        .filter(|r| *r < rows)
        .and_then(|r| u8::try_from(r).ok())
}

/// The text block on the lane at strip content `x` in `lane`.
#[must_use]
pub(crate) fn block_at(blocks: &[TextBlock], x: f32, lane: u8) -> Option<usize> {
    blocks
        .iter()
        .rev()
        .find(|b| b.row == usize::from(lane) && x >= b.x && x < b.x + b.width)
        .map(|b| b.index)
}

/// What a drop at strip content `x` does, given the lane under the pointer
/// and the time there.
#[must_use]
pub(crate) fn drop_at(
    texts: &[TextItem],
    blocks: &[TextBlock],
    selection: &[TextId],
    x: f32,
    lane: Option<u8>,
    time: Ticks,
) -> GalleryDrop {
    if let Some(hit) = lane.and_then(|l| block_at(blocks, x, l)) {
        return GalleryDrop::Restyle(restyle_targets(texts, selection, hit));
    }
    GalleryDrop::Insert {
        start: time.max(Ticks::ZERO),
        lane,
        on_clip: false,
    }
}

/// The block above or below `index` in the gallery grid, where each group
/// (category) starts a new row block of `columns` tiles: the same column
/// where the next row has one, else its last tile; across a heading into
/// the neighbouring group. Stays at `index` at the top and the bottom.
#[must_use]
pub(crate) fn vertical_neighbour(
    group_sizes: &[usize],
    columns: usize,
    index: usize,
    down: bool,
) -> usize {
    let cols = columns.max(1);
    // Group and position of `index`.
    let mut first = 0;
    let Some((g, pos)) = group_sizes.iter().enumerate().find_map(|(g, &n)| {
        let found = (index < first + n).then_some((g, index - first));
        first += n;
        found
    }) else {
        return index;
    };
    let start_of = |g: usize| group_sizes[..g].iter().sum::<usize>();
    let (row, col) = (pos / cols, pos % cols);
    let size = group_sizes[g];
    if down {
        if (row + 1) * cols < size {
            return start_of(g) + ((row + 1) * cols + col).min(size - 1);
        }
        // Into the first row of the next non-empty group.
        group_sizes
            .iter()
            .enumerate()
            .skip(g + 1)
            .find(|(_, n)| **n > 0)
            .map_or(index, |(ng, &n)| start_of(ng) + col.min(n - 1))
    } else {
        if row > 0 {
            return start_of(g) + (row - 1) * cols + col;
        }
        // Into the last row of the previous non-empty group.
        group_sizes[..g]
            .iter()
            .enumerate()
            .rev()
            .find(|(_, n)| **n > 0)
            .map_or(index, |(pg, &n)| {
                let last_row = (n - 1) / cols * cols;
                start_of(pg) + (last_row + col).min(n - 1)
            })
    }
}

/// Fully shown time the tile preview holds between entrance and exit.
pub(crate) const PREVIEW_HOLD: Ticks = Ticks::from_millis(1200);
/// Empty time after the exit before the loop starts again.
pub(crate) const PREVIEW_PAUSE: Ticks = Ticks::from_millis(400);

/// Smallest font size in a tile preview: captions at their real size
/// would be a few pixels high in a 160 px tile.
pub(crate) const PREVIEW_MIN_POINTS: u16 = 96;

/// The text a tile shows: the block from 0, as long as its entrance, a hold
/// and its exit; small text drawn at `PREVIEW_MIN_POINTS` so it reads.
#[must_use]
pub(crate) fn preview_item(preset: &TextPreset, wording: &str) -> TextItem {
    let mut item = preset.text(wording, Ticks::ZERO);
    item.duration = preset.enter.duration + PREVIEW_HOLD + preset.exit.duration;
    item.style.points = item.style.points.max(PREVIEW_MIN_POINTS);
    item
}

/// The still frame's time: the entrance done, the exit not begun.
#[must_use]
pub(crate) fn still_time(item: &TextItem) -> Ticks {
    let half = item.duration / 2;
    (item.enter.duration.min(half) + PREVIEW_HOLD / 2).min(item.end() - Ticks::from_millis(1))
}

/// The preview time `elapsed` after the tile started playing (looping;
/// the pause shows nothing).
#[must_use]
pub(crate) fn loop_time(item: &TextItem, elapsed: Duration) -> Ticks {
    let period = (item.duration + PREVIEW_PAUSE).flicks().max(1);
    let e = Ticks::from_seconds_f64(elapsed.as_secs_f64()).flicks();
    Ticks::from_flicks(e.rem_euclid(period))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::text_preset::presets;
    use clipforge_core::{Command, History, Project};

    fn text(start: i64, secs: i64, lane: u8) -> TextItem {
        let mut t = TextItem::new("old", Ticks::from_seconds(start), Ticks::from_seconds(secs));
        t.lane = lane;
        t
    }

    fn block(index: usize, x: f32, width: f32, row: usize) -> TextBlock {
        TextBlock {
            index,
            x,
            width,
            row,
            title: String::new(),
        }
    }

    #[test]
    fn enter_adds_at_the_playhead_in_the_first_free_lane() {
        let p = &presets()[0];
        let texts = vec![text(0, 10, 0)];
        let t = text_at_playhead(
            p,
            "Hi",
            Ticks::from_seconds(2),
            Ticks::from_seconds(20),
            &texts,
        );
        assert_eq!((t.start, t.lane), (Ticks::from_seconds(2), 1));
        assert_eq!(t.text, "Hi");
        assert_eq!(t.style, p.style);
        // Past the end of the show: at the start.
        let t = text_at_playhead(
            p,
            "Hi",
            Ticks::from_seconds(30),
            Ticks::from_seconds(20),
            &[],
        );
        assert_eq!(t.start, Ticks::ZERO);
    }

    #[test]
    fn drop_on_free_lane_uses_it() {
        let p = &presets()[4];
        let texts = vec![text(0, 3, 0)];
        let t = dropped_text(p, "x", Ticks::from_seconds(5), Some(0), &texts);
        assert_eq!((t.start, t.lane), (Ticks::from_seconds(5), 0));
        assert_eq!(t.duration, p.duration);
        assert_eq!((t.x, t.y, t.width), (p.x, p.y, p.width));
        assert_eq!((t.enter, t.exit), (p.enter, p.exit));
    }

    #[test]
    fn drop_on_taken_lane_uses_first_free() {
        let p = &presets()[4];
        let texts = vec![text(0, 10, 0), text(0, 10, 1)];
        let t = dropped_text(p, "x", Ticks::from_seconds(2), Some(0), &texts);
        assert_eq!(t.lane, 2);
        let t = dropped_text(p, "x", Ticks::from_seconds(2), None, &texts);
        assert_eq!(t.lane, 2);
    }

    #[test]
    fn drop_on_unselected_text_restyles_it_alone() {
        let texts = vec![text(0, 2, 0), text(3, 2, 0), text(6, 2, 0)];
        let selection = vec![texts[0].id, texts[2].id];
        assert_eq!(restyle_targets(&texts, &selection, 1), vec![1]);
    }

    #[test]
    fn drop_on_selected_text_restyles_the_selection() {
        let texts = vec![text(0, 2, 0), text(3, 2, 0), text(6, 2, 0)];
        let selection = vec![texts[2].id, texts[0].id];
        assert_eq!(restyle_targets(&texts, &selection, 2), vec![0, 2]);
    }

    #[test]
    fn drop_target_from_the_pointer() {
        let texts = vec![text(0, 2, 0), text(3, 2, 1)];
        let blocks = vec![block(0, 0.0, 100.0, 0), block(1, 150.0, 100.0, 1)];
        let at = Ticks::from_seconds(1);
        assert_eq!(
            drop_at(&texts, &blocks, &[], 50.0, Some(0), at),
            GalleryDrop::Restyle(vec![0])
        );
        // Same x, other lane: free space there.
        assert_eq!(
            drop_at(&texts, &blocks, &[], 50.0, Some(1), at),
            GalleryDrop::Insert {
                start: at,
                lane: Some(1),
                on_clip: false,
            }
        );
        // Over the clips: no lane.
        assert_eq!(
            drop_at(&texts, &blocks, &[], 50.0, None, at),
            GalleryDrop::Insert {
                start: at,
                lane: None,
                on_clip: false,
            }
        );
    }

    #[test]
    fn lane_from_strip_y() {
        assert_eq!(lane_at_y(10.0, 28.0, 28.0, 2), None, "ruler");
        assert_eq!(lane_at_y(30.0, 28.0, 28.0, 2), Some(0));
        assert_eq!(lane_at_y(60.0, 28.0, 28.0, 2), Some(1));
        assert_eq!(lane_at_y(90.0, 28.0, 28.0, 2), None, "clips");
    }

    #[test]
    fn insert_is_one_undo_step() {
        let mut project = Project::new();
        project.texts.push(text(0, 4, 0));
        let before = project.clone();
        let mut history = History::new();
        let item = text_at_playhead(
            &presets()[1],
            "New",
            Ticks::ZERO,
            Ticks::ZERO,
            &project.texts,
        );
        let at = project.texts.len();
        history
            .apply(
                &mut project,
                Command::InsertTexts {
                    entries: vec![(at, item)],
                },
            )
            .unwrap();
        assert_eq!(project.texts.len(), 2);
        history.undo(&mut project);
        assert_eq!(project, before);
    }

    #[test]
    fn apply_to_selection_is_one_undo_step_and_keeps_wording() {
        let mut project = Project::new();
        project.texts = vec![text(0, 2, 0), text(3, 2, 1), text(6, 2, 0)];
        let before = project.clone();
        let p = &presets()[8];
        let entries = apply_entries(p, &project.texts, &[0, 1]);
        assert_eq!(entries.len(), 2);
        let mut history = History::new();
        history
            .apply(&mut project, Command::SetTexts { entries })
            .unwrap();
        for i in [0, 1] {
            let (a, b) = (&project.texts[i], &before.texts[i]);
            assert_eq!(
                (&a.text, a.start, a.duration, a.lane),
                (&b.text, b.start, b.duration, b.lane)
            );
            assert_eq!(a.style, p.style);
            assert_eq!(
                (a.x, a.y, a.width, a.enter, a.exit),
                (p.x, p.y, p.width, p.enter, p.exit)
            );
        }
        assert_eq!(project.texts[2], before.texts[2]);
        history.undo(&mut project);
        assert_eq!(project, before);
        // Applying again to texts that already match changes nothing.
        let done: Vec<TextItem> = before.texts.iter().map(|t| p.apply_to(t)).collect();
        assert!(apply_entries(p, &done, &[0, 1, 2]).is_empty());
    }

    #[test]
    fn up_and_down_keep_the_column_across_headings() {
        // Groups of 4, 4, 3, 3, 5 in two columns:
        // 0 1 | 2 3 || 4 5 | 6 7 || 8 9 | 10 || 11 12 | 13 || 14 15 | 16 17 | 18
        let g = [4, 4, 3, 3, 5];
        let down = |i| vertical_neighbour(&g, 2, i, true);
        let up = |i| vertical_neighbour(&g, 2, i, false);
        assert_eq!(down(1), 3, "same group, next row");
        assert_eq!(down(3), 5, "next group keeps the right column");
        assert_eq!(down(2), 4);
        assert_eq!(down(9), 10, "short row: its last tile");
        assert_eq!(down(10), 11, "from a short row into the next group");
        assert_eq!(up(12), 10, "back into the short last row");
        assert_eq!(up(11), 10);
        assert_eq!(up(5), 3, "previous group's last row, same column");
        assert_eq!(up(0), 0, "top stays");
        assert_eq!(down(18), 18, "bottom stays");
        assert_eq!(down(17), 18);
        // Three columns: 4 = 0 1 2 / 3, then 4 = 4 5 6 / 7.
        let g = [4, 4];
        assert_eq!(
            vertical_neighbour(&g, 3, 2, true),
            3,
            "clamped to the short row"
        );
        assert_eq!(vertical_neighbour(&g, 3, 3, true), 4);
        assert_eq!(
            vertical_neighbour(&g, 3, 6, false),
            3,
            "column 2 → short row's last"
        );
        assert_eq!(
            vertical_neighbour(&g, 3, 99, true),
            99,
            "out of range stays"
        );
    }

    #[test]
    fn preview_loop_and_still_times() {
        let p = &presets()[0];
        let item = preview_item(p, "Big");
        assert_eq!(
            item.duration,
            p.enter.duration + PREVIEW_HOLD + p.exit.duration
        );
        let caption = presets()
            .into_iter()
            .find(|p| p.key == "simple-caption")
            .unwrap();
        assert_eq!(preview_item(&caption, "x").style.points, PREVIEW_MIN_POINTS);
        assert_eq!(
            item.style.points, p.style.points,
            "large text keeps its size"
        );
        let still = still_time(&item);
        let phase = item.phase_at(still);
        assert!(
            (phase.enter.1 - 1.0).abs() < f32::EPSILON && (phase.exit.1 - 1.0).abs() < f32::EPSILON
        );
        let period = item.duration + PREVIEW_PAUSE;
        let d = Duration::from_secs_f64(period.as_seconds_f64() + 0.25);
        let t = loop_time(&item, d);
        assert!((t - Ticks::from_millis(250)).flicks().abs() < Ticks::from_millis(1).flicks());
    }
}
