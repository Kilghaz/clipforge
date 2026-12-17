//! Whole-photo sharpness scores (#30): one idle job drains a queue of
//! photos, decodes each at the analysis size and stores the score in the
//! catalogue. Scores are computed once; unchecked photos stay NULL.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Weak};

use clipforge_core::MediaId;
use clipforge_jobs::{JobContext, JobOutcome, Priority, Progress, Scheduler};
use clipforge_media::sharpness::{ANALYSIS_EDGE, grey, score_grey};
use clipforge_media::{MediaKind, StillDecoder};

use crate::library::{LibraryEvent, Shared, lock};
use crate::record::{CloudState, ProbeState};

/// The pending photos, the ones that failed this session and whether a
/// scoring job is queued or running.
#[derive(Default)]
pub(crate) struct SharpQueue {
    queue: VecDeque<MediaId>,
    failed: HashSet<MediaId>,
    job_active: bool,
}

/// Queues photos for scoring and starts the idle job when none is active.
/// Ids that failed to decode earlier this session are ignored.
pub(crate) fn enqueue(shared: &Arc<Shared>, scheduler: &Weak<Scheduler>, ids: &[MediaId]) {
    let start = {
        let mut q = lock(&shared.sharp);
        for id in ids {
            if !q.failed.contains(id) && !q.queue.contains(id) {
                q.queue.push_back(*id);
            }
        }
        let start = !q.queue.is_empty() && !q.job_active;
        if start {
            q.job_active = true;
        }
        start
    };
    if !start {
        return;
    }
    let Some(scheduler) = scheduler.upgrade() else {
        lock(&shared.sharp).job_active = false;
        return;
    };
    let shared = Arc::clone(shared);
    scheduler.submit(Priority::Idle, "sharpness", move |ctx| {
        run_sharpness(&shared, ctx)
    });
}

/// Forgets earlier decode failures of `ids` (their picture changed).
pub(crate) fn forget_failures(shared: &Shared, ids: &[MediaId]) {
    let mut q = lock(&shared.sharp);
    for id in ids {
        q.failed.remove(id);
    }
}

fn run_sharpness(shared: &Arc<Shared>, ctx: &JobContext) -> JobOutcome {
    let mut done = 0u64;
    loop {
        let (next, total) = {
            let mut q = lock(&shared.sharp);
            let next = q.queue.pop_front();
            if next.is_none() {
                q.job_active = false;
            }
            (next, done + q.queue.len() as u64 + 1)
        };
        let Some(id) = next else {
            return Ok(());
        };
        if let Err(e) = ctx.check() {
            // Leave the rest queued; the next enqueue starts a new job.
            lock(&shared.sharp).queue.push_front(id);
            lock(&shared.sharp).job_active = false;
            return Err(e.into());
        }
        ctx.progress(Progress::of(done, total, ""));
        score_one(shared, id);
        done += 1;
    }
}

