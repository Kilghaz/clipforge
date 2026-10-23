//! The text block gallery in the library pane (#16,
//! docs/ux/decisions/text-gallery.md): tile pictures, add at the playhead,
//! drag to the timeline, apply to the selected texts. Part of `editor_ui`;
//! the decisions are pure functions in `crate::text_gallery`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use clipforge_core::text_preset::{PresetCategory, TextPreset, presets};
use clipforge_core::timeline::total_duration;
use clipforge_core::{Command, Ticks};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::Inner;
use crate::editor_view::{self, layout};
use crate::reentry::run_or_defer;
use crate::text_gallery::tiles::{TileRequest, TileWorker};
use crate::text_gallery::{self as tg, GalleryDrop};
use crate::text_view::{self, LaneGesture};
use crate::ui::{
    EditorState, MainWindow, Shell, Strings, TextBlockGroup, TextBlockTileData, TextGalleryState,
};

/// Frame interval of the playing tile.
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
/// How often the sample wording is compared with the drawn stills (the
/// language can change while the app runs).
const LANGUAGE_CHECK: Duration = Duration::from_secs(1);

#[derive(Debug)]
struct Press {
    index: usize,
    start: Option<(f32, f32)>,
    dragging: bool,
}

pub(super) struct Gallery {
    presets: Vec<TextPreset>,
    worker: Option<TileWorker>,
    /// Slot of the playing tile, -1 for none (shared with the worker sink
    /// so late frames of a tile that stopped are dropped).
    playing: Arc<AtomicI64>,
    play_since: Instant,
    last_frame: Instant,
    /// Wording the stills were drawn with.
    drawn: Vec<String>,
    last_check: Instant,
    press: Option<Press>,
    /// Texts outlined on the lane as the target of the dragged block.
    pub(super) drop_targets: Vec<usize>,
}

impl std::fmt::Debug for Gallery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gallery").finish_non_exhaustive()
    }
}

impl Gallery {
    /// Fills the gallery model and starts the tile worker.
    pub(super) fn new(window: &MainWindow) -> Gallery {
        let presets = presets();
        // Slot (preset index) → (group, position in the group).
        let mut places = Vec::with_capacity(presets.len());
        let groups: Vec<TextBlockGroup> = PresetCategory::ALL
            .iter()
            .enumerate()
            .filter_map(|(g, c)| {
                let tiles: Vec<TextBlockTileData> = presets
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.category == *c)
                    .map(|(i, _)| TextBlockTileData {
                        index: to_i32(i),
                        image: slint::Image::default(),
                        has_image: false,
                    })
                    .collect();
                (!tiles.is_empty()).then(|| TextBlockGroup {
                    category: to_i32(g),
                    tiles: ModelRc::new(VecModel::from(tiles)),
                })
            })
            .collect();
        for (gi, group) in groups.iter().enumerate() {
            for pi in 0..group.tiles.row_count() {
                places.push((gi, pi));
            }
        }
        let s = window.global::<TextGalleryState>();
        s.set_count(to_i32(presets.len()));
        let sizes: Vec<usize> = PresetCategory::ALL
            .iter()
            .map(|c| presets.iter().filter(|p| p.category == *c).count())
            .filter(|n| *n > 0)
            .collect();
        s.on_vertical_neighbour(move |index, columns, down| {
            match (usize::try_from(index), usize::try_from(columns)) {
                (Ok(i), Ok(c)) => to_i32(tg::vertical_neighbour(&sizes, c, i, down)),
                _ => index,
            }
        });
        s.set_groups(ModelRc::new(VecModel::from(groups)));

