//! Preview playback: background frame fetchers per video and an audio
//! output fed from the timeline. Everything public here is called on the
//! UI thread; the work happens on worker threads.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use clipforge_core::timeline::total_duration;
use clipforge_core::{MediaId, Project, Ticks};
use clipforge_export::audio::{AudioSourceFactory, AudioStream, Mixer};
use clipforge_media::{
    AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, AudioReader, FfmpegCli, MediaInfo, VideoReader,
};
use clipforge_render::SourceImage;
use tracing::warn;

/// Fetchers idle longer than this are shut down.
const FETCHER_IDLE: Duration = Duration::from_secs(4);
/// Requests further ahead than this reopen the reader instead of decoding through.
const MAX_SKIP: Ticks = Ticks::from_seconds(3);
/// Decoder failures in a row after which a video is given up for the
/// session (a hung ffmpeg costs the watchdog limit every time).
pub(crate) const MAX_DECODE_FAILURES: u32 = 3;
/// Audio ring buffer size in stereo frames (0.4 s).
const RING_FRAMES: usize = 19_200;

struct FetcherShared {
    wanted: Mutex<Option<Ticks>>,
    latest: Mutex<Option<(Ticks, SourceImage)>>,
    changed: AtomicBool,
    stop: AtomicBool,
    /// The decoder failed `MAX_DECODE_FAILURES` times in a row; given up.
    broken: AtomicBool,
    cv: Condvar,
}

