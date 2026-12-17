//! Tile pictures for the text gallery: a block drawn small over a neutral
//! grey with the real text renderer (CPU), on a worker thread so the UI
//! thread only uploads finished pictures (AGENTS.md rule 4).
//!
//! Requests coalesce: the playing tile keeps only its newest frame; still
//! frames queue and are drawn when no animation frame waits.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use clipforge_core::Ticks;
use clipforge_core::text::TextItem;
use clipforge_render::Frame;
use clipforge_render::text::TextRenderer;
use clipforge_render::text_motion::{draw_text, text_draw};

/// Tile picture size in pixels (2× a 160 × 90 tile).
pub(crate) const TILE_SIZE: (u32, u32) = (320, 180);

/// The neutral picture behind a block: a soft vertical grey ramp, light
/// enough for dark text and dark enough for white (both ≥ 4:1 at its
/// middle).
#[must_use]
pub(crate) fn backdrop((w, h): (u32, u32)) -> Frame {
    let mut f = Frame::black(w, h);
    for y in 0..h {
        // 124 at the top to 100 at the bottom.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let v = (124.0 - 24.0 * f64::from(y) / f64::from(h.max(1))) as u8;
        let row = (y * w * 4) as usize;
        for px in f.rgba[row..row + (w * 4) as usize].as_chunks_mut::<4>().0 {
            *px = [v, v.saturating_add(3), v.saturating_add(8), 255];
        }
    }
    f
}

/// The block `item` at time `t` over the backdrop.
#[must_use]
pub(crate) fn render_tile(renderer: &TextRenderer, item: &TextItem, t: Ticks) -> Frame {
    let size = TILE_SIZE;
    let mut frame = backdrop(size);
    if let Some(img) = renderer.image(item, size)
        && let Some(d) = text_draw(item, &img, t, size)
    {
        let (img, d) = renderer.resolve(&img, d);
        draw_text(&mut frame, &img, &d);
    }
    frame
}

/// One picture to draw: tile slot, the text and the time.
#[derive(Clone, Debug)]
pub(crate) struct TileRequest {
    pub slot: usize,
    pub item: TextItem,
    pub t: Ticks,
    /// A still frame (queued) or an animation frame (newest wins).
    pub still: bool,
}

#[derive(Default)]
struct Queue {
    stills: VecDeque<TileRequest>,
    playing: Option<TileRequest>,
}

struct Shared {
    queue: Mutex<Queue>,
    stop: AtomicBool,
    cv: Condvar,
}

/// Called on the worker thread with each finished picture.
pub(crate) type TileSink = Box<dyn Fn(TileRequest, Frame) + Send>;

pub(crate) struct TileWorker {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for TileWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileWorker").finish_non_exhaustive()
    }
}

impl TileWorker {
    pub(crate) fn start(sink: TileSink) -> TileWorker {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            stop: AtomicBool::new(false),
            cv: Condvar::new(),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("clipforge-text-tiles".into())
            .spawn(move || {
                // Blocks use only the bundled fonts: no system catalogue.
                let renderer = TextRenderer::with_system_fonts(false);
                loop {
                    let request = {
                        let Ok(mut q) = worker.queue.lock() else {
                            return;
                        };
                        loop {
                            if worker.stop.load(Ordering::SeqCst) {
                                return;
                            }
                            if let Some(r) = q.playing.take().or_else(|| q.stills.pop_front()) {
                                break r;
                            }
                            let Ok(g) = worker.cv.wait(q) else { return };
                            q = g;
                        }
                    };
                    let frame = render_tile(&renderer, &request.item, request.t);
                    sink(request, frame);
                }
            })
            .ok();
        TileWorker { shared, thread }
    }

    /// Queues pictures; still frames replace the queued stills, an
    /// animation frame replaces the waiting one.
    pub(crate) fn request(&self, requests: Vec<TileRequest>) {
        if let Ok(mut q) = self.shared.queue.lock() {
            let (stills, playing): (Vec<_>, Vec<_>) = requests.into_iter().partition(|r| r.still);
            if !stills.is_empty() {
                q.stills = stills.into();
            }
            if let Some(p) = playing.into_iter().last() {
                q.playing = Some(p);
            }
        }
        self.shared.cv.notify_one();
    }
}

impl Drop for TileWorker {
    fn drop(&mut self) {
        // Set the flag under the queue lock: otherwise the notify can land
        // between the worker's stop check and its `wait`, and the worker
        // sleeps for ever while `join` waits for it (lost wake-up).
        // The guard (or the poisoned one inside the error) is held until
        // the end of this block.
        {
            let _queue = self.shared.queue.lock();
            self.shared.stop.store(true, Ordering::SeqCst);
        }
        self.shared.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use clipforge_core::text_preset::{TextPreset, presets};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    // Not `text_gallery::preview_item`: this file is also part of the
    // screenshot tool, which has no `text_gallery`.
    fn preview_item(p: &TextPreset, wording: &str) -> TextItem {
        p.text(wording, Ticks::ZERO)
    }

    fn still_time(item: &TextItem) -> Ticks {
        item.enter.duration
    }

    #[test]
    fn every_block_draws_text_over_the_backdrop() {
        let renderer = TextRenderer::with_system_fonts(false);
        let plain = backdrop(TILE_SIZE);
        for p in presets() {
            let item = preview_item(&p, "Sample");
            let frame = render_tile(&renderer, &item, still_time(&item));
            assert_eq!((frame.width, frame.height), TILE_SIZE);
            assert_ne!(frame.rgba, plain.rgba, "{} draws something", p.key);
        }
    }

    #[test]
    fn a_still_tile_is_cheap() {
        let renderer = TextRenderer::with_system_fonts(false);
        let item = preview_item(&presets()[0], "Sample");
        let _ = render_tile(&renderer, &item, Ticks::ZERO); // fonts load
        let start = Instant::now();
        for i in 0..10 {
            let _ = render_tile(&renderer, &item, Ticks::from_millis(i * 40));
        }
        // Generous for debug builds on CI; the budget is "a few ms" in release.
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn worker_draws_stills_and_the_newest_animation_frame() {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = TileWorker::start(Box::new(move |r, f| {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send((r.slot, r.still, f.width));
            }
        }));
        let item = preview_item(&presets()[0], "Sample");
        let req = |slot, still| TileRequest {
            slot,
            item: item.clone(),
            t: Ticks::ZERO,
            still,
        };
        worker.request(vec![req(0, true), req(1, true)]);
        let mut got = Vec::new();
        while got.len() < 2 {
            got.push(
                rx.recv_timeout(Duration::from_secs(20))
                    .expect("a tile arrives"),
            );
        }
        assert_eq!(got, vec![(0, true, 320), (1, true, 320)]);
        worker.request(vec![req(5, false)]);
        let r = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("a frame arrives");
        assert_eq!(r, (5, false, 320));
    }
}