        let playing = Arc::new(AtomicI64::new(-1));
        let weak = window.as_weak();
        let shown = Arc::clone(&playing);
        let places = Arc::new(places);
        let worker = TileWorker::start(Box::new(move |req, frame| {
            let wanted = |req: &TileRequest, shown: &AtomicI64| {
                let playing = shown.load(Ordering::SeqCst) == i64::try_from(req.slot).unwrap_or(-1);
                req.still != playing
            };
            if !wanted(&req, &shown) {
                return;
            }
            let Some(&(gi, pi)) = places.get(req.slot) else {
                return;
            };
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &frame.rgba,
                frame.width,
                frame.height,
            );
            let shown = Arc::clone(&shown);
            let _ = weak.upgrade_in_event_loop(move |w| {
                if !wanted(&req, &shown) {
                    return;
                }
                let groups = w.global::<TextGalleryState>().get_groups();
                if let Some(g) = groups.row_data(gi)
                    && let Some(mut t) = g.tiles.row_data(pi)
                {
                    t.image = slint::Image::from_rgba8(buffer);
                    t.has_image = true;
                    g.tiles.set_row_data(pi, t);
                }
            });
        }));
        let now = Instant::now();
        Gallery {
            presets,
            worker: Some(worker),
            playing,
            play_since: now,
            last_frame: now,
            drawn: Vec::new(),
            // Check (and draw the stills) on the first tick.
            last_check: now.checked_sub(LANGUAGE_CHECK).unwrap_or(now),
            press: None,
            drop_targets: Vec::new(),
        }
    }
}

/// Connects the `TextGalleryState` callbacks.
pub(super) fn wire(inner: &Rc<RefCell<Inner>>, window: &MainWindow) {
    let s = window.global::<TextGalleryState>();
    macro_rules! on {
        ($setter:ident, |$i:ident $(, $arg:ident)*| $body:expr) => {{
            let inner = Rc::clone(inner);
            s.$setter(move |$($arg),*| {
                run_or_defer(&inner, move |$i| $body);
            });
        }};
    }
    on!(on_activate, |i, idx| i.gallery_activate(idx));
    on!(on_play, |i, idx| i.gallery_play(idx));
    on!(on_tile_pressed, |i, idx| i.gallery_pressed(idx));
    on!(on_tile_dragged, |i, idx, x, y| i.gallery_dragged(idx, x, y));
    on!(on_tile_released, |i, idx, x, y| i
        .gallery_released(idx, x, y));
    on!(on_cancel_drag, |i| i.gallery_cancel_drag());
    on!(on_apply_to_selection, |i| i.gallery_apply_to_selection());
}