/// One background thread streaming frames of one video.
struct FrameFetcher {
    shared: Arc<FetcherShared>,
    last_request: Instant,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FrameFetcher {
    fn start(
        cli: FfmpegCli,
        path: std::path::PathBuf,
        info: MediaInfo,
        max_edge: u32,
    ) -> FrameFetcher {
        let shared = Arc::new(FetcherShared {
            wanted: Mutex::new(None),
            latest: Mutex::new(None),
            changed: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            broken: AtomicBool::new(false),
            cv: Condvar::new(),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("clipforge-video-fetch".into())
            .spawn(move || fetch_loop(&worker, &cli, &path, &info, max_edge))
            .ok();
        FrameFetcher {
            shared,
            last_request: Instant::now(),
            thread,
        }
    }

    fn request(&mut self, t: Ticks) {
        self.last_request = Instant::now();
        if let Ok(mut w) = self.shared.wanted.lock() {
            *w = Some(t);
        }
        self.shared.cv.notify_one();
    }

    fn latest(&self) -> Option<(Ticks, SourceImage)> {
        self.shared.latest.lock().ok().and_then(|l| l.clone())
    }
}

impl Drop for FrameFetcher {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn fetch_loop(
    shared: &FetcherShared,
    cli: &FfmpegCli,
    path: &std::path::Path,
    info: &MediaInfo,
    max_edge: u32,
) {
    let mut reader: Option<VideoReader> = None;
    let mut failures = 0u32;
    loop {
        let wanted = {
            let Ok(mut guard) = shared.wanted.lock() else {
                return;
            };
            loop {
                if shared.stop.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(t) = guard.take() {
                    break t;
                }
                let Ok(g) = shared.cv.wait(guard) else { return };
                guard = g;
            }
        };
        let reopen = reader
            .as_ref()
            .is_none_or(|r| !r.can_reach(wanted) || wanted > r.next_pts() + MAX_SKIP);
        if reopen {
            match VideoReader::open(cli, path, info, wanted, max_edge) {
                Ok(r) => reader = Some(r),
                Err(e) => {
                    reader = None;
                    if give_up(shared, &mut failures, "cannot open video for preview", &e) {
                        return;
                    }
                    continue;
                }
            }
        }
        if let Some(r) = reader.as_mut() {
            match r.frame_at(wanted) {
                Ok(Some(img)) => {
                    failures = 0;
                    // HDR video is tone mapped for the (SDR) preview.
                    let src = clipforge_export::sdr_frame(img);
                    if let Ok(mut l) = shared.latest.lock() {
                        *l = Some((wanted, src));
                    }
                    shared.changed.store(true, Ordering::SeqCst);
                }
                Ok(None) => {}
                Err(e) => {
                    reader = None;
                    if give_up(shared, &mut failures, "video read failed; will reopen", &e) {
                        return;
                    }
                }
            }
        }
    }
}

/// Counts a decoder failure; `true` (and the video flagged broken) once
/// `MAX_DECODE_FAILURES` happened in a row.
fn give_up(
    shared: &FetcherShared,
    failures: &mut u32,
    what: &str,
    e: &clipforge_media::MediaError,
) -> bool {
    *failures += 1;
    warn!(error = %e, failures = *failures, "{what}");
    if *failures >= MAX_DECODE_FAILURES {
        shared.broken.store(true, Ordering::SeqCst);
        shared.changed.store(true, Ordering::SeqCst);
        return true;
    }
    false
}

/// True if playing from `from` would make any sound.
pub(crate) fn audible_from(project: &Project, from: Ticks) -> bool {
    from < total_duration(&project.clips) && clipforge_export::audio::has_audio(project)
}

/// Media whose sound could not be played; each is logged once.
type Reported = Arc<Mutex<std::collections::HashSet<MediaId>>>;

/// True the first time `media` is reported.
fn first_report(reported: &Reported, media: MediaId) -> bool {
    reported.lock().is_ok_and(|mut r| r.insert(media))
}

/// Opens preview audio streams with the ffmpeg sidecar.
struct ReaderFactory {
    cli: FfmpegCli,
    paths: HashMap<MediaId, std::path::PathBuf>,
    reported: Reported,
}

impl ReaderFactory {
    fn new(cli: FfmpegCli, paths: HashMap<MediaId, std::path::PathBuf>) -> ReaderFactory {
        ReaderFactory {
            cli,
            paths,
            reported: Reported::default(),
        }
    }
}

impl AudioSourceFactory for ReaderFactory {
    fn open(&self, media: MediaId, start: Ticks) -> Option<Box<dyn AudioStream>> {
        let path = self.paths.get(&media)?;
        match AudioReader::open(&self.cli, path, start) {
            Ok(reader) => Some(Box::new(ReaderStream {
                reader,
                media,
                reported: Arc::clone(&self.reported),
            })),
            Err(e) => {
                if first_report(&self.reported, media) {
                    warn!(%media, error = %e, "cannot play the sound of this clip");
                }
                None
            }
        }
    }
}

struct ReaderStream {
    reader: AudioReader,
    media: MediaId,
    reported: Reported,
}

impl AudioStream for ReaderStream {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        match self.reader.read(buf) {
            Ok(n) => n,
            Err(e) => {
                if first_report(&self.reported, self.media) {
                    warn!(media = %self.media, error = %e, "cannot play the sound of this clip");
                }
                0
            }
        }
    }
}

/// Scans the audio tracks of the clips from `from` on in the background, so a
/// multi-track clip opens without a gap at its boundary. Bounded; the scan
/// results are memoised by `decodable_audio_tracks`.
fn warm_audio_tracks(
    cli: &FfmpegCli,
    paths: &HashMap<MediaId, std::path::PathBuf>,
    project: &Project,
    from: Ticks,
) {
    const MAX_WARMED: usize = 32;
    let places = clipforge_core::timeline::placements(&project.clips);
    let mut seen = std::collections::HashSet::new();
    let mut todo = Vec::new();
    for (clip, place) in project.clips.iter().zip(&places) {
        if !matches!(
            clip.source,
            clipforge_core::project::ClipSource::Video { .. }
        ) || place.start + clip.duration() <= from
        {
            continue;
        }
        if let Some(path) = paths.get(&clip.media)
            && seen.insert(clip.media)
        {
            todo.push(path.clone());
        }
        if todo.len() >= MAX_WARMED {
            break;
        }
    }
    if todo.is_empty() {
        return;
    }
    let cli = cli.clone();
    let _ = std::thread::Builder::new()
        .name("audio-track-scan".into())
        .spawn(move || {
            for path in todo {
                let _ = clipforge_media::audio_tracks::decodable_audio_tracks(&cli, &path);
            }
        });
}

struct AudioOutput {
    _stream: cpal::Stream,
    ring: Arc<Mutex<VecDeque<f32>>>,
    feeder_stop: Arc<AtomicBool>,
    feeder: Option<std::thread::JoinHandle<()>>,
}

impl AudioOutput {
    fn open() -> Option<AudioOutput> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let device = cpal::default_host().default_output_device()?;
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: AUDIO_SAMPLE_RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let ring: Arc<Mutex<VecDeque<f32>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(RING_FRAMES * 2)));
        let ring_cb = Arc::clone(&ring);
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [f32], _| {
                    let mut r = ring_cb
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for v in out.iter_mut() {
                        *v = r.pop_front().unwrap_or(0.0);
                    }
                },
                |e| warn!(error = %e, "audio stream error"),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(AudioOutput {
            _stream: stream,
            ring,
            feeder_stop: Arc::new(AtomicBool::new(false)),
            feeder: None,
        })
    }

