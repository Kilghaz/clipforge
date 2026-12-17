//! Decoded preview stills for the preview worker (#24): a byte-bounded LRU
//! filled by decode jobs off the UI thread, so the editor never decodes a
//! picture while the user is scrubbing or jumping between photos.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use clipforge_core::MediaId;
use clipforge_jobs::{JobError, JobId, Priority, Scheduler};
use clipforge_render::SourceImage;

use crate::lru::ByteLru;

/// What the loader knows about one picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StillState {
    Ready,
    Loading,
    Failed,
    Unknown,
}

struct State {
    images: ByteLru<MediaId, SourceImage>,
    loading: HashMap<MediaId, JobId>,
    failed: HashSet<MediaId>,
    loaded: Vec<MediaId>,
    /// Bumped by `remove`: a decode that started earlier is stale.
    epochs: HashMap<MediaId, u64>,
}

struct Shared {
    state: Mutex<State>,
    /// Bumped by `clear`; a job only publishes if it still matches.
    generation: AtomicU64,
    budget: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub(crate) struct PreviewStills {
    shared: Arc<Shared>,
}

impl PreviewStills {
    #[must_use]
    pub(crate) fn new(budget: u64) -> PreviewStills {
        PreviewStills {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    images: ByteLru::new(budget),
                    loading: HashMap::new(),
                    failed: HashSet::new(),
                    loaded: Vec::new(),
                    epochs: HashMap::new(),
                }),
                generation: AtomicU64::new(0),
                budget,
            }),
        }
    }

    /// LRU lookup (worker thread). Never decodes.
    pub(crate) fn get(&self, id: MediaId) -> Option<SourceImage> {
        lock(&self.shared.state).images.get(&id)
    }

    pub(crate) fn state(&self, id: MediaId) -> StillState {
        let st = lock(&self.shared.state);
        if st.images.contains(&id) {
            StillState::Ready
        } else if st.loading.contains_key(&id) {
            StillState::Loading
        } else if st.failed.contains(&id) {
            StillState::Failed
        } else {
            StillState::Unknown
        }
    }

    /// Queues a decode of `path` at `priority` unless `id` is ready or
    /// already loading (a queued job is re-prioritised instead).
    pub(crate) fn load(
        &self,
        scheduler: &Scheduler,
        id: MediaId,
        path: PathBuf,
        priority: Priority,
    ) {
        let mut st = lock(&self.shared.state);
        if st.images.contains(&id) {
            return;
        }
        if let Some(job) = st.loading.get(&id) {
            // A running job cannot be re-prioritised; that is fine.
            scheduler.reprioritize(*job, priority);
            return;
        }
        st.failed.remove(&id);
        let generation = self.shared.generation.load(Ordering::SeqCst);
        let epoch = st.epochs.get(&id).copied().unwrap_or(0);
        let guard = JobGuard {
            shared: Arc::clone(&self.shared),
            id,
            generation,
            epoch,
            done: false,
        };
        // The lock is held across `submit` so the job cannot finish (and
        // touch `loading`) before its id is recorded below.
        let handle = scheduler.submit(priority, "preview still", move |ctx| {
            // Capture the whole guard, not just a field of it.
            let mut guard = guard;
            let shared = Arc::clone(&guard.shared);
            ctx.check()?;
            let decoded = image::open(&path).map(|img| {
                let rgba = img.into_rgba8();
                let (width, height) = rgba.dimensions();
                SourceImage {
                    width,
                    height,
                    rgba: Arc::new(rgba.into_raw()),
                }
            });
            ctx.check()?;
            let mut st = lock(&shared.state);
            if shared.generation.load(Ordering::SeqCst) != generation
                || st.epochs.get(&id).copied().unwrap_or(0) != epoch
            {
                return Err(JobError::Cancelled);
            }
            guard.done = true;
            st.loading.remove(&id);
            st.loaded.push(id);
            match decoded {
                Ok(image) => {
                    let bytes = u64::from(image.width) * u64::from(image.height) * 4;
                    st.images.insert(id, image, bytes);
                    Ok(())
                }
                Err(e) => {
                    st.failed.insert(id);
                    Err(JobError::Failed(e.to_string()))
                }
            }
        });
        st.loading.insert(id, handle.id);
    }

    /// Forgets everything about `id` because its pixels changed: the decoded
    /// picture, a failure mark and a decode that is queued or running (its
    /// result is dropped). The next request decodes it again.
    pub(crate) fn remove(&self, scheduler: &Scheduler, id: MediaId) {
        let job = {
            let mut st = lock(&self.shared.state);
            *st.epochs.entry(id).or_insert(0) += 1;
            st.images.remove(&id);
            st.failed.remove(&id);
            st.loading.remove(&id)
        };
        if let Some(job) = job {
            scheduler.cancel(job);
        }
    }

    /// The still cannot be loaded (thumbnail failed or unavailable).
    pub(crate) fn mark_failed(&self, id: MediaId) {
        let mut st = lock(&self.shared.state);
        if st.failed.insert(id) {
            st.loaded.push(id);
        }
    }

    /// Ids decoded since the last call (UI thread, from `tick`).
    pub(crate) fn take_loaded(&self) -> Vec<MediaId> {
        std::mem::take(&mut lock(&self.shared.state).loaded)
    }

    /// Forget everything and drop results of jobs still running (project
    /// closed or another one opened).
    pub(crate) fn clear(&self) {
        let mut st = lock(&self.shared.state);
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        st.images = ByteLru::new(self.shared.budget);
        st.loading.clear();
        st.failed.clear();
        st.loaded.clear();
    }
}

