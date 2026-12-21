//! The library facade: catalogue + cache + background jobs.
//!
//! The UI talks to [`Library`] only. Slow work (enumeration, fingerprints,
//! probing, thumbnails) runs as jobs on the shared [`Scheduler`]; results
//! arrive as [`LibraryEvent`]s on a channel the UI drains on its thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use clipforge_core::MediaId;
use clipforge_jobs::{
    JobContext, JobError, JobHandle, JobId, JobOutcome, Priority, Progress, Scheduler,
};
use clipforge_media::{Backends, Prober, StillDecoder};
use clipforge_platform::AppDirs;
use crossbeam_channel::{Receiver, Sender, unbounded};

use crate::cache::ThumbCache;
use crate::catalogue::Catalogue;
use crate::error::Result as LibResult;
use crate::import;
use crate::organise::{DeletedFolder, WatchedRoot};
use crate::record::{CloudState, FolderId, ThumbLevel, ThumbRecord};

/// Items registered per catalogue transaction during import.
const IMPORT_BATCH: usize = 200;
/// Items probed per background job.
const PROBE_BATCH: usize = 25;
/// Quiet time after the last file system event before a watched folder is
/// rescanned (a copy of many files arrives as a burst).
const WATCH_DEBOUNCE: std::time::Duration = std::time::Duration::from_secs(2);
/// Thumbnail cache size the app trims to at startup (2 GB).
pub const DEFAULT_CACHE_CAP_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The answer to a thumbnail request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThumbRequest {
    /// On disk now.
    Ready(PathBuf),
    /// A job is queued or running; `ThumbReady` / `ThumbFailed` follows.
    Pending,
    /// Can never be made (audio, cloud placeholder, failed probe, failed
    /// before, not in the library).
    Unavailable,
}

/// What the UI hears about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryEvent {
    ImportStarted {
        total: usize,
    },
    ImportProgress {
        done: usize,
        total: usize,
    },
    /// New rows exist in the catalogue (not probed yet).
    ItemsAdded(Vec<MediaId>),
    ImportFinished {
        added: usize,
        existing: usize,
        failed: usize,
    },
    /// Probe finished (successfully or not); re-read the record.
    ItemUpdated(MediaId),
    ThumbReady {
        id: MediaId,
        level: ThumbLevel,
        path: PathBuf,
    },
    ThumbFailed {
        id: MediaId,
        level: ThumbLevel,
        message: String,
    },
    /// Cloud download running: files and bytes so far.
    DownloadProgress {
        files_done: usize,
        files_total: usize,
        bytes_done: u64,
        bytes_total: u64,
    },
    /// A rescan of watched folders found changes: files added, files that
    /// vanished, files that came back or moved.
    RescanFinished {
        added: usize,
        missing: usize,
        found: usize,
    },
    /// Cloud download ended (also when cancelled).
    DownloadFinished {
        downloaded: usize,
        failed: usize,
        cancelled: bool,
    },
}

pub(crate) struct Shared {
    pub(crate) catalogue: Mutex<Catalogue>,
    cache: ThumbCache,
    pub(crate) backends: Backends,
    pub(crate) events: Sender<LibraryEvent>,
    thumb_jobs: Mutex<HashMap<(MediaId, ThumbLevel), JobId>>,
    /// Thumbnails that failed this session; not retried until the item
    /// changes (relink, re-probe) or the app restarts.
    failed_thumbs: Mutex<HashSet<(MediaId, ThumbLevel)>>,
    /// The live watcher over the watched roots (`watch`).
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// Photos waiting for a sharpness score (`sharpness.rs`).
    pub(crate) sharp: Mutex<crate::sharpness::SharpQueue>,
    /// For jobs that start further jobs (a probed photo queues its score).
    pub(crate) scheduler: std::sync::Weak<Scheduler>,
}

/// Owns the catalogue and drives all library work.
pub struct Library {
    pub(crate) shared: Arc<Shared>,
    scheduler: Arc<Scheduler>,
    events_rx: Receiver<LibraryEvent>,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("cache", &self.shared.cache.root())
            .finish()
    }
}

impl Library {
    /// Opens the catalogue under `dirs.data` and the cache under `dirs.cache`.
    pub fn open(
        dirs: &AppDirs,
        backends: Backends,
        scheduler: Arc<Scheduler>,
    ) -> LibResult<Library> {
        let catalogue = Catalogue::open(&dirs.data.join("library.sqlite"))?;
        let cache = ThumbCache::new(dirs.cache.join("thumbs"));
        let lib = Self::with_parts(catalogue, cache, backends, scheduler);
        lib.schedule_cache_trim(DEFAULT_CACHE_CAP_BYTES);
        Ok(lib)
    }

    /// Like [`Library::open`], but a damaged catalogue (not one from a newer
    /// version) is moved aside as `library.sqlite.damaged-<ms>` and a fresh
    /// one started: the library is an index of files that stay where they
    /// are, so the app starts and the user re-adds folders. Returns where
    /// the damaged file went.
    pub fn open_recovering(
        dirs: &AppDirs,
        backends: Backends,
        scheduler: Arc<Scheduler>,
    ) -> LibResult<(Library, Option<PathBuf>)> {
        let path = dirs.data.join("library.sqlite");
        match Catalogue::open(&path) {
            Ok(_) => Ok((Self::open(dirs, backends, scheduler)?, None)),
            Err(e @ crate::LibraryError::SchemaTooNew { .. }) => Err(e),
            Err(e) => {
                tracing::error!(error = %e, "library catalogue is damaged; starting a fresh one");
                let aside = path.with_file_name(format!("library.sqlite.damaged-{}", now_ms()));
                std::fs::rename(&path, &aside)?;
                for suffix in ["-wal", "-shm"] {
                    let side = dirs.data.join(format!("library.sqlite{suffix}"));
                    let _ = std::fs::remove_file(side);
                }
                Ok((Self::open(dirs, backends, scheduler)?, Some(aside)))
            }
        }
    }

    /// Trims the thumbnail cache to `max_bytes` in an idle job.
    pub fn schedule_cache_trim(&self, max_bytes: u64) {
        let shared = Arc::clone(&self.shared);
        self.scheduler
            .submit(Priority::Idle, "cache-trim", move |ctx| {
                ctx.check()?;
                match shared.cache.evict_to(max_bytes) {
                    Ok(removed) if removed > 0 => {
                        tracing::info!(removed, "trimmed thumbnail cache")
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "cache trim failed"),
                }
                Ok(())
            });
    }

    /// Assembles a library from parts (tests, previews).
    #[must_use]
    pub fn with_parts(
        catalogue: Catalogue,
        cache: ThumbCache,
        backends: Backends,
        scheduler: Arc<Scheduler>,
    ) -> Library {
        let (events, events_rx) = unbounded();
        let shared = Arc::new(Shared {
            catalogue: Mutex::new(catalogue),
            cache,
            backends,
            events,
            thumb_jobs: Mutex::new(HashMap::new()),
            failed_thumbs: Mutex::new(HashSet::new()),
            watcher: Mutex::new(None),
            sharp: Mutex::new(crate::sharpness::SharpQueue::default()),
            scheduler: Arc::downgrade(&scheduler),
        });
        let lib = Library {
            shared,
            scheduler,
            events_rx,
        };
        lib.schedule_sharpness_backfill();
        lib
    }

    /// Queues every probed photo that has no sharpness score yet.
    pub(crate) fn schedule_sharpness_backfill(&self) {
        let ids = lock(&self.shared.catalogue)
            .photos_without_sharpness()
            .unwrap_or_default();
        crate::sharpness::enqueue(&self.shared, &self.shared.scheduler, &ids);
    }

    /// Clears the sharpness score of `ids` and measures them again in the
    /// idle job (the picture changed, e.g. a cleaned photo).
    pub fn rescore(&self, ids: &[MediaId]) {
        {
            let mut cat = lock(&self.shared.catalogue);
            for id in ids {
                if let Err(e) = cat.set_sharpness(*id, None) {
                    tracing::warn!(%id, error = %e, "could not clear sharpness");
                }
            }
        }
        crate::sharpness::forget_failures(&self.shared, ids);
        crate::sharpness::enqueue(&self.shared, &self.shared.scheduler, ids);
    }