    fn stop_feeder(&mut self) {
        self.feeder_stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.feeder.take() {
            let _ = t.join();
        }
        if let Ok(mut r) = self.ring.lock() {
            r.clear();
        }
    }

    fn start_feeder(&mut self, factory: ReaderFactory, project: Project, from: Ticks) {
        self.start_source(move |fill| {
            let mut mixer = Mixer::new(&project, &factory, from);
            fill(&mut |buf| mixer.fill(buf));
        });
    }

    /// Feeds the ring from `source` on a new feeder thread. `source` gets a
    /// function that pumps a sample source (`read` returns 0 at the end).
    fn start_source(
        &mut self,
        source: impl FnOnce(&mut dyn FnMut(&mut dyn FnMut(&mut [f32]) -> usize)) + Send + 'static,
    ) {
        self.stop_feeder();
        let stop = Arc::new(AtomicBool::new(false));
        self.feeder_stop = Arc::clone(&stop);
        let ring = Arc::clone(&self.ring);
        self.feeder = std::thread::Builder::new()
            .name("clipforge-audio-feed".into())
            .spawn(move || source(&mut |read| feed_loop(&stop, &ring, read)))
            .ok();
    }

    /// Whether the feeder still runs or samples wait in the ring.
    fn busy(&self) -> bool {
        let fed = self.feeder.as_ref().is_some_and(|t| !t.is_finished());
        fed || self.ring.lock().is_ok_and(|r| !r.is_empty())
    }
}

/// Pumps `read` (the timeline mix, or one file) into the ring, staying at
/// most `RING_FRAMES` ahead of the output.
fn feed_loop(
    stop: &AtomicBool,
    ring: &Mutex<VecDeque<f32>>,
    read: &mut dyn FnMut(&mut [f32]) -> usize,
) {
    let mut buf = vec![0.0f32; 2048 * AUDIO_CHANNELS];
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let room = {
            let r = ring
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            RING_FRAMES.saturating_sub(r.len() / AUDIO_CHANNELS)
        };
        if room < 1024 {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let want = room.min(2048) * AUDIO_CHANNELS;
        let n = read(&mut buf[..want]);
        if n == 0 {
            return;
        }
        ring.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(&buf[..n]);
    }
}

/// Owns fetchers and audio for the preview.
pub(crate) struct Player {
    cli: Option<FfmpegCli>,
    fetchers: Mutex<HashMap<MediaId, FrameFetcher>>,
    /// Videos whose decoder kept failing; not reopened this session.
    broken: Mutex<std::collections::HashSet<MediaId>>,
    audio: Mutex<Option<AudioOutput>>,
    audio_failed: AtomicBool,
    max_edge: u32,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").finish()
    }
}