fn score_one(shared: &Arc<Shared>, id: MediaId) {
    let Ok(record) = lock(&shared.catalogue).get(id) else {
        return;
    };
    if record.kind != MediaKind::Photo
        || record.probe != ProbeState::Done
        || record.cloud_state == CloudState::Placeholder
        || record.organise.missing
        || record.sharpness.is_some()
    {
        return;
    }
    let path = if record.picture_path().is_file() {
        record.picture_path().to_path_buf()
    } else {
        record.path.clone()
    };
    match shared.backends.decode_scaled(&path, ANALYSIS_EDGE) {
        Ok(img) => {
            let score = score_grey(
                &grey(&img.rgba, img.width, img.height),
                img.width,
                img.height,
            );
            match lock(&shared.catalogue).set_sharpness_if_current(
                id,
                score,
                record.organise.cleaned.as_deref(),
            ) {
                Ok(true) => {}
                // The picture changed while we decoded: its own job follows.
                Ok(false) => return,
                Err(e) => {
                    tracing::warn!(%id, error = %e, "could not store sharpness");
                    return;
                }
            }
            let _ = shared.events.send(LibraryEvent::ItemUpdated(id));
        }
        Err(e) => {
            tracing::debug!(%id, error = %e, "sharpness: decode failed");
            lock(&shared.sharp).failed.insert(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::ThumbCache;
    use crate::catalogue::Catalogue;
    use crate::library::Library;
    use crate::query::Query;
    use clipforge_media::Backends;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    fn library(dir: &std::path::Path) -> Library {
        Library::with_parts(
            Catalogue::open_in_memory().unwrap(),
            ThumbCache::new(dir.join("thumbs")),
            Backends::discover(),
            Arc::new(Scheduler::new(0)),
        )
    }

    fn run_all(lib: &Library) {
        while lib.scheduler().run_one() {}
    }

    fn imported() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![fixtures()]);
        run_all(&lib);
        (dir, lib)
    }

    fn by_name(lib: &Library, name: &str) -> crate::MediaRecord {
        let cat = lib.catalogue();
        let ids = cat.query_ids(&Query::all()).unwrap();
        ids.into_iter()
            .map(|id| cat.get(id).unwrap())
            .find(|r| r.path.file_name().is_some_and(|n| n == name))
            .unwrap()
    }

    #[test]
    fn every_decodable_photo_gets_a_score_and_nothing_else() {
        let (_d, lib) = imported();
        for n in [
            "photo_landscape.jpg",
            "photo_portrait.png",
            "photo_square.tif",
        ] {
            assert!(by_name(&lib, n).sharpness.is_some(), "{n}");
        }
        for n in [
            "video_sdr_h264.mp4",
            "audio_mono.wav",
            "broken_truncated.jpg",
        ] {
            assert_eq!(by_name(&lib, n).sharpness, None, "{n}");
        }
    }

    #[test]
    fn a_failed_decode_is_not_retried_this_session() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let file = media.join("a.jpg");
        std::fs::copy(fixtures().join("photo_landscape.jpg"), &file).unwrap();
        let lib = library(dir.path());
        lib.import(vec![media]);
        run_all(&lib);
        let id = lib.catalogue().query_ids(&Query::all()).unwrap()[0];
        // Probed fine, but the pixels are unreadable by the time we score.
        std::fs::write(&file, b"not a picture").unwrap();
        lib.rescore(&[id]);
        run_all(&lib);
        assert_eq!(lib.catalogue().get(id).unwrap().sharpness, None);
        assert!(lock(&lib.shared.sharp).failed.contains(&id));
        enqueue(&lib.shared, &lib.shared.scheduler, &[id]);
        assert!(lock(&lib.shared.sharp).queue.is_empty());
        assert_eq!(lib.scheduler().queued(), 0);
    }

    #[test]
    fn a_stored_score_is_not_recomputed_but_rescore_does() {
        let (_d, lib) = imported();
        let id = by_name(&lib, "photo_landscape.jpg").id;
        lib.catalogue().set_sharpness(id, Some(7)).unwrap();
        enqueue(&lib.shared, &lib.shared.scheduler, &[id]);
        run_all(&lib);
        assert_eq!(lib.catalogue().get(id).unwrap().sharpness, Some(7));
        lib.rescore(&[id]);
        assert_eq!(lib.catalogue().get(id).unwrap().sharpness, None);
        run_all(&lib);
        assert_ne!(lib.catalogue().get(id).unwrap().sharpness, Some(7));
        assert!(lib.catalogue().get(id).unwrap().sharpness.is_some());
    }

    #[test]
    fn a_score_of_the_old_picture_is_not_stored_after_a_cleaned_copy() {
        let (_d, lib) = imported();
        let rec = by_name(&lib, "photo_landscape.jpg");
        let id = rec.id;
        lib.rescore(&[id]);
        let mut cat = lib.catalogue();
        assert_eq!(cat.get(id).unwrap().sharpness, None);
        // The job decoded the original; then a cleaned copy was set.
        cat.set_cleaned(&[id], Some(&rec.path)).unwrap();
        assert!(!cat.set_sharpness_if_current(id, 50, None).unwrap());
        assert_eq!(cat.get(id).unwrap().sharpness, None);
        // The score of the cleaned picture is stored once.
        assert!(
            cat.set_sharpness_if_current(id, 60, Some(&rec.path))
                .unwrap()
        );
        assert!(
            !cat.set_sharpness_if_current(id, 70, Some(&rec.path))
                .unwrap()
        );
        assert_eq!(cat.get(id).unwrap().sharpness, Some(60));
    }

    #[test]
    fn cancelling_stops_before_the_next_item_and_keeps_the_queue() {
        let (_d, lib) = imported();
        let ids = lib.catalogue().photos_without_sharpness().unwrap();
        assert!(ids.is_empty());
        let photos: Vec<MediaId> = ["photo_landscape.jpg", "photo_portrait.png"]
            .iter()
            .map(|n| by_name(&lib, n).id)
            .collect();
        lib.rescore(&photos);
        // Replace the queued job by one that is cancelled before it starts.
        lib.scheduler().cancel_all_queued();
        let shared = Arc::clone(&lib.shared);
        lib.scheduler()
            .submit(Priority::Idle, "sharpness", move |ctx| {
                ctx.token.cancel();
                run_sharpness(&shared, ctx)
            });
        run_all(&lib);
        for id in &photos {
            assert_eq!(lib.catalogue().get(*id).unwrap().sharpness, None);
        }
        assert_eq!(lock(&lib.shared.sharp).queue.len(), 2);
        assert!(!lock(&lib.shared.sharp).job_active);
        // The next enqueue starts over and finishes the work.
        enqueue(&lib.shared, &lib.shared.scheduler, &photos);
        run_all(&lib);
        for id in &photos {
            assert!(lib.catalogue().get(*id).unwrap().sharpness.is_some());
        }
    }

    #[test]
    fn reopening_with_scored_photos_queues_no_job() {
        let (_d, lib) = imported();
        assert!(
            lib.catalogue()
                .photos_without_sharpness()
                .unwrap()
                .is_empty()
        );
        lib.schedule_sharpness_backfill();
        assert!(!lock(&lib.shared.sharp).job_active);
        assert_eq!(lib.scheduler().queued(), 0);
    }

    #[test]
    fn an_item_update_is_sent_per_scored_photo() {
        let (_d, lib) = imported();
        let id = by_name(&lib, "photo_square.tif").id;
        let _: Vec<_> = lib.events().try_iter().collect();
        lib.rescore(&[id]);
        run_all(&lib);
        let n = lib
            .events()
            .try_iter()
            .filter(|e| *e == LibraryEvent::ItemUpdated(id))
            .count();
        assert_eq!(n, 1);
    }
}