    /// Direct, synchronous access to the catalogue for queries. Keep the
    /// guard short-lived: jobs need the same lock.
    pub fn catalogue(&self) -> MutexGuard<'_, Catalogue> {
        lock(&self.shared.catalogue)
    }

    #[must_use]
    pub fn cache(&self) -> &ThumbCache {
        &self.shared.cache
    }

    #[must_use]
    pub fn events(&self) -> &Receiver<LibraryEvent> {
        &self.events_rx
    }

    #[must_use]
    pub fn scheduler(&self) -> &Arc<Scheduler> {
        &self.scheduler
    }

    /// Registers files and folders. Returns immediately; progress arrives as
    /// events. New items are probed afterwards in background jobs.
    pub fn import(&self, roots: Vec<PathBuf>) -> JobHandle {
        self.import_into(roots, None)
    }

    /// Like [`Library::import`], putting new items into the virtual
    /// `folder`. Imported folders are remembered and watched (ADR-0013).
    pub fn import_into(&self, roots: Vec<PathBuf>, folder: Option<FolderId>) -> JobHandle {
        {
            let mut cat = lock(&self.shared.catalogue);
            for root in roots.iter().filter(|r| r.is_dir()) {
                let _ = cat.add_watched_root(root, folder, now_ms());
            }
        }
        if lock(&self.shared.watcher).is_some() {
            self.watch();
        }
        let shared = Arc::clone(&self.shared);
        let scheduler = Arc::clone(&self.scheduler);
        self.scheduler.submit(Priority::Soon, "import", move |ctx| {
            run_import(&shared, &scheduler, ctx, &roots, folder)
        })
    }

    /// Rescans every watched folder in the background (at startup): new
    /// files are added, vanished ones marked missing, moved ones relinked.
    pub fn rescan_watched(&self) -> Option<JobHandle> {
        let roots = lock(&self.shared.catalogue).watched_roots().ok()?;
        (!roots.is_empty()).then(|| submit_rescan(&self.shared, &self.scheduler, roots))
    }

    /// Watches the watched folders for changes while the app runs; changes
    /// trigger a rescan of their folder after a short quiet time. Calling
    /// it again picks up added or removed folders.
    pub fn watch(&self) {
        use notify::Watcher as _;
        let roots = lock(&self.shared.catalogue)
            .watched_roots()
            .unwrap_or_default();
        let (tx, rx) = unbounded::<PathBuf>();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                for path in event.paths {
                    let _ = tx.send(path);
                }
            }
        });
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!(error = %e, "cannot watch library folders");
                return;
            }
        };
        for root in &roots {
            if let Err(e) = watcher.watch(&root.path, notify::RecursiveMode::Recursive) {
                tracing::debug!(path = %root.path.display(), error = %e, "not watched");
            }
        }
        // Replacing the watcher drops the old one, which ends its thread.
        *lock(&self.shared.watcher) = Some(watcher);
        let shared = Arc::clone(&self.shared);
        let scheduler = Arc::clone(&self.scheduler);
        let spawned = std::thread::Builder::new()
            .name("library-watch".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut paths = vec![first];
                    while let Ok(p) = rx.recv_timeout(WATCH_DEBOUNCE) {
                        paths.push(p);
                    }
                    let Ok(roots) = lock(&shared.catalogue).watched_roots() else {
                        continue;
                    };
                    let touched = roots_for(&roots, &paths);
                    if !touched.is_empty() {
                        submit_rescan(&shared, &scheduler, touched);
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "cannot start the library watcher");
        }
    }

    /// Turns items a quarter turn per step (`turns` negative: to the left;
    /// 0 resets) on top of what their files show. Their display
    /// thumbnails are made again.
    pub fn rotate(&self, ids: &[MediaId], turns: i32) -> LibResult<()> {
        use clipforge_media::Rotation;
        let mut cat = lock(&self.shared.catalogue);
        let mut stale = Vec::with_capacity(ids.len());
        for id in ids {
            let Ok(rec) = cat.get(*id) else { continue };
            let now = if turns == 0 {
                Rotation::None
            } else {
                let steps = match rec.extra_rotation() {
                    Rotation::None => 0,
                    Rotation::Cw90 => 1,
                    Rotation::Cw180 => 2,
                    Rotation::Cw270 => 3,
                };
                Rotation::from_degrees((steps + turns).rem_euclid(4) * 90)
            };
            cat.set_rotation_override(&[*id], Some(now))?;
            stale.push((*id, rec.fingerprint));
        }
        drop(cat);
        // The turned thumbnails are made again; the files go without the
        // catalogue lock held.
        for (id, fingerprint) in stale {
            for level in [ThumbLevel::Small, ThumbLevel::Medium] {
                let _ = std::fs::remove_file(self.shared.cache.path_for(fingerprint, level));
                lock(&self.shared.failed_thumbs).remove(&(id, level));
            }
        }
        Ok(())
    }

    /// Sets (or with `None` clears) the cleaned file of `ids`. Every cached
    /// thumbnail level (Small, Medium, Preview) and its row goes, failed
    /// thumbnails are forgotten, pending thumbnail jobs are cancelled, and
    /// the sharpness is measured again on the new picture.
    pub fn set_cleaned(&self, ids: &[MediaId], path: Option<&Path>) -> LibResult<()> {
        self.cancel_thumb_jobs(ids);
        let mut stale = Vec::with_capacity(ids.len());
        {
            let mut cat = lock(&self.shared.catalogue);
            cat.set_cleaned(ids, path)?;
            for id in ids {
                if let Ok(rec) = cat.get(*id) {
                    stale.push(rec.fingerprint);
                }
                cat.conn.execute(
                    "DELETE FROM thumb WHERE media_seq = (SELECT seq FROM media WHERE id = ?1)",
                    rusqlite::params![id.to_string()],
                )?;
            }
        }
        for fingerprint in stale {
            let _ = self.shared.cache.remove(fingerprint);
        }
        lock(&self.shared.failed_thumbs).retain(|(m, _)| !ids.contains(m));
        self.rescore(ids);
        Ok(())
    }

    /// Stops watching an imported folder; its items stay in the library.
    pub fn stop_watching(&self, path: &std::path::Path) -> LibResult<()> {
        lock(&self.shared.catalogue).remove_watched_root(path)?;
        if lock(&self.shared.watcher).is_some() {
            self.watch();
        }
        Ok(())
    }

    /// Downloads cloud placeholders among `ids` (ADR-0007: only as an
    /// explicit, visible job). Progress arrives as `DownloadProgress`
    /// events; each finished file gets its real fingerprint, is probed and
    /// thumbnailed like a fresh import.
    pub fn download(&self, ids: Vec<MediaId>) -> JobHandle {
        let shared = Arc::clone(&self.shared);
        self.scheduler
            .submit(Priority::Interactive, "download", move |ctx| {
                run_download(&shared, ctx, &ids)
            })
    }

    /// Asks for a thumbnail. If it is cached, its path is returned at once
    /// (no event). Otherwise a job is queued (or re-prioritised if already
    /// queued) and a `ThumbReady`/`ThumbFailed` event follows.
    pub fn request_thumb(
        &self,
        id: MediaId,
        level: ThumbLevel,
        priority: Priority,
    ) -> Option<PathBuf> {
        match self.request_thumb_status(id, level, priority) {
            ThumbRequest::Ready(path) => Some(path),
            _ => None,
        }
    }

    /// `request_thumb` with the reason when there is no path yet.
    pub fn request_thumb_status(
        &self,
        id: MediaId,
        level: ThumbLevel,
        priority: Priority,
    ) -> ThumbRequest {
        let Ok(record) = lock(&self.shared.catalogue).get(id) else {
            return ThumbRequest::Unavailable;
        };
        let path = self.shared.cache.path_for(record.fingerprint, level);
        if path.is_file() {
            return ThumbRequest::Ready(path);
        }
        let key = (id, level);
        // Audio, placeholders, failed probes and thumbnails that already
        // failed this session get no job and no event.
        if record.kind == clipforge_media::MediaKind::Audio
            || record.cloud_state == CloudState::Placeholder
            || matches!(record.probe, crate::record::ProbeState::Failed(_))
            || lock(&self.shared.failed_thumbs).contains(&key)
        {
            return ThumbRequest::Unavailable;
        }
        let mut jobs = lock(&self.shared.thumb_jobs);
        if let Some(job_id) = jobs.get(&key) {
            if self.scheduler.reprioritize(*job_id, priority) {
                return ThumbRequest::Pending;
            }
            jobs.remove(&key);
        }
        let shared = Arc::clone(&self.shared);
        let handle = self.scheduler.submit(priority, "thumbnail", move |ctx| {
            let outcome = make_thumb(&shared, ctx, id, level);
            lock(&shared.thumb_jobs).remove(&key);
            outcome
        });
        jobs.insert(key, handle.id);
        ThumbRequest::Pending
    }

    /// Lowers the priority of a queued thumbnail job (cell scrolled away).
    pub fn demote_thumb(&self, id: MediaId, level: ThumbLevel) {
        if let Some(job_id) = lock(&self.shared.thumb_jobs).get(&(id, level)) {
            self.scheduler.reprioritize(*job_id, Priority::Idle);
        }
    }

    /// Removes items from the catalogue and their thumbnails from the cache.
    /// Files on disk are never touched.
    pub fn remove(&self, ids: &[MediaId]) -> LibResult<usize> {
        let mut cat = lock(&self.shared.catalogue);
        let fps: Vec<_> = ids
            .iter()
            .filter_map(|id| cat.get(*id).ok().map(|r| r.fingerprint))
            .collect();
        let removed = cat.remove(ids)?;
        drop(cat);
        self.cancel_thumb_jobs(ids);
        for fp in fps {
            let _ = self.shared.cache.remove(fp);
        }
        Ok(removed)
    }

    /// Cancels queued thumbnail jobs of removed items. A job that already
    /// runs drops its own files when it finds the item gone (`make_thumb`).
    fn cancel_thumb_jobs(&self, ids: &[MediaId]) {
        let doomed: HashSet<MediaId> = ids.iter().copied().collect();
        let mut jobs = lock(&self.shared.thumb_jobs);
        jobs.retain(|(m, _), job| {
            let gone = doomed.contains(m);
            if gone {
                self.scheduler.cancel(*job);
            }
            !gone
        });
    }

    /// Deletes a folder with everything in it from the library (#23):
    /// catalogue rows in one transaction, then cached thumbnails (after the
    /// lock is released), then restarts the live watcher if watched roots
    /// were removed and it is running. Files on disk are never touched.
    pub fn delete_folder(&self, id: FolderId) -> LibResult<DeletedFolder> {
        let deleted = lock(&self.shared.catalogue).delete_folder(id)?;
        self.cancel_thumb_jobs(&deleted.media);
        for fp in &deleted.fingerprints {
            if let Err(e) = self.shared.cache.remove(*fp) {
                tracing::warn!("could not drop thumbnails of a deleted item: {e}");
            }
        }
        lock(&self.shared.failed_thumbs).retain(|(m, _)| !deleted.media.contains(m));
        if !deleted.watched_roots.is_empty() && lock(&self.shared.watcher).is_some() {
            self.watch();
        }
        Ok(deleted)
    }
}