impl Player {
    pub(crate) fn new(cli: Option<FfmpegCli>, max_edge: u32) -> Player {
        Player {
            cli,
            fetchers: Mutex::new(HashMap::new()),
            broken: Mutex::new(std::collections::HashSet::new()),
            audio: Mutex::new(None),
            audio_failed: AtomicBool::new(false),
            max_edge,
        }
    }

    /// Latest frame for `media`, requesting `t` for the next update.
    /// `open` supplies path and info when a fetcher has to be created.
    pub(crate) fn video_frame(
        &self,
        media: MediaId,
        t: Ticks,
        open: impl FnOnce() -> Option<(std::path::PathBuf, MediaInfo)>,
    ) -> Option<SourceImage> {
        let cli = self.cli.as_ref()?;
        if self.broken.lock().ok()?.contains(&media) {
            return None;
        }
        let mut fetchers = self.fetchers.lock().ok()?;
        let f = match fetchers.entry(media) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let (path, info) = open()?;
                e.insert(FrameFetcher::start(cli.clone(), path, info, self.max_edge))
            }
        };
        let latest = f.latest();
        if latest.as_ref().is_none_or(|(have, _)| *have != t) {
            f.request(t);
        }
        latest.map(|(_, img)| img)
    }

    /// Closes the reader of `media` and forgets that it failed (its file
    /// moved, #43).
    pub(crate) fn forget(&self, media: MediaId) {
        if let Ok(mut fetchers) = self.fetchers.lock() {
            fetchers.remove(&media);
        }
        if let Ok(mut broken) = self.broken.lock() {
            broken.remove(&media);
        }
    }

    /// True if a fetcher produced a new frame since the last call.
    pub(crate) fn take_changed(&self) -> bool {
        let Ok(fetchers) = self.fetchers.lock() else {
            return false;
        };
        // Every flag must be cleared, so no short-circuiting `any`.
        let mut changed = false;
        for f in fetchers.values() {
            changed |= f.shared.changed.swap(false, Ordering::SeqCst);
        }
        changed
    }

    /// Videos given up since the last call (their decoder kept failing);
    /// they show the placeholder from now on.
    pub(crate) fn take_broken(&self) -> Vec<MediaId> {
        let (Ok(mut fetchers), Ok(mut broken)) = (self.fetchers.lock(), self.broken.lock()) else {
            return Vec::new();
        };
        let newly: Vec<MediaId> = fetchers
            .iter()
            .filter(|(_, f)| f.shared.broken.load(Ordering::SeqCst))
            .map(|(id, _)| *id)
            .collect();
        for id in &newly {
            fetchers.remove(id);
            broken.insert(*id);
        }
        newly
    }

    /// Drops fetchers nobody asked for recently.
    pub(crate) fn prune(&self) {
        if let Ok(mut fetchers) = self.fetchers.lock() {
            fetchers.retain(|_, f| f.last_request.elapsed() < FETCHER_IDLE);
        }
    }

    /// Starts audio for the timeline from `from`.
    pub(crate) fn play_audio(&self, project: &Project, from: Ticks) {
        let Some(cli) = self.cli.clone() else { return };
        if !audible_from(project, from) {
            self.stop_audio();
            return;
        }
        let Ok(mut audio) = self.audio.lock() else {
            return;
        };
        if audio.is_none() && !self.audio_failed.load(Ordering::SeqCst) {
            *audio = AudioOutput::open();
            if audio.is_none() {
                warn!("no audio output device; playing silently");
                self.audio_failed.store(true, Ordering::SeqCst);
            }
        }
        if let Some(out) = audio.as_mut() {
            let paths = project
                .media
                .values()
                .map(|m| (m.id, m.path.clone()))
                .collect();
            warm_audio_tracks(&cli, &paths, project, from);
            out.start_feeder(ReaderFactory::new(cli, paths), project.clone(), from);
        }
    }

    /// Plays one audio file from its start (the "Generate music" preview);
    /// replaces whatever plays. `false` if there is no ffmpeg or no output.
    pub(crate) fn play_file(&self, path: &std::path::Path) -> bool {
        let Some(cli) = self.cli.clone() else {
            return false;
        };
        let Ok(mut audio) = self.audio.lock() else {
            return false;
        };
        if audio.is_none() && !self.audio_failed.load(Ordering::SeqCst) {
            *audio = AudioOutput::open();
            if audio.is_none() {
                warn!("no audio output device");
                self.audio_failed.store(true, Ordering::SeqCst);
            }
        }
        let Some(out) = audio.as_mut() else {
            return false;
        };
        let path = path.to_path_buf();
        out.start_source(
            move |fill| match AudioReader::open(&cli, &path, Ticks::ZERO) {
                Ok(mut reader) => fill(&mut |buf| reader.read(buf).unwrap_or(0)),
                Err(e) => warn!(error = %e, "cannot play the generated track"),
            },
        );
        true
    }

    /// Whether audio is still playing (a file preview ends by itself).
    pub(crate) fn audio_busy(&self) -> bool {
        self.audio
            .lock()
            .is_ok_and(|a| a.as_ref().is_some_and(AudioOutput::busy))
    }

    pub(crate) fn stop_audio(&self) {
        if let Ok(mut audio) = self.audio.lock()
            && let Some(out) = audio.as_mut()
        {
            out.stop_feeder();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_media_is_reported_once() {
        let reported = Reported::default();
        let media = MediaId::new();
        assert!(first_report(&reported, media));
        assert!(!first_report(&reported, media));
        assert!(first_report(&reported, MediaId::new()));
    }

    use clipforge_core::project::{ClipSource, MediaRef, RefKind, Transition, TransitionKind};
    use clipforge_core::{Clip, Command};

    fn project() -> Project {
        let mut p = Project::new();
        let mut media = Vec::new();
        let mut entries = Vec::new();
        for i in 0..3 {
            let id = MediaId::new();
            media.push(MediaRef {
                pixel_size: Some((16, 9)),
                duration: Some(Ticks::from_seconds(10)),
                name: "v".into(),
                ..MediaRef::new(id, RefKind::Video, format!("/v{i}"))
            });
            let mut c = Clip::video(id, Ticks::from_seconds(10));
            c.source = ClipSource::Video {
                in_point: Ticks::from_seconds(1),
                out_point: Ticks::from_seconds(3),
            };
            if i == 2 {
                c.transition_in = Transition {
                    kind: TransitionKind::CrossDissolve,
                    duration: Ticks::SECOND,
                };
            }
            entries.push((i, c));
        }
        Command::InsertClips { entries, media }
            .apply(&mut p)
            .unwrap();
        p
    }

    #[test]
    fn audio_plays_only_where_something_sounds() {
        let mut p = project();
        assert!(audible_from(&p, Ticks::ZERO));
        assert!(!audible_from(&p, Ticks::from_seconds(10)), "past the end");
        Command::SetMuted {
            indices: vec![0, 1, 2],
            muted: true,
        }
        .apply(&mut p)
        .unwrap();
        assert!(!audible_from(&p, Ticks::ZERO));
    }

    /// RMS of interleaved samples.
    pub(crate) fn rms(s: &[f32]) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let n = s.len().max(1) as f32;
        (s.iter().map(|v| v * v).sum::<f32>() / n).sqrt()
    }

    /// `secs` seconds of the project's sound from `from`, mixed the way the
    /// preview does (the player's ffmpeg readers).
    pub(crate) fn preview_mix(
        project: &Project,
        cli: &FfmpegCli,
        from: Ticks,
        secs: f64,
    ) -> Vec<f32> {
        let paths = project
            .media
            .values()
            .map(|m| (m.id, m.path.clone()))
            .collect();
        let factory = ReaderFactory::new(cli.clone(), paths);
        read_all(&mut Mixer::new(project, &factory, from), secs)
    }

    fn read_all(mixer: &mut Mixer<'_>, secs: f64) -> Vec<f32> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frames = (secs * f64::from(AUDIO_SAMPLE_RATE)) as usize;
        let mut out = vec![0.0f32; frames * AUDIO_CHANNELS];
        let mut done = 0;
        while done < out.len() {
            let n = mixer.fill(&mut out[done..]);
            if n == 0 {
                break;
            }
            done += n;
        }
        out.truncate(done);
        out
    }

    /// Loud enough to hear (the fixtures are tones at a moderate level).
    const AUDIBLE: f32 = 0.01;

    /// A song from a real file sounds in the preview and the export, as
    /// added and after a move and a trim, from the start and mid-show
    /// (#37; music was reported silent on Windows while video sound
    /// played).
    #[test]
    #[allow(clippy::print_stderr)]
    fn a_real_song_sounds_in_preview_and_export_after_moves_and_trims() {
        use clipforge_media::Prober;
        let Some(cli) = FfmpegCli::discover() else {
            eprintln!("ffmpeg not installed; skipping");
            return;
        };
        let file = crate::test_support::fixture("audio_stereo.m4a");
        let info = cli.probe(&file).unwrap();
        assert!(info.duration.is_some(), "the probe knows the song's length");
        let song = MediaRef {
            duration: info.duration,
            name: "song".into(),
            ..MediaRef::new(MediaId::new(), RefKind::Audio, file)
        };
        let photo = MediaRef::new(MediaId::new(), RefKind::Photo, "/p.jpg");
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(photo.id, Ticks::from_seconds(8)))],
            media: vec![photo],
        }
        .apply(&mut p)
        .unwrap();
        let music =
            clipforge_core::music::add_songs(&p, &p.music, std::slice::from_ref(&song), None);
        Command::SetMusic {
            music,
            media: vec![song],
        }
        .apply(&mut p)
        .unwrap();
        let preview =
            |p: &Project, ms: i64| rms(&preview_mix(p, &cli, Ticks::from_millis(ms), 0.5));
        let export = |p: &Project, ms: i64| {
            let sources = clipforge_export::sources::FileSources::for_project(
                p,
                clipforge_media::Backends::new(Some(cli.clone())),
            );
            let all = clipforge_export::audio::mix(p, &sources);
            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
            let at = (ms as usize) * AUDIO_SAMPLE_RATE as usize / 1000 * AUDIO_CHANNELS;
            rms(&all[at..(at + AUDIO_SAMPLE_RATE as usize / 2 * AUDIO_CHANNELS).min(all.len())])
        };
        assert!(preview(&p, 0) > AUDIBLE, "as added: {}", preview(&p, 0));
        assert!(preview(&p, 1_000) > AUDIBLE, "as added, mid-show");
        assert!(export(&p, 1_000) > AUDIBLE, "as added, exported");
        // Moved to 2 s and trimmed to start 0.5 s into the file.
        let mut music = p.music.clone();
        music.songs[0].start = Ticks::from_seconds(2);
        music.songs[0].source_in = Ticks::from_millis(500);
        Command::SetMusic {
            music,
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        assert!(preview(&p, 500) < 1e-4, "silent before the moved song");
        assert!(
            preview(&p, 2_000) > AUDIBLE,
            "moved: {}",
            preview(&p, 2_000)
        );
        assert!(preview(&p, 3_000) > AUDIBLE, "moved, mid-song");
        assert!(export(&p, 2_500) > AUDIBLE, "moved, exported");
    }
}