/// Lives inside the decode job. If the job ends without publishing (it was
/// cancelled while queued or running, or the decode panicked) the picture is
/// marked failed and reported, so nobody waits for it forever.
struct JobGuard {
    shared: Arc<Shared>,
    id: MediaId,
    generation: u64,
    epoch: u64,
    done: bool,
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let mut st = lock(&self.shared.state);
        if self.shared.generation.load(Ordering::SeqCst) == self.generation
            && st.epochs.get(&self.id).copied().unwrap_or(0) == self.epoch
        {
            st.loading.remove(&self.id);
            if st.failed.insert(self.id) {
                st.loaded.push(self.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic)]
    use super::*;
    use crate::test_support::fixture;

    const ONE_PICTURE: u64 = 4_000_000;

    fn run_all(scheduler: &Scheduler) {
        while scheduler.run_one() {}
    }

    #[test]
    fn get_never_decodes() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(ONE_PICTURE);
        let id = MediaId::new();
        assert!(stills.get(id).is_none());
        assert_eq!(stills.state(id), StillState::Unknown);
        assert_eq!(scheduler.queued(), 0);
    }

    #[test]
    fn load_decodes_off_the_calling_thread() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(100_000_000);
        let id = MediaId::new();
        stills.load(
            &scheduler,
            id,
            fixture("photo_landscape.jpg"),
            Priority::Interactive,
        );
        assert_eq!(stills.state(id), StillState::Loading);
        assert_eq!(scheduler.queued(), 1);
        assert!(stills.get(id).is_none());
        run_all(&scheduler);
        assert_eq!(stills.state(id), StillState::Ready);
        let image = stills.get(id).unwrap();
        assert!(image.width > 0 && image.height > 0);
        assert_eq!(stills.take_loaded(), vec![id]);
        assert!(stills.take_loaded().is_empty());
        // Already ready: nothing is queued again.
        stills.load(
            &scheduler,
            id,
            fixture("photo_landscape.jpg"),
            Priority::Interactive,
        );
        assert_eq!(scheduler.queued(), 0);
    }

    #[test]
    fn loading_twice_reprioritises_instead_of_queueing_again() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(100_000_000);
        let id = MediaId::new();
        for priority in [Priority::Idle, Priority::Interactive] {
            stills.load(&scheduler, id, fixture("photo_landscape.jpg"), priority);
            assert_eq!(scheduler.queued(), 1);
        }
        run_all(&scheduler);
        assert_eq!(stills.state(id), StillState::Ready);
    }

    #[test]
    fn a_broken_file_is_marked_failed() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(100_000_000);
        let id = MediaId::new();
        stills.load(
            &scheduler,
            id,
            fixture("broken_truncated.jpg"),
            Priority::Interactive,
        );
        run_all(&scheduler);
        assert_eq!(stills.state(id), StillState::Failed);
        assert!(stills.get(id).is_none());
        assert_eq!(stills.take_loaded(), vec![id]);
    }

    #[test]
    fn mark_failed_is_reported_once() {
        let stills = PreviewStills::new(1);
        let id = MediaId::new();
        stills.mark_failed(id);
        stills.mark_failed(id);
        assert_eq!(stills.state(id), StillState::Failed);
        assert_eq!(stills.take_loaded(), vec![id]);
    }

    #[test]
    fn clear_drops_results_of_running_jobs() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(100_000_000);
        let id = MediaId::new();
        stills.load(
            &scheduler,
            id,
            fixture("photo_landscape.jpg"),
            Priority::Interactive,
        );
        stills.clear();
        run_all(&scheduler);
        assert_eq!(stills.state(id), StillState::Unknown);
        assert!(stills.get(id).is_none());
        assert!(stills.take_loaded().is_empty());
    }

    #[test]
    fn the_lru_stays_within_its_budget() {
        let scheduler = Scheduler::new(0);
        // One decoded picture is far larger than one byte: only the newest stays.
        let stills = PreviewStills::new(1);
        let (a, b) = (MediaId::new(), MediaId::new());
        stills.load(
            &scheduler,
            a,
            fixture("photo_landscape.jpg"),
            Priority::Interactive,
        );
        run_all(&scheduler);
        stills.load(
            &scheduler,
            b,
            fixture("photo_portrait.png"),
            Priority::Interactive,
        );
        run_all(&scheduler);
        assert!(stills.get(a).is_none(), "the first was evicted");
        assert!(stills.get(b).is_some());
        assert_eq!(stills.state(a), StillState::Unknown);
    }

    #[test]
    fn a_job_cancelled_while_queued_ends_as_failed() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(100_000_000);
        let id = MediaId::new();
        stills.load(
            &scheduler,
            id,
            fixture("photo_landscape.jpg"),
            Priority::Interactive,
        );
        scheduler.cancel_all_queued();
        run_all(&scheduler);
        assert_eq!(stills.state(id), StillState::Failed);
        assert_eq!(stills.take_loaded(), vec![id]);
        assert!(stills.take_loaded().is_empty());
    }

    #[test]
    fn a_panicking_decode_ends_as_failed() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(100_000_000);
        let id = MediaId::new();
        let guard = JobGuard {
            shared: Arc::clone(&stills.shared),
            id,
            generation: 0,
            epoch: 0,
            done: false,
        };
        let handle = scheduler.submit(Priority::Interactive, "preview still", move |_| {
            let _guard = guard;
            panic!("decoder blew up");
        });
        lock(&stills.shared.state).loading.insert(id, handle.id);
        run_all(&scheduler);
        assert_eq!(stills.state(id), StillState::Failed);
        assert_eq!(stills.take_loaded(), vec![id]);
        assert!(stills.take_loaded().is_empty());
    }

    #[test]
    fn remove_drops_the_picture_and_a_decode_still_in_flight() {
        let scheduler = Scheduler::new(0);
        let stills = PreviewStills::new(100_000_000);
        let id = MediaId::new();
        stills.load(
            &scheduler,
            id,
            fixture("photo_landscape.jpg"),
            Priority::Interactive,
        );
        stills.remove(&scheduler, id);
        run_all(&scheduler);
        assert_eq!(
            stills.state(id),
            StillState::Unknown,
            "stale decode dropped"
        );
        stills.load(
            &scheduler,
            id,
            fixture("photo_landscape.jpg"),
            Priority::Interactive,
        );
        run_all(&scheduler);
        assert_eq!(stills.state(id), StillState::Ready);
        stills.remove(&scheduler, id);
        assert_eq!(stills.state(id), StillState::Unknown);
    }
}