fn run_import(
    shared: &Arc<Shared>,
    scheduler: &Arc<Scheduler>,
    ctx: &JobContext,
    roots: &[PathBuf],
    folder: Option<FolderId>,
) -> JobOutcome {
    let candidates = import::enumerate(roots);
    let total = candidates.len();
    let _ = shared.events.send(LibraryEvent::ImportStarted { total });
    ctx.progress(Progress::of(0, total as u64, "Scanning"));

    let (mut added, mut existing, mut failed) = (0usize, 0usize, 0usize);
    let mut new_ids: Vec<MediaId> = Vec::new();
    let mut done = 0usize;
    for chunk in candidates.chunks(IMPORT_BATCH) {
        ctx.check()?;
        if !target_exists(shared, folder)? {
            break; // the target folder was deleted: stop cleanly
        }
        let mut rows = Vec::with_capacity(chunk.len());
        for c in chunk {
            ctx.check()?;
            match import::prepare(c) {
                Ok(row) => rows.push(row),
                Err(e) => {
                    tracing::debug!(path = %c.path.display(), error = %e, "cannot fingerprint");
                    failed += 1;
                }
            }
        }
        let outcomes = lock(&shared.catalogue)
            .add_many(&rows, now_ms())
            .map_err(|e| JobError::Failed(e.to_string()))?;
        let mut batch_new = Vec::new();
        let mut relinked = Vec::new();
        for (o, row) in outcomes.into_iter().zip(&rows) {
            match o {
                crate::Added::New(rec) => {
                    added += 1;
                    batch_new.push(rec.id);
                }
                // Same content whose stored file is gone: the file moved,
                // so the record follows it (as a watched-folder rescan does).
                // Only a file that really is gone: a stale missing mark with
                // the original back (a drive mounted again) keeps the record.
                crate::Added::Existing(rec) if rec.path != row.path && !rec.path.exists() => {
                    existing += 1;
                    let mut cat = lock(&shared.catalogue);
                    match cat
                        .relink(rec.id, &row.path, row.mtime_ms)
                        .and_then(|()| cat.set_missing(&[rec.id], false))
                    {
                        Ok(()) => relinked.push(rec.id),
                        Err(e) => tracing::warn!(
                            path = %row.path.display(),
                            error = %e,
                            "could not relink a moved file"
                        ),
                    }
                }
                crate::Added::Existing(_) => existing += 1,
            }
        }
        for id in relinked {
            let _ = shared.events.send(LibraryEvent::ItemUpdated(id));
        }
        done += chunk.len();
        if folder.is_some() && !batch_new.is_empty() {
            let mut cat = lock(&shared.catalogue);
            if let Err(e) = cat.set_folder(&batch_new, folder) {
                // The folder was deleted since the check: take the new rows
                // back out instead of leaving them at the top level.
                if folder.is_some_and(|f| matches!(cat.folder_exists(f), Ok(false))) {
                    let _ = cat.remove(&batch_new);
                    break;
                }
                return Err(JobError::Failed(e.to_string()));
            }
        }
        if !batch_new.is_empty() {
            let _ = shared
                .events
                .send(LibraryEvent::ItemsAdded(batch_new.clone()));
            new_ids.extend(batch_new);
        }
        let _ = shared
            .events
            .send(LibraryEvent::ImportProgress { done, total });
        ctx.progress(Progress::of(done as u64, total as u64, "Adding files"));
    }

    for ids in new_ids.chunks(PROBE_BATCH) {
        let ids = ids.to_vec();
        let shared = Arc::clone(shared);
        scheduler.submit(Priority::Background, "probe", move |ctx| {
            run_probe(&shared, ctx, &ids)
        });
    }
    let _ = shared.events.send(LibraryEvent::ImportFinished {
        added,
        existing,
        failed,
    });
    Ok(())
}

/// Whether an import's target folder (if any) still exists.
fn target_exists(shared: &Shared, folder: Option<FolderId>) -> Result<bool, JobError> {
    match folder {
        None => Ok(true),
        Some(f) => lock(&shared.catalogue)
            .folder_exists(f)
            .map_err(|e| JobError::Failed(e.to_string())),
    }
}

/// The watched roots that contain any of `paths`.
fn roots_for(roots: &[WatchedRoot], paths: &[PathBuf]) -> Vec<WatchedRoot> {
    roots
        .iter()
        .filter(|r| paths.iter().any(|p| p.starts_with(&r.path)))
        .cloned()
        .collect()
}

fn submit_rescan(
    shared: &Arc<Shared>,
    scheduler: &Arc<Scheduler>,
    roots: Vec<WatchedRoot>,
) -> JobHandle {
    let shared = Arc::clone(shared);
    let sched = Arc::clone(scheduler);
    scheduler.submit(Priority::Background, "rescan", move |ctx| {
        run_rescan(&shared, &sched, ctx, &roots)
    })
}