fn to_i32(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

impl Inner {
    /// The sample wording of every block in the UI language.
    fn gallery_wordings(&self) -> Vec<String> {
        let Some(w) = self.state() else {
            return Vec::new();
        };
        let labels = w.global::<TextGalleryState>().get_blocks();
        let fallback = w.global::<Strings>().get_new_text().to_string();
        self.gallery
            .presets
            .iter()
            .map(|p| {
                labels
                    .iter()
                    .find(|l| l.key == p.key)
                    .map_or_else(|| fallback.clone(), |l| l.sample.to_string())
            })
            .collect()
    }

    fn gallery_wording(&self, index: usize) -> String {
        self.gallery_wordings()
            .into_iter()
            .nth(index)
            .unwrap_or_default()
    }

    /// Called from the editor tick: the playing tile's next frame, and new
    /// stills when the language changed.
    pub(super) fn gallery_tick(&mut self, now: Instant) {
        if now.duration_since(self.gallery.last_check) >= LANGUAGE_CHECK {
            self.gallery.last_check = now;
            let words = self.gallery_wordings();
            if words != self.gallery.drawn {
                let requests = self
                    .gallery
                    .presets
                    .iter()
                    .zip(&words)
                    .enumerate()
                    .map(|(slot, (p, word))| {
                        let item = tg::preview_item(p, word);
                        TileRequest {
                            slot,
                            t: tg::still_time(&item),
                            item,
                            still: true,
                        }
                    })
                    .collect();
                if let Some(worker) = &self.gallery.worker {
                    worker.request(requests);
                }
                self.gallery.drawn = words;
            }
        }
        let playing = self.gallery.playing.load(Ordering::SeqCst);
        let Ok(slot) = usize::try_from(playing) else {
            return;
        };
        if now.duration_since(self.gallery.last_frame) < FRAME_INTERVAL {
            return;
        }
        self.gallery.last_frame = now;
        let (Some(p), Some(word)) = (self.gallery.presets.get(slot), self.gallery.drawn.get(slot))
        else {
            return;
        };
        let item = tg::preview_item(p, word);
        let t = tg::loop_time(&item, now.duration_since(self.gallery.play_since));
        if let Some(worker) = &self.gallery.worker {
            worker.request(vec![TileRequest {
                slot,
                item,
                t,
                still: false,
            }]);
        }
    }

    /// The tile under the pointer or with the keyboard focus plays (-1:
    /// none); the one that stopped gets its still frame back.
    pub(super) fn gallery_play(&mut self, index: i32) {
        let before = self
            .gallery
            .playing
            .swap(i64::from(index), Ordering::SeqCst);
        self.gallery.play_since = Instant::now();
        self.gallery.last_frame = self.gallery.play_since - FRAME_INTERVAL;
        if let Ok(slot) = usize::try_from(before)
            && before != i64::from(index)
            && let (Some(p), Some(word)) =
                (self.gallery.presets.get(slot), self.gallery.drawn.get(slot))
        {
            let item = tg::preview_item(p, word);
            if let Some(worker) = &self.gallery.worker {
                worker.request(vec![TileRequest {
                    slot,
                    t: tg::still_time(&item),
                    item,
                    still: true,
                }]);
            }
        }
    }

    /// Double-click or Enter: the block at the playhead in the first free
    /// lane, selected (one undo step).
    pub(super) fn gallery_activate(&mut self, index: i32) {
        let Some((slot, p)) = usize::try_from(index)
            .ok()
            .and_then(|i| Some((i, self.gallery.presets.get(i)?.clone())))
        else {
            return;
        };
        let wording = self.gallery_wording(slot);
        let item = tg::text_at_playhead(
            &p,
            &wording,
            self.playhead,
            total_duration(&self.project.clips),
            &self.project.texts,
        );
        self.insert_text(item, false);
    }

    /// "Apply to N texts": the selected block's look on every selected
    /// text (one undo step).
    pub(super) fn gallery_apply_to_selection(&mut self) {
        let Some(index) = self
            .state()
            .map(|w| w.global::<TextGalleryState>().get_selected())
        else {
            return;
        };
        let indices = self.selected_text_indices();
        self.gallery_restyle(index, &indices);
    }

    fn gallery_restyle(&mut self, index: i32, indices: &[usize]) {
        let Some(p) = usize::try_from(index)
            .ok()
            .and_then(|i| self.gallery.presets.get(i))
        else {
            return;
        };
        let entries = tg::apply_entries(p, &self.project.texts, indices);
        if entries.is_empty() {
            return;
        }
        self.end_inline_edit();
        self.apply(Command::SetTexts { entries });
        self.preview_dirty = true;
        self.sync_all();
    }

    pub(super) fn gallery_pressed(&mut self, index: i32) {
        self.gallery.press = usize::try_from(index).ok().map(|index| Press {
            index,
            start: None,
            dragging: false,
        });
    }

    /// What a drop at window point (`x`, `y`) would do; `None` off the
    /// timeline strip.
    fn gallery_drop_at(&self, slot: usize, x: f32, y: f32) -> Option<GalleryDrop> {
        let w = self.state()?;
        let r = w.get_editor_strip_rect();
        if !(x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height) {
            return None;
        }
        let content_x = x - r.x + r.scroll;
        let rows = usize::try_from(w.global::<EditorState>().get_text_rows()).unwrap_or(1);
        let lane = tg::lane_at_y(y - r.y, r.text_top, r.text_row_height, rows);
        let boxes = layout(&self.project.clips, self.pps);
        let (blocks, _) = text_view::text_blocks(&self.project.texts, &self.project.clips, &boxes);
        let time = editor_view::time_at_x(&self.project.clips, &boxes, content_x);
        let drop = tg::drop_at(
            &self.project.texts,
            &blocks,
            &self.text_selection,
            content_x,
            lane,
            time,
        );
        Some(match drop {
            GalleryDrop::Insert { start, lane } => {
                // The block's edges snap to clip edges like a text drag.
                let p = self.gallery.presets.get(slot)?;
                let probe = p.text("", Ticks::ZERO);
                let snapped = text_view::snap_lane_dt(
                    &[probe],
                    LaneGesture::Move,
                    start,
                    &text_view::clip_edges(&self.project.clips),
                    self.pps,
                    self.project.settings.frame_rate,
                    self.snapping,
                );
                GalleryDrop::Insert {
                    start: snapped.dt.max(Ticks::ZERO),
                    lane,
                }
            }
            other => other,
        })
    }

    fn set_drop_targets(&mut self, targets: Vec<usize>) {
        if self.gallery.drop_targets != targets {
            self.gallery.drop_targets = targets;
            self.sync_texts();
        }
    }

    pub(super) fn gallery_dragged(&mut self, index: i32, x: f32, y: f32) {
        let Some(press) = self.gallery.press.as_mut() else {
            return;
        };
        if usize::try_from(index).ok() != Some(press.index) {
            return;
        }
        let start = *press.start.get_or_insert((x, y));
        if !press.dragging {
            if (x - start.0).abs().max((y - start.1).abs()) < crate::library_view::DRAG_THRESHOLD {
                return;
            }
            press.dragging = true;
        }
        let slot = press.index;
        let drop = self.gallery_drop_at(slot, x, y);
        let label = match &drop {
            Some(GalleryDrop::Restyle(t)) => self.state().map(|w| {
                let s = w.global::<Strings>();
                s.set_count(to_i32(t.len()));
                s.get_apply_to_texts()
            }),
            _ => self.state().map(|w| w.global::<Strings>().get_add_text()),
        }
        .unwrap_or_default();
        if let Some(w) = self.state() {
            let sh = w.global::<Shell>();
            sh.set_drag_active(true);
            sh.set_drag_x(x);
            sh.set_drag_y(y);
            sh.set_drag_count(1);
            sh.set_drag_label(label);
            sh.set_drag_over_timeline(drop.is_some());
        }
        let targets = match drop {
            Some(GalleryDrop::Restyle(t)) => t,
            _ => Vec::new(),
        };
        self.set_drop_targets(targets);
    }

    fn gallery_end_drag(&mut self) {
        if let Some(w) = self.state() {
            let sh = w.global::<Shell>();
            sh.set_drag_active(false);
            sh.set_drag_over_timeline(false);
            sh.set_drag_label(slint::SharedString::default());
        }
        self.set_drop_targets(Vec::new());
    }

    pub(super) fn gallery_released(&mut self, index: i32, x: f32, y: f32) {
        let Some(press) = self.gallery.press.take() else {
            return;
        };
        if usize::try_from(index).ok() != Some(press.index) || !press.dragging {
            return;
        }
        let drop = self.gallery_drop_at(press.index, x, y);
        self.gallery_end_drag();
        match drop {
            Some(GalleryDrop::Restyle(targets)) => self.gallery_restyle(index, &targets),
            Some(GalleryDrop::Insert { start, lane }) => {
                let Some(p) = self.gallery.presets.get(press.index).cloned() else {
                    return;
                };
                let wording = self.gallery_wording(press.index);
                let item = tg::dropped_text(&p, &wording, start, lane, &self.project.texts);
                self.insert_text(item, false);
            }
            None => {}
        }
    }

    /// Esc during a drag: nothing is dropped.
    pub(super) fn gallery_cancel_drag(&mut self) {
        if self.gallery.press.take().is_some_and(|p| p.dragging) {
            self.gallery_end_drag();
        }
    }

    /// Selected text count for "Apply to N texts".
    pub(super) fn sync_gallery(&self) {
        if let Some(w) = self.state() {
            w.global::<TextGalleryState>()
                .set_selected_texts(to_i32(self.selected_text_indices().len()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_match_the_presets() {
        i_slint_backend_testing::init_no_event_loop();
        let w = MainWindow::new().unwrap();
        let labels = w.global::<TextGalleryState>().get_blocks();
        let keys: Vec<String> = labels.iter().map(|l| l.key.to_string()).collect();
        let want: Vec<String> = presets().iter().map(|p| p.key.to_owned()).collect();
        assert_eq!(keys, want, "Strings and presets in the same order");
        for l in labels.iter() {
            assert!(!l.name.is_empty() && !l.sample.is_empty(), "{}", l.key);
        }
    }

    /// A real editor on a temporary data folder (no window shown).
    fn editor(dir: &std::path::Path) -> (MainWindow, super::super::EditorController) {
        i_slint_backend_testing::init_no_event_loop();
        let w = MainWindow::new().unwrap();
        let dirs = clipforge_platform::AppDirs {
            config: dir.join("config"),
            data: dir.join("data"),
            cache: dir.join("cache"),
        };
        for d in [&dirs.config, &dirs.data, &dirs.cache] {
            std::fs::create_dir_all(d).unwrap();
        }
        let scheduler = Arc::new(clipforge_jobs::Scheduler::new(1));
        let backends = clipforge_media::Backends::new(None);
        let library = Arc::new(
            clipforge_library::Library::open(&dirs, backends.clone(), Arc::clone(&scheduler))
                .unwrap(),
        );
        let c = super::super::EditorController::new(&w, library, scheduler, backends, dirs, false);
        (w, c)
    }

    #[test]
    fn adding_a_block_closes_the_inline_editor_of_another_text() {
        let dir = tempfile::tempdir().unwrap();
        let (_w, c) = editor(dir.path());
        let mut i = c.inner.borrow_mut();
        i.add_text();
        let first = i.project.texts[0].clone();
        assert_eq!(
            i.editing_text,
            Some(first.id),
            "Cmd/Ctrl+T opens the editor"
        );
        i.gallery_activate(0);
        assert_eq!(i.project.texts.len(), 2);
        let added = i.project.texts[1].clone();
        assert_eq!(i.editing_text, None, "the editor of the first text closed");
        assert_eq!(i.text_selection, vec![added.id]);
        // Typing now goes to the added text only.
        i.text_typed("Hello");
        assert_eq!(i.project.texts[0].text, first.text);
        assert_eq!(i.project.texts[1].text, "Hello");
    }

    #[test]
    fn a_block_added_from_the_gallery_is_one_undo_step() {
        let dir = tempfile::tempdir().unwrap();
        let (_w, c) = editor(dir.path());
        let mut i = c.inner.borrow_mut();
        let p = presets()[3].clone();
        i.gallery_activate(3);
        assert_eq!(i.project.texts.len(), 1);
        let t = &i.project.texts[0];
        assert_eq!(
            (t.style.clone(), t.enter, t.exit),
            (p.style.clone(), p.enter, p.exit)
        );
        i.undo();
        assert!(i.project.texts.is_empty(), "one undo removes it");
    }

    #[test]
    fn gallery_model_groups_every_block_once() {
        i_slint_backend_testing::init_no_event_loop();
        let w = MainWindow::new().unwrap();
        let _g = Gallery::new(&w);
        let s = w.global::<TextGalleryState>();
        let groups = s.get_groups();
        assert_eq!(groups.row_count(), PresetCategory::ALL.len());
        let indices: Vec<i32> = groups
            .iter()
            .flat_map(|g| g.tiles.iter().map(|t| t.index).collect::<Vec<_>>())
            .collect();
        assert_eq!(indices, (0..to_i32(presets().len())).collect::<Vec<_>>());
        assert_eq!(s.get_count(), to_i32(presets().len()));
    }
}