/// Brings the catalogue in line with the watched folders.
fn run_rescan(
    shared: &Arc<Shared>,
    scheduler: &Arc<Scheduler>,
    ctx: &JobContext,
    roots: &[WatchedRoot],
) -> JobOutcome {
    let fail = |e: crate::error::LibraryError| JobError::Failed(e.to_string());
    let (mut added, mut missing, mut found) = (0usize, 0usize, 0usize);
    let mut to_probe: Vec<MediaId> = Vec::new();
    for root in roots {
        ctx.check()?;
        // An unplugged drive or offline share is not "all files deleted".
        if !root.path.is_dir() {
            continue;
        }
        let candidates = import::enumerate(std::slice::from_ref(&root.path));
        let known: HashMap<PathBuf, MediaId> = lock(&shared.catalogue)
            .items_under(&root.path)
            .map_err(fail)?
            .into_iter()
            .map(|(id, p)| (p, id))
            .collect();
        let mut seen: HashSet<MediaId> = HashSet::new();
        let mut new_ids = Vec::new();
        let mut updated = Vec::new();
        for c in &candidates {
            ctx.check()?;
            if let Some(&id) = known.get(&c.path) {
                seen.insert(id);
                let rec = lock(&shared.catalogue).get(id).map_err(fail)?;
                if rec.organise.missing {
                    lock(&shared.catalogue)
                        .set_missing(&[id], false)
                        .map_err(fail)?;
                    found += 1;
                    updated.push(id);
                }
                // Changed content: new fingerprint, read the metadata again.
                if (rec.fingerprint.size != c.size || rec.mtime_ms != c.mtime_ms)
                    && let Ok(row) = import::prepare(c)
                {
                    let mut cat = lock(&shared.catalogue);
                    if cat.set_fingerprint(id, row.fingerprint, c.mtime_ms).is_ok() {
                        let _ = cat.mark_for_probe(id);
                        to_probe.push(id);
                    }
                }
                continue;
            }
            let Ok(row) = import::prepare(c) else {
                continue;
            };
            let outcome = lock(&shared.catalogue).add(&row, now_ms()).map_err(fail)?;
            match outcome {
                crate::Added::New(rec) => {
                    new_ids.push(rec.id);
                    added += 1;
                }
                // Same content known elsewhere: a moved file comes back.
                crate::Added::Existing(rec) if rec.organise.missing || !rec.path.exists() => {
                    let mut cat = lock(&shared.catalogue);
                    cat.relink(rec.id, &c.path, c.mtime_ms).map_err(fail)?;
                    cat.set_missing(&[rec.id], false).map_err(fail)?;
                    seen.insert(rec.id);
                    found += 1;
                    updated.push(rec.id);
                }
                crate::Added::Existing(_) => {}
            }
        }
        if !new_ids.is_empty() {
            lock(&shared.catalogue)
                .set_folder(&new_ids, root.folder)
                .map_err(fail)?;
            let _ = shared
                .events
                .send(LibraryEvent::ItemsAdded(new_ids.clone()));
            to_probe.extend(new_ids);
        }
        let gone: Vec<MediaId> = known
            .iter()
            .filter(|(p, id)| !seen.contains(*id) && !p.exists())
            .map(|(_, id)| *id)
            .collect();
        {
            let mut cat = lock(&shared.catalogue);
            for id in &gone {
                if cat.get(*id).is_ok_and(|r| !r.organise.missing) {
                    cat.set_missing(&[*id], true).map_err(fail)?;
                    missing += 1;
                    updated.push(*id);
                }
            }
        }
        for id in updated {
            let _ = shared.events.send(LibraryEvent::ItemUpdated(id));
        }
    }
    for ids in to_probe.chunks(PROBE_BATCH) {
        let ids = ids.to_vec();
        let shared = Arc::clone(shared);
        scheduler.submit(Priority::Background, "probe", move |ctx| {
            run_probe(&shared, ctx, &ids)
        });
    }
    if added + missing + found > 0 {
        let _ = shared.events.send(LibraryEvent::RescanFinished {
            added,
            missing,
            found,
        });
    }
    Ok(())
}

fn run_probe(shared: &Arc<Shared>, ctx: &JobContext, ids: &[MediaId]) -> JobOutcome {
    for (i, id) in ids.iter().enumerate() {
        ctx.check()?;
        ctx.progress(Progress::of(i as u64, ids.len() as u64, "Reading metadata"));
        let Ok(record) = lock(&shared.catalogue).get(*id) else {
            continue;
        };
        if record.cloud_state == CloudState::Placeholder {
            // Probing would download the file; leave it pending.
            continue;
        }
        let result = shared.backends.probe(&record.path);
        {
            let mut cat = lock(&shared.catalogue);
            let stored = match &result {
                Ok(info) => cat.set_info(*id, info),
                Err(e) => cat.set_probe_failed(*id, &e.to_string()),
            };
            if let Err(e) = stored {
                tracing::warn!(%id, error = %e, "could not store probe result");
            }
        }
        lock(&shared.failed_thumbs).retain(|(fid, _)| fid != id);
        let _ = shared.events.send(LibraryEvent::ItemUpdated(*id));
        if result.is_ok() && record.kind == clipforge_media::MediaKind::Photo {
            crate::sharpness::forget_failures(shared, &[*id]);
            crate::sharpness::enqueue(shared, &shared.scheduler, &[*id]);
        }
        if result.is_ok()
            && record.kind != clipforge_media::MediaKind::Audio
            && !shared.cache.exists(record.fingerprint, ThumbLevel::Small)
        {
            // Cheap eager thumbnail so the grid fills without round trips.
            let _ = make_thumb(shared, ctx, *id, ThumbLevel::Small);
        }
    }
    Ok(())
}

fn run_download(shared: &Arc<Shared>, ctx: &JobContext, ids: &[MediaId]) -> JobOutcome {
    let records: Vec<crate::MediaRecord> = {
        let cat = lock(&shared.catalogue);
        ids.iter()
            .filter_map(|id| cat.get(*id).ok())
            .filter(|r| r.cloud_state == CloudState::Placeholder)
            .collect()
    };
    let files_total = records.len();
    let bytes_total: u64 = records.iter().map(|r| r.fingerprint.size).sum();
    let send_progress = |files_done: usize, bytes_done: u64| {
        let _ = shared.events.send(LibraryEvent::DownloadProgress {
            files_done,
            files_total,
            bytes_done,
            bytes_total,
        });
        ctx.progress(Progress::of(bytes_done, bytes_total.max(1), "Downloading"));
    };
    send_progress(0, 0);
    let (mut downloaded, mut failed, mut before) = (0usize, 0usize, 0u64);
    let mut last = std::time::Instant::now();
    for (i, record) in records.iter().enumerate() {
        let token = ctx.token.clone();
        let result = clipforge_platform::hydrate(
            &record.path,
            &mut |done, _| {
                if last.elapsed() >= std::time::Duration::from_millis(100) {
                    last = std::time::Instant::now();
                    send_progress(i, before + done);
                }
            },
            &move || !token.is_cancelled(),
        );
        match result {
            Ok(()) => match finish_download(shared, record) {
                Ok(()) => downloaded += 1,
                Err(e) => {
                    tracing::warn!(id = %record.id, error = %e, "downloaded file could not be registered");
                    failed += 1;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                let _ = shared.events.send(LibraryEvent::DownloadFinished {
                    downloaded,
                    failed,
                    cancelled: true,
                });
                return Err(JobError::Cancelled);
            }
            Err(e) => {
                tracing::warn!(path = %record.path.display(), error = %e, "download failed");
                failed += 1;
            }
        }
        before += record.fingerprint.size;
        send_progress(i + 1, before);
        // Probe and thumbnail right away, like an import.
        if result_is_local(shared, record.id) {
            run_probe(shared, ctx, &[record.id])?;
        }
    }
    let _ = shared.events.send(LibraryEvent::DownloadFinished {
        downloaded,
        failed,
        cancelled: false,
    });
    Ok(())
}

/// Real fingerprint and local state for a file whose bytes just arrived.
fn finish_download(shared: &Arc<Shared>, record: &crate::MediaRecord) -> crate::error::Result<()> {
    let fingerprint = crate::Fingerprint::from_path(&record.path)?;
    let mtime = std::fs::metadata(&record.path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(record.mtime_ms);
    let mut cat = lock(&shared.catalogue);
    cat.set_fingerprint(record.id, fingerprint, mtime)?;
    cat.set_cloud_state(record.id, CloudState::Local)?;
    Ok(())
}

fn result_is_local(shared: &Arc<Shared>, id: MediaId) -> bool {
    lock(&shared.catalogue)
        .get(id)
        .is_ok_and(|r| r.cloud_state == CloudState::Local)
}

fn make_thumb(
    shared: &Arc<Shared>,
    ctx: &JobContext,
    id: MediaId,
    level: ThumbLevel,
) -> JobOutcome {
    ctx.check()?;
    let record = match lock(&shared.catalogue).get(id) {
        Ok(r) => r,
        Err(e) => return Err(JobError::Failed(e.to_string())),
    };
    let fail = |message: String| {
        lock(&shared.failed_thumbs).insert((id, level));
        let _ = shared.events.send(LibraryEvent::ThumbFailed {
            id,
            level,
            message: message.clone(),
        });
        Err(JobError::Failed(message))
    };
    if record.cloud_state == CloudState::Placeholder {
        return fail("file is not downloaded".to_owned());
    }
    let existing = shared.cache.path_for(record.fingerprint, level);
    if existing.is_file() {
        let _ = shared.events.send(LibraryEvent::ThumbReady {
            id,
            level,
            path: existing,
        });
        return Ok(());
    }
    // A cleaned photo is shown instead of the original while its file exists.
    let cleaned = record.picture_path();
    let picture = if cleaned.is_file() {
        cleaned
    } else {
        record.path.as_path()
    };
    let image = match shared.backends.decode_scaled(picture, level.long_edge()) {
        Ok(img) => img,
        Err(e) => return fail(e.to_string()),
    };
    ctx.check()?;
    // Display thumbnails show the user's rotation fix; the preview level
    // feeds the compositor, which adds the fix itself (ADR-0013).
    let image = if level == ThumbLevel::Preview {
        image
    } else {
        image.rotated(record.extra_rotation())
    };
    let path = match shared.cache.write(record.fingerprint, level, &image) {
        Ok(p) => p,
        Err(e) => return fail(e.to_string()),
    };
    let thumb = ThumbRecord {
        media_id: id,
        level,
        path: path.clone(),
        width: image.width,
        height: image.height,
        generated_at_ms: now_ms(),
    };
    match lock(&shared.catalogue).set_thumb(&thumb) {
        Ok(()) => {}
        Err(crate::error::LibraryError::NotFound(_)) => {
            // The item was removed while the thumbnail was being made.
            let _ = shared.cache.remove(record.fingerprint);
            return Ok(());
        }
        Err(e) => tracing::warn!(%id, error = %e, "could not record thumbnail"),
    }
    let _ = shared
        .events
        .send(LibraryEvent::ThumbReady { id, level, path });
    Ok(())
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Current wall-clock time in Unix milliseconds.
#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
#[allow(clippy::print_stderr)]
mod tests {
    use super::*;
    use crate::query::Query;
    use crate::record::ProbeState;
    use clipforge_media::MediaKind;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    fn library(dir: &std::path::Path) -> Library {
        let scheduler = Arc::new(Scheduler::new(0));
        Library::with_parts(
            Catalogue::open_in_memory().unwrap(),
            ThumbCache::new(dir.join("thumbs")),
            Backends::discover(),
            scheduler,
        )
    }

    fn run_all(lib: &Library) {
        while lib.scheduler().run_one() {}
    }

    fn drain(lib: &Library) -> Vec<LibraryEvent> {
        lib.events().try_iter().collect()
    }

    /// A solid magenta picture as large as `photo_landscape.jpg`.
    fn magenta_copy(dir: &std::path::Path) -> PathBuf {
        let (w, h) = (64u32, 48u32);
        let rgba = [255u8, 0, 255, 255].repeat((w * h) as usize);
        let bytes = clipforge_media::DecodedImage {
            width: w,
            height: h,
            rgba,
        }
        .to_jpeg(95)
        .unwrap();
        let path = dir.join("cleaned.jpg");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn centre_is_magenta(path: &std::path::Path) -> bool {
        let img = Backends::discover().decode_scaled(path, 4096).unwrap();
        let i = ((img.height / 2 * img.width + img.width / 2) * 4) as usize;
        let p = &img.rgba[i..i + 3];
        p[0] > 200 && p[1] < 60 && p[2] > 200
    }

    fn thumb_levels() -> [ThumbLevel; 3] {
        [ThumbLevel::Small, ThumbLevel::Medium, ThumbLevel::Preview]
    }

    fn import_landscape(lib: &Library) -> crate::record::MediaRecord {
        lib.import(vec![fixtures().join("photo_landscape.jpg")]);
        run_all(lib);
        drain(lib);
        lib.catalogue().query(&Query::all()).unwrap().remove(0)
    }

    #[test]
    fn set_cleaned_switches_every_thumbnail_level_between_cleaned_and_original() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let rec = import_landscape(&lib);
        let id = rec.id;
        let cleaned = magenta_copy(dir.path());
        for level in thumb_levels() {
            lib.request_thumb(id, level, Priority::Interactive);
        }
        run_all(&lib);
        drain(&lib);
        for level in thumb_levels() {
            let p = lib.cache().path_for(rec.fingerprint, level);
            assert!(p.is_file(), "{level:?} before");
            assert!(!centre_is_magenta(&p));
        }
        lib.set_cleaned(&[id], Some(&cleaned)).unwrap();
        for level in thumb_levels() {
            assert!(
                !lib.cache().exists(rec.fingerprint, level),
                "{level:?} gone"
            );
            assert!(lib.catalogue().thumb(id, level).unwrap().is_none());
        }
        assert_eq!(lib.catalogue().get(id).unwrap().picture_path(), cleaned);
        for level in thumb_levels() {
            lib.request_thumb(id, level, Priority::Interactive);
        }
        run_all(&lib);
        drain(&lib);
        for level in thumb_levels() {
            let p = lib.cache().path_for(rec.fingerprint, level);
            assert!(centre_is_magenta(&p), "{level:?} cleaned");
        }
        lib.set_cleaned(&[id], None).unwrap();
        for level in thumb_levels() {
            assert!(!lib.cache().exists(rec.fingerprint, level));
            lib.request_thumb(id, level, Priority::Interactive);
        }
        run_all(&lib);
        drain(&lib);
        for level in thumb_levels() {
            let p = lib.cache().path_for(rec.fingerprint, level);
            assert!(p.is_file() && !centre_is_magenta(&p), "{level:?} original");
        }
    }

    #[test]
    fn set_cleaned_clears_failures_cancels_pending_jobs_and_rescores() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let rec = import_landscape(&lib);
        let id = rec.id;
        lock(&lib.shared.failed_thumbs).insert((id, ThumbLevel::Medium));
        lib.catalogue().set_sharpness(id, Some(70)).unwrap();
        // A pending job that the switch must cancel.
        assert!(
            lib.request_thumb(id, ThumbLevel::Preview, Priority::Interactive)
                .is_none()
        );
        assert!(!lock(&lib.shared.thumb_jobs).is_empty());
        let cleaned = magenta_copy(dir.path());
        lib.set_cleaned(&[id], Some(&cleaned)).unwrap();
        assert!(lock(&lib.shared.thumb_jobs).is_empty());
        assert!(lock(&lib.shared.failed_thumbs).is_empty());
        assert_eq!(lib.catalogue().get(id).unwrap().sharpness, None);
        // The idle job measures the new picture.
        run_all(&lib);
        assert!(lib.catalogue().get(id).unwrap().sharpness.is_some());
    }

    #[test]
    fn a_missing_cleaned_file_falls_back_to_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let rec = import_landscape(&lib);
        lib.set_cleaned(&[rec.id], Some(&dir.path().join("gone.png")))
            .unwrap();
        lib.request_thumb(rec.id, ThumbLevel::Small, Priority::Interactive);
        run_all(&lib);
        let events = drain(&lib);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, LibraryEvent::ThumbReady { .. }))
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, LibraryEvent::ThumbFailed { .. }))
        );
        let p = lib.cache().path_for(rec.fingerprint, ThumbLevel::Small);
        assert!(p.is_file() && !centre_is_magenta(&p));
    }

    /// A local copy registered, then marked as a placeholder, stands in for a
    /// OneDrive / iCloud file: reading it through is what hydration does.
    #[test]
    fn download_turns_placeholders_into_probed_local_items() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        std::fs::copy(fixtures().join("photo_landscape.jpg"), media.join("a.jpg")).unwrap();
        let lib = library(dir.path());
        lib.import(vec![media]);
        run_all(&lib);
        let id = lib.catalogue().query_ids(&Query::all()).unwrap()[0];
        let real_fp = lib.catalogue().get(id).unwrap().fingerprint;
        {
            let mut cat = lib.catalogue();
            cat.set_cloud_state(id, CloudState::Placeholder).unwrap();
            cat.set_fingerprint(id, crate::Fingerprint { size: 99, hash: 1 }, 0)
                .unwrap();
        }
        drain(&lib);

        lib.download(vec![id]);
        run_all(&lib);
        let events = drain(&lib);
        let rec = lib.catalogue().get(id).unwrap();
        assert_eq!(rec.cloud_state, CloudState::Local);
        assert_eq!(rec.fingerprint, real_fp, "provisional fingerprint replaced");
        assert_eq!(rec.probe, ProbeState::Done);
        assert!(events.contains(&LibraryEvent::DownloadFinished {
            downloaded: 1,
            failed: 0,
            cancelled: false
        }));
        assert!(events.iter().any(|e| matches!(
            e,
            LibraryEvent::DownloadProgress {
                files_done: 1,
                files_total: 1,
                ..
            }
        )));
        assert!(events.contains(&LibraryEvent::ItemUpdated(id)));
    }

    #[test]
    fn a_download_that_cannot_reach_the_file_counts_as_failed() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let path = media.join("b.jpg");
        std::fs::copy(fixtures().join("photo_landscape.jpg"), &path).unwrap();
        let lib = library(dir.path());
        lib.import(vec![media]);
        run_all(&lib);
        let id = lib.catalogue().query_ids(&Query::all()).unwrap()[0];
        lib.catalogue()
            .set_cloud_state(id, CloudState::Placeholder)
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        drain(&lib);
        lib.download(vec![id]);
        run_all(&lib);
        assert!(drain(&lib).contains(&LibraryEvent::DownloadFinished {
            downloaded: 0,
            failed: 1,
            cancelled: false
        }));
        assert_eq!(
            lib.catalogue().get(id).unwrap().cloud_state,
            CloudState::Placeholder
        );
    }

    #[test]
    fn a_damaged_catalogue_is_moved_aside_and_started_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = AppDirs {
            config: dir.path().join("config"),
            data: dir.path().join("data"),
            cache: dir.path().join("cache"),
        };
        dirs.ensure_exist().unwrap();
        std::fs::write(dirs.data.join("library.sqlite"), b"not a database").unwrap();
        let scheduler = Arc::new(Scheduler::new(1));
        let (lib, aside) =
            Library::open_recovering(&dirs, Backends::new(None), Arc::clone(&scheduler)).unwrap();
        let aside = aside.expect("moved aside");
        assert_eq!(
            std::fs::read(&aside).unwrap(),
            b"not a database",
            "kept, not deleted"
        );
        assert!(lib.catalogue().is_empty().unwrap());
        drop(lib);
        // A healthy catalogue opens as usual.
        let (_, aside) = Library::open_recovering(&dirs, Backends::new(None), scheduler).unwrap();
        assert!(aside.is_none());
    }

    #[test]
    fn import_registers_probes_and_thumbnails_fixtures() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let has_ffmpeg = Backends::discover().has_ffmpeg();
        lib.import(vec![fixtures()]);
        run_all(&lib);
        let events = drain(&lib);

        assert_eq!(
            events.first(),
            Some(&LibraryEvent::ImportStarted { total: 12 })
        );
        assert!(events.contains(&LibraryEvent::ImportFinished {
            added: 12,
            existing: 0,
            failed: 0
        }));
        let added: usize = events
            .iter()
            .filter_map(|e| match e {
                LibraryEvent::ItemsAdded(v) => Some(v.len()),
                _ => None,
            })
            .sum();
        assert_eq!(added, 12);

        let cat = lib.catalogue();
        assert_eq!(cat.len().unwrap(), 12);
        let by_name = |n: &str| {
            cat.query(&Query::all().text(n))
                .unwrap()
                .into_iter()
                .next()
                .unwrap()
        };

        let jpg = by_name("photo_landscape");
        assert_eq!(jpg.probe, ProbeState::Done);
        assert_eq!(jpg.info.as_ref().unwrap().width, Some(320));
        assert!(
            cat.thumb(jpg.id, ThumbLevel::Small).unwrap().is_some(),
            "eager small thumbnail"
        );

        let broken = by_name("broken_truncated");
        assert!(matches!(broken.probe, ProbeState::Failed(_)));
        assert!(cat.thumb(broken.id, ThumbLevel::Small).unwrap().is_none());

        let cloud = by_name("photo_cloud_only");
        assert_eq!(cloud.cloud_state, CloudState::Placeholder);
        assert_eq!(
            cloud.probe,
            ProbeState::Pending,
            "placeholders are never read"
        );
        assert_eq!(cloud.kind, MediaKind::Photo);

        let video = by_name("video_sdr_h264");
        if has_ffmpeg {
            assert_eq!(video.probe, ProbeState::Done);
            assert!(video.info.unwrap().has_audio);
            assert!(cat.thumb(video.id, ThumbLevel::Small).unwrap().is_some());
        } else {
            eprintln!("ffmpeg missing; video probe expected to fail");
            assert!(matches!(video.probe, ProbeState::Failed(_)));
        }
        assert!(
            events
                .iter()
                .any(|e| matches!(e, LibraryEvent::ItemUpdated(id) if *id == jpg.id))
        );
        assert!(events.iter().any(|e| matches!(e, LibraryEvent::ThumbReady { id, level: ThumbLevel::Small, .. } if *id == jpg.id)));
    }

    #[test]
    fn reimport_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![fixtures()]);
        run_all(&lib);
        drain(&lib);
        lib.import(vec![fixtures().join("photo_landscape.jpg"), fixtures()]);
        run_all(&lib);
        let events = drain(&lib);
        assert!(events.contains(&LibraryEvent::ImportFinished {
            added: 0,
            existing: 13,
            failed: 0
        }));
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, LibraryEvent::ItemsAdded(_)))
        );
        assert_eq!(lib.catalogue().len().unwrap(), 12);
    }

    #[test]
    fn request_thumb_returns_cached_path_or_schedules() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![fixtures().join("photo_landscape.jpg")]);
        run_all(&lib);
        drain(&lib);
        let id = lib.catalogue().query(&Query::all()).unwrap()[0].id;

        let small = lib.request_thumb(id, ThumbLevel::Small, Priority::Interactive);
        assert!(
            small.is_some_and(|p| p.is_file()),
            "eager small thumb is served synchronously"
        );

        assert!(
            lib.request_thumb(id, ThumbLevel::Medium, Priority::Idle)
                .is_none()
        );
        assert!(
            lib.request_thumb(id, ThumbLevel::Medium, Priority::Interactive)
                .is_none(),
            "deduplicated"
        );
        assert_eq!(lib.scheduler().queued(), 1);
        run_all(&lib);
        let events = drain(&lib);
        let ready = events.iter().find_map(|e| match e {
            LibraryEvent::ThumbReady {
                id: i,
                level: ThumbLevel::Medium,
                path,
            } if *i == id => Some(path.clone()),
            _ => None,
        });
        let path = ready.expect("medium thumbnail ready");
        assert!(path.is_file());
        assert_eq!(
            lib.request_thumb(id, ThumbLevel::Medium, Priority::Idle),
            Some(path)
        );
        let rec = lib
            .catalogue()
            .thumb(id, ThumbLevel::Medium)
            .unwrap()
            .unwrap();
        assert_eq!(
            (rec.width, rec.height),
            (320, 180),
            "never upscaled beyond source"
        );
    }

    #[test]
    fn placeholder_thumbs_fail_without_reading() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![fixtures().join(".photo_cloud_only.jpg.icloud")]);
        run_all(&lib);
        drain(&lib);
        let id = lib.catalogue().query(&Query::all()).unwrap()[0].id;
        assert!(
            lib.request_thumb(id, ThumbLevel::Small, Priority::Interactive)
                .is_none()
        );
        assert_eq!(
            lib.scheduler().queued(),
            0,
            "placeholders never get a thumbnail job"
        );
    }

    #[test]
    fn remove_clears_catalogue_and_cache() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![fixtures().join("photo_landscape.jpg")]);
        run_all(&lib);
        let rec = lib.catalogue().query(&Query::all()).unwrap().remove(0);
        assert!(lib.cache().exists(rec.fingerprint, ThumbLevel::Small));
        assert_eq!(lib.remove(&[rec.id]).unwrap(), 1);
        assert!(lib.catalogue().is_empty().unwrap());
        assert!(!lib.cache().exists(rec.fingerprint, ThumbLevel::Small));
    }

    #[test]
    fn delete_folder_drops_thumbnails_and_keeps_files() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let photos = dir.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        for n in ["photo_landscape.jpg", "photo_portrait.png"] {
            std::fs::copy(fixtures().join(n), photos.join(n)).unwrap();
        }
        let folder = lib.catalogue().create_folder(None, "Trip", 1).unwrap();
        lib.import_into(vec![photos.clone()], Some(folder.id));
        run_all(&lib);
        let recs = lib.catalogue().query(&Query::all()).unwrap();
        assert_eq!(recs.len(), 2);
        for r in &recs {
            assert!(lib.cache().exists(r.fingerprint, ThumbLevel::Small));
        }
        let gone = lib.delete_folder(folder.id).unwrap();
        assert_eq!(gone.media.len(), 2);
        assert!(lib.catalogue().is_empty().unwrap());
        for r in &recs {
            assert!(!lib.cache().exists(r.fingerprint, ThumbLevel::Small));
        }
        assert!(photos.join("photo_landscape.jpg").is_file());
        assert!(photos.join("photo_portrait.png").is_file());
    }

    #[test]
    fn deleted_folder_is_not_rescanned() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let photos = dir.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        std::fs::copy(
            fixtures().join("photo_landscape.jpg"),
            photos.join("photo_landscape.jpg"),
        )
        .unwrap();
        let folder = lib.catalogue().create_folder(None, "A", 1).unwrap();
        lib.import_into(vec![photos.clone()], Some(folder.id));
        run_all(&lib);
        assert_eq!(lib.catalogue().watched_roots().unwrap().len(), 1);
        lib.delete_folder(folder.id).unwrap();
        assert!(lib.catalogue().watched_roots().unwrap().is_empty());
        let _ = lib.rescan_watched();
        run_all(&lib);
        assert!(lib.catalogue().is_empty().unwrap());
    }

    #[test]
    fn import_stops_when_its_folder_was_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let photos = dir.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        std::fs::copy(
            fixtures().join("photo_landscape.jpg"),
            photos.join("photo_landscape.jpg"),
        )
        .unwrap();
        let folder = lib.catalogue().create_folder(None, "A", 1).unwrap();
        lib.import_into(vec![photos], Some(folder.id));
        // Deleted after the import was queued, before its first batch.
        lib.delete_folder(folder.id).unwrap();
        run_all(&lib);
        assert!(lib.catalogue().is_empty().unwrap(), "no rows come back");
    }

    #[test]
    fn remove_leaves_no_thumbnail_files_from_queued_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![fixtures().join("photo_landscape.jpg")]);
        run_all(&lib);
        let rec = lib.catalogue().query(&Query::all()).unwrap().remove(0);
        lib.cache().remove(rec.fingerprint).unwrap();
        assert!(
            lib.request_thumb(rec.id, ThumbLevel::Medium, Priority::Idle)
                .is_none()
        );
        assert_eq!(lib.scheduler().queued(), 1);
        lib.remove(&[rec.id]).unwrap();
        run_all(&lib);
        assert!(!lib.cache().exists(rec.fingerprint, ThumbLevel::Medium));
    }

    #[test]
    fn failed_thumbs_are_not_retried_and_audio_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![
            fixtures().join("broken_truncated.jpg"),
            fixtures().join("audio_mono.wav"),
        ]);
        run_all(&lib);
        drain(&lib);
        let recs = lib.catalogue().query(&Query::all()).unwrap();
        assert_eq!(recs.len(), 2);
        for r in &recs {
            assert!(
                lib.request_thumb(r.id, ThumbLevel::Small, Priority::Interactive)
                    .is_none()
            );
        }
        assert_eq!(lib.scheduler().queued(), 0);
    }

    #[test]
    fn thumb_status_is_ready_pending_or_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![
            fixtures().join("photo_landscape.jpg"),
            fixtures().join("audio_mono.wav"),
            fixtures().join("broken_truncated.jpg"),
        ]);
        run_all(&lib);
        drain(&lib);
        let recs = lib.catalogue().query(&Query::all()).unwrap();
        let by = |n: &str| {
            recs.iter()
                .find(|r| r.path.ends_with(n))
                .map(|r| r.id)
                .unwrap()
        };
        let photo = by("photo_landscape.jpg");
        let level = ThumbLevel::Preview;
        let p = Priority::Interactive;
        assert_eq!(
            lib.request_thumb_status(photo, level, p),
            ThumbRequest::Pending
        );
        assert_eq!(
            lib.request_thumb_status(photo, level, p),
            ThumbRequest::Pending,
            "second ask re-prioritises"
        );
        assert_eq!(lib.scheduler().queued(), 1);
        run_all(&lib);
        assert!(matches!(
            lib.request_thumb_status(photo, level, p),
            ThumbRequest::Ready(path) if path.is_file()
        ));
        assert_eq!(
            lib.request_thumb_status(by("audio_mono.wav"), level, p),
            ThumbRequest::Unavailable
        );
        assert_eq!(
            lib.request_thumb_status(by("broken_truncated.jpg"), level, p),
            ThumbRequest::Unavailable
        );
        assert_eq!(
            lib.request_thumb_status(MediaId::new(), level, p),
            ThumbRequest::Unavailable
        );
        lock(&lib.shared.failed_thumbs).insert((photo, ThumbLevel::Medium));
        assert_eq!(
            lib.request_thumb_status(photo, ThumbLevel::Medium, p),
            ThumbRequest::Unavailable
        );
    }

    #[test]
    fn a_thumb_that_fails_is_memoised_until_reprobe() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        lib.import(vec![fixtures().join("photo_landscape.jpg")]);
        run_all(&lib);
        drain(&lib);
        let id = lib.catalogue().query(&Query::all()).unwrap()[0].id;
        lock(&lib.shared.failed_thumbs).insert((id, ThumbLevel::Preview));
        assert!(
            lib.request_thumb(id, ThumbLevel::Preview, Priority::Interactive)
                .is_none()
        );
        assert_eq!(lib.scheduler().queued(), 0);
        let shared = Arc::clone(&lib.shared);
        lib.scheduler()
            .submit(Priority::Background, "probe", move |ctx| {
                run_probe(&shared, ctx, &[id])
            });
        run_all(&lib);
        assert!(
            lib.request_thumb(id, ThumbLevel::Preview, Priority::Interactive)
                .is_none()
        );
        assert_eq!(lib.scheduler().queued(), 1, "retried after re-probe");
    }

    /// Budget check from docs/PLAN.md §3.4. Run with:
    /// `cargo test -p clipforge-library --release -- --ignored perf_import --nocapture`
    #[test]
    #[ignore = "performance measurement, run manually"]
    fn perf_import_5000_jpegs() {
        let dir = tempfile::tempdir().unwrap();
        let src = std::fs::read(fixtures().join("photo_landscape.jpg")).unwrap();
        let photos = dir.path().join("photos");
        std::fs::create_dir_all(&photos).unwrap();
        for i in 0..5000u32 {
            // Trailing bytes after the JPEG end marker are ignored by
            // decoders but make every file's fingerprint unique.
            let mut bytes = src.clone();
            bytes.extend_from_slice(&i.to_le_bytes());
            std::fs::write(photos.join(format!("IMG_{i:05}.jpg")), bytes).unwrap();
        }
        let scheduler = Arc::new(Scheduler::new(
            std::thread::available_parallelism().map_or(4, std::num::NonZero::get),
        ));
        let lib = Library::with_parts(
            Catalogue::open(&dir.path().join("cat.sqlite")).unwrap(),
            ThumbCache::new(dir.path().join("thumbs")),
            Backends::new(None),
            scheduler,
        );
        let t0 = std::time::Instant::now();
        lib.import(vec![photos]);
        let mut registered_at = None;
        let mut probed = 0;
        let deadline = t0 + std::time::Duration::from_secs(300);
        while std::time::Instant::now() < deadline {
            match lib
                .events()
                .recv_timeout(std::time::Duration::from_millis(500))
            {
                Ok(LibraryEvent::ImportFinished { added, .. }) => {
                    assert_eq!(added, 5000);
                    registered_at = Some(t0.elapsed());
                }
                Ok(LibraryEvent::ItemUpdated(_)) => {
                    probed += 1;
                    if probed == 5000 {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    if lib.scheduler().queued() == 0 && registered_at.is_some() {
                        break;
                    }
                }
            }
        }
        let total = t0.elapsed();
        let q = std::time::Instant::now();
        let ids = lib.catalogue().query_ids(&Query::all()).unwrap();
        let query_time = q.elapsed();
        eprintln!(
            "registered 5000 files in {:?}; probed {probed} with small thumbs in {total:?}; query_ids {} rows in {query_time:?}",
            registered_at.unwrap(),
            ids.len()
        );
        assert!(
            registered_at.unwrap() < std::time::Duration::from_secs(5),
            "rows must appear within 5 s"
        );
        assert!(
            total < std::time::Duration::from_secs(120),
            "5000 JPEG probes + thumbs under 2 min"
        );
        assert!(query_time < std::time::Duration::from_millis(100));
    }

    #[test]
    fn cancelled_import_stops_early() {
        let dir = tempfile::tempdir().unwrap();
        let lib = library(dir.path());
        let handle = lib.import(vec![fixtures()]);
        handle.cancel();
        run_all(&lib);
        assert!(lib.catalogue().is_empty().unwrap());
        assert!(
            !drain(&lib)
                .iter()
                .any(|e| matches!(e, LibraryEvent::ImportFinished { .. }))
        );
    }

    #[test]
    fn a_rescan_adds_new_files_marks_vanished_ones_and_relinks_moved_ones() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir_all(media.join("sub")).unwrap();
        let photo = fixtures().join("photo_landscape.jpg");
        let other = fixtures().join("photo_portrait.png");
        std::fs::copy(&photo, media.join("a.jpg")).unwrap();
        std::fs::copy(&other, media.join("b.png")).unwrap();
        let lib = library(dir.path());
        let folder = lib.catalogue().create_folder(None, "Trip", 1).unwrap();
        lib.import_into(vec![media.clone()], Some(folder.id));
        run_all(&lib);
        assert_eq!(lib.catalogue().watched_roots().unwrap().len(), 1);
        let all = lib.catalogue().query(&Query::all()).unwrap();
        assert!(all.iter().all(|r| r.organise.folder == Some(folder.id)));
        let a = lib
            .catalogue()
            .find_by_path(&media.join("a.jpg"))
            .unwrap()
            .unwrap()
            .id;
        let b = lib
            .catalogue()
            .find_by_path(&media.join("b.png"))
            .unwrap()
            .unwrap()
            .id;
        drain(&lib);

        // a.jpg moves into sub/, b.png is deleted, c.jpg is new (a copy
        // with other bytes so it is a new fingerprint).
        std::fs::rename(media.join("a.jpg"), media.join("sub").join("a.jpg")).unwrap();
        std::fs::remove_file(media.join("b.png")).unwrap();
        let mut bytes = std::fs::read(&photo).unwrap();
        bytes.extend_from_slice(b"different tail");
        std::fs::write(media.join("c.jpg"), bytes).unwrap();

        lib.rescan_watched();
        run_all(&lib);
        let events = drain(&lib);
        assert!(
            events.contains(&LibraryEvent::RescanFinished {
                added: 1,
                missing: 1,
                found: 1
            }),
            "{events:?}"
        );
        let cat = lib.catalogue();
        let moved = cat.get(a).unwrap();
        assert_eq!(moved.path, media.join("sub").join("a.jpg"));
        assert!(!moved.organise.missing);
        assert!(cat.get(b).unwrap().organise.missing, "kept, marked missing");
        let c = cat.find_by_path(&media.join("c.jpg")).unwrap().unwrap();
        assert_eq!(
            c.organise.folder,
            Some(folder.id),
            "new files go to the root's folder"
        );
        drop(cat);

        // b comes back: found again.
        std::fs::copy(&other, media.join("b.png")).unwrap();
        lib.rescan_watched();
        run_all(&lib);
        assert!(!lib.catalogue().get(b).unwrap().organise.missing);
    }

    #[test]
    fn importing_a_moved_file_again_relinks_its_record() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::copy(fixtures().join("photo_landscape.jpg"), old.join("a.jpg")).unwrap();
        let lib = library(dir.path());
        lib.import(vec![old.join("a.jpg")]);
        run_all(&lib);
        let id = lib.catalogue().query(&Query::all()).unwrap()[0].id;
        lib.catalogue().set_missing(&[id], true).unwrap();
        drain(&lib);

        std::fs::rename(old.join("a.jpg"), new.join("b.jpg")).unwrap();
        lib.import(vec![new.join("b.jpg")]);
        run_all(&lib);
        let events = drain(&lib);
        let rec = lib.catalogue().get(id).unwrap();
        assert_eq!(rec.path, new.join("b.jpg"));
        assert!(!rec.organise.missing);
        assert_eq!(lib.catalogue().query(&Query::all()).unwrap().len(), 1);
        assert!(
            events.contains(&LibraryEvent::ItemUpdated(id)),
            "{events:?}"
        );
        assert!(
            events.contains(&LibraryEvent::ImportFinished {
                added: 0,
                existing: 1,
                failed: 0
            }),
            "{events:?}"
        );
    }

    #[test]
    fn importing_a_copy_keeps_the_path_of_a_file_that_still_exists() {
        let dir = tempfile::tempdir().unwrap();
        let photo = fixtures().join("photo_landscape.jpg");
        let copy = dir.path().join("copy.jpg");
        std::fs::copy(&photo, &copy).unwrap();
        let lib = library(dir.path());
        lib.import(vec![photo.clone()]);
        run_all(&lib);
        lib.import(vec![copy]);
        run_all(&lib);
        let all = lib.catalogue().query(&Query::all()).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].path, photo);
    }

    #[test]
    fn a_stale_missing_mark_does_not_move_the_record_onto_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.jpg");
        let copy = dir.path().join("copy.jpg");
        std::fs::copy(fixtures().join("photo_landscape.jpg"), &photo).unwrap();
        std::fs::copy(&photo, &copy).unwrap();
        let lib = library(dir.path());
        lib.import(vec![photo.clone()]);
        run_all(&lib);
        let id = lib.catalogue().query(&Query::all()).unwrap()[0].id;
        lib.catalogue().set_missing(&[id], true).unwrap();
        lib.import(vec![copy]);
        run_all(&lib);
        assert_eq!(lib.catalogue().get(id).unwrap().path, photo);
    }

    #[test]
    fn an_unreachable_root_marks_nothing_missing() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        std::fs::copy(fixtures().join("photo_landscape.jpg"), media.join("a.jpg")).unwrap();
        let lib = library(dir.path());
        lib.import(vec![media.clone()]);
        run_all(&lib);
        std::fs::remove_dir_all(&media).unwrap();
        lib.rescan_watched();
        run_all(&lib);
        let all = lib.catalogue().query(&Query::all()).unwrap();
        assert!(
            !all[0].organise.missing,
            "an unplugged drive is not a deletion"
        );
    }
}
