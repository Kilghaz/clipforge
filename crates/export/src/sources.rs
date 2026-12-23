//! Full-resolution source pixels for export, decoded from the original
//! files with the media backends. A small cache keeps the most recent
//! pictures because transitions read two clips alternately.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clipforge_core::{MediaId, Project, Ticks};
use clipforge_media::{
    AudioReader, Backends, FfmpegCli, MediaInfo, Prober, StillDecoder, VideoFrame, VideoReader,
};
use clipforge_render::{HlgImage, SourceImage, SourceProvider, colour};

use crate::audio::{AudioSourceFactory, AudioStream};

const CACHE_ENTRIES: usize = 8;

/// A decoded video frame as an SDR picture. HDR frames are tone mapped in
/// horizontal bands on all cores (a 4K frame takes ~270 ms on one).
#[must_use]
pub fn sdr_frame(frame: VideoFrame) -> SourceImage {
    clipforge_render::sdr_source_with(frame, |rgb48, transfer, out| {
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        // Whole pixels per band: 3 samples in, 4 bytes out.
        let pixels = (rgb48.len() / 3).div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            for (src, dst) in rgb48.chunks(pixels * 3).zip(out.chunks_mut(pixels * 4)) {
                scope.spawn(move || colour::hdr16_to_sdr8_into(src, transfer, dst));
            }
        });
    })
}

pub struct FileSources {
    backends: Backends,
    ffmpeg: Option<FfmpegCli>,
    paths: HashMap<MediaId, PathBuf>,
    cache: Mutex<HashMap<MediaId, SourceImage>>,
    infos: Mutex<HashMap<MediaId, Option<MediaInfo>>>,
    /// Streaming readers (each an ffmpeg process), at most `MAX_READERS`,
    /// least recently used closed first; reopened when a request goes
    /// backwards. The `u64` is the last use.
    readers: Mutex<HashMap<MediaId, (VideoReader, u64)>>,
    reader_clock: std::sync::atomic::AtomicU64,
    /// Decoder failures in a row per video.
    failures: Mutex<HashMap<MediaId, u32>>,
    /// Videos given up after `MAX_DECODE_FAILURES`: rendered black, not
    /// reopened for every frame (a hung decoder costs the watchdog limit).
    undecodable: Mutex<std::collections::BTreeSet<MediaId>>,
    /// Media whose sound could not be played; each is logged once.
    audio_reported: Arc<Mutex<std::collections::BTreeSet<MediaId>>>,
    /// Readers and stills kept at most: enough for the two busiest
    /// neighbouring clips (collages show several at once).
    max_readers: usize,
    max_stills: usize,
}

/// Open video readers at least allowed: a transition needs two, a little
/// slack keeps alternating clips from reopening. Collages raise it
/// ([`reader_limit`]).
pub const MAX_READERS: usize = 4;

/// Readers and stills a project needs at once: the pictures of the two
/// busiest neighbouring clips (a transition shows both), plus slack.
#[must_use]
pub fn reader_limit(project: &Project) -> (usize, usize) {
    let count = |c: &clipforge_core::Clip, kind: clipforge_core::RefKind| {
        c.media_ids()
            .iter()
            .filter(|id| project.media.get(id).is_some_and(|m| m.kind == kind))
            .count()
    };
    let pair = |kind| {
        let per: Vec<usize> = project.clips.iter().map(|c| count(c, kind)).collect();
        per.windows(2)
            .map(|w| w[0] + w[1])
            .chain(per.first().copied())
            .max()
            .unwrap_or(0)
    };
    (
        MAX_READERS.max(pair(clipforge_core::RefKind::Video) + 2),
        CACHE_ENTRIES.max(pair(clipforge_core::RefKind::Photo) + 2),
    )
}

/// Decoder failures in a row after which a video is given up.
pub const MAX_DECODE_FAILURES: u32 = 3;

impl std::fmt::Debug for FileSources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSources")
            .field("media", &self.paths.len())
            .finish()
    }
}

impl FileSources {
    /// Uses the paths recorded in the project's media table.
    #[must_use]
    pub fn for_project(project: &Project, backends: Backends) -> FileSources {
        let paths = project
            .media
            .values()
            .map(|m| {
                // A cleaned photo is exported instead of the original while
                // its file exists.
                let picture = m.picture_path();
                let path = if picture.is_file() { picture } else { &m.path };
                (m.id, path.to_path_buf())
            })
            .collect();
        let (max_readers, max_stills) = reader_limit(project);
        FileSources {
            max_readers,
            max_stills,
            backends,
            ffmpeg: FfmpegCli::discover(),
            paths,
            cache: Mutex::new(HashMap::new()),
            infos: Mutex::new(HashMap::new()),
            readers: Mutex::new(HashMap::new()),
            reader_clock: std::sync::atomic::AtomicU64::new(0),
            failures: Mutex::new(HashMap::new()),
            undecodable: Mutex::new(std::collections::BTreeSet::new()),
            audio_reported: Arc::default(),
        }
    }

    /// Videos that could not be decoded (shown black in the export).
    #[must_use]
    pub fn undecodable(&self) -> Vec<MediaId> {
        self.undecodable
            .lock()
            .map(|u| u.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Counts a failure; gives the video up after `MAX_DECODE_FAILURES`.
    fn failed(&self, media: MediaId, error: &clipforge_media::MediaError) {
        let count = self.failures.lock().map_or(MAX_DECODE_FAILURES, |mut f| {
            let n = f.entry(media).or_insert(0);
            *n += 1;
            *n
        });
        tracing::warn!(%media, count, %error, "video decoding failed");
        if let Ok(mut readers) = self.readers.lock() {
            readers.remove(&media);
        }
        if count >= MAX_DECODE_FAILURES
            && let Ok(mut u) = self.undecodable.lock()
        {
            u.insert(media);
        }
    }

    fn info(&self, media: MediaId) -> Option<MediaInfo> {
        if let Some(cached) = self.infos.lock().ok().and_then(|m| m.get(&media).cloned()) {
            return cached;
        }
        let info = self
            .paths
            .get(&media)
            .and_then(|p| self.backends.probe(p).ok());
        if let Ok(mut m) = self.infos.lock() {
            m.insert(media, info.clone());
        }
        info
    }
}

impl AudioSourceFactory for FileSources {
    fn open(&self, media: MediaId, start: Ticks) -> Option<Box<dyn AudioStream>> {
        let cli = self.ffmpeg.as_ref()?;
        let path = self.paths.get(&media)?;
        if !self.info(media)?.has_audio {
            return None;
        }
        match AudioReader::open(cli, path, start) {
            Ok(reader) => Some(Box::new(ReaderStream {
                reader,
                media,
                reported: Arc::clone(&self.audio_reported),
            })),
            Err(error) => {
                if first_audio_report(&self.audio_reported, media) {
                    tracing::warn!(%media, %error, "cannot play the sound of this clip");
                }
                None
            }
        }
    }
}

/// True the first time the sound of `media` is reported.
fn first_audio_report(
    reported: &Mutex<std::collections::BTreeSet<MediaId>>,
    media: MediaId,
) -> bool {
    reported.lock().is_ok_and(|mut r| r.insert(media))
}

struct ReaderStream {
    reader: AudioReader,
    media: MediaId,
    reported: Arc<Mutex<std::collections::BTreeSet<MediaId>>>,
}

impl AudioStream for ReaderStream {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        match self.reader.read(buf) {
            Ok(n) => n,
            Err(error) => {
                if first_audio_report(&self.reported, self.media) {
                    tracing::warn!(media = %self.media, %error, "cannot play the sound of this clip");
                }
                0
            }
        }
    }
}

impl FileSources {
    /// The decoded frame of `media` at `source_time`, reusing the streaming
    /// reader while the requests move forward.
    fn frame(&self, media: MediaId, source_time: Ticks, max_edge: u32) -> Option<VideoFrame> {
        let cli = self.ffmpeg.as_ref()?;
        if self.undecodable.lock().ok()?.contains(&media) {
            return None;
        }
        let path = self.paths.get(&media)?;
        let info = self.info(media)?;
        let (dw, dh) = info.display_size()?;
        let wanted_edge = max_edge.min(dw.max(dh));
        let mut readers = self.readers.lock().ok()?;
        let now = self
            .reader_clock
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let needs_new = readers.get(&media).is_none_or(|(r, _)| {
            let (rw, rh) = r.size();
            !r.can_reach(source_time) || rw.max(rh) < wanted_edge
        });
        if needs_new {
            match VideoReader::open(cli, path, &info, source_time, max_edge) {
                Ok(reader) => {
                    readers.insert(media, (reader, now));
                    while readers.len() > self.max_readers {
                        let Some(oldest) = readers
                            .iter()
                            .filter(|(k, _)| **k != media)
                            .min_by_key(|(_, (_, used))| *used)
                            .map(|(k, _)| *k)
                        else {
                            break;
                        };
                        readers.remove(&oldest);
                    }
                }
                Err(e) => {
                    drop(readers);
                    self.failed(media, &e);
                    return None;
                }
            }
        }
        let (reader, used) = readers.get_mut(&media)?;
        *used = now;
        match reader.frame_at(source_time) {
            Ok(frame) => {
                if let Ok(mut f) = self.failures.lock() {
                    f.remove(&media);
                }
                frame
            }
            Err(e) => {
                drop(readers);
                self.failed(media, &e);
                None
            }
        }
    }
}

impl SourceProvider for FileSources {
    /// SDR output: HDR videos tone mapped.
    fn video_frame(
        &self,
        media: MediaId,
        source_time: Ticks,
        max_edge: u32,
    ) -> Option<SourceImage> {
        self.frame(media, source_time, max_edge).map(sdr_frame)
    }

    /// HDR output: HDR videos at full range (HLG); SDR videos come through
    /// `video_frame` and are converted by the compositor.
    fn video_frame_hlg(
        &self,
        media: MediaId,
        source_time: Ticks,
        max_edge: u32,
    ) -> Option<HlgImage> {
        let frame = self.frame(media, source_time, max_edge)?;
        clipforge_render::hlg_source(&frame)
    }

    fn still(&self, media: MediaId, max_edge: u32) -> Option<SourceImage> {
        if let Some(img) = self.cache.lock().ok().and_then(|c| c.get(&media).cloned()) {
            return Some(img);
        }
        let path = self.paths.get(&media)?;
        let decoded = match self.backends.decode_scaled(path, max_edge) {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(%media, error = %e, "cannot decode source for export");
                return None;
            }
        };
        let img = SourceImage {
            width: decoded.width,
            height: decoded.height,
            rgba: Arc::new(decoded.rgba),
        };
        if let Ok(mut c) = self.cache.lock() {
            if c.len() >= self.max_stills {
                c.clear();
            }
            c.insert(media, img.clone());
        }
        Some(img)
    }
}

#[cfg(test)]
#[allow(clippy::print_stderr)]
mod tests {
    use super::*;
    use crate::{EncodePlan, ExportOptions, Exporter, TimelineFrames};
    use clipforge_core::project::{MediaRef, RefKind, Transition, TransitionKind};
    use clipforge_core::{Aspect, Clip, Command, FrameRate, Ticks};
    use clipforge_jobs::CancellationToken;
    use clipforge_media::{FfmpegLocation, Prober};
    use clipforge_render::{Compositor, RenderQuality};

    fn hlg_frame(width: u32, height: u32) -> VideoFrame {
        let n = (width * height) as usize;
        let rgb48 = (0..n * 3).map(|i| (i * 131 % 65_536) as u16).collect();
        VideoFrame::Hdr(clipforge_media::HdrImage {
            width,
            height,
            transfer: clipforge_media::ColorTransfer::Hlg,
            rgb48,
        })
    }

    #[test]
    fn collages_raise_the_reader_and_still_limits() {
        use clipforge_core::{Collage, CollageLayout, CollageSpacing};
        let mut p = Project::new();
        let refs: Vec<MediaRef> = (0..6)
            .map(|i| MediaRef {
                duration: Some(Ticks::from_seconds(5)),
                ..MediaRef::new(
                    clipforge_core::MediaId::new(),
                    if i < 4 {
                        RefKind::Video
                    } else {
                        RefKind::Photo
                    },
                    "/v",
                )
            })
            .collect();
        assert_eq!(reader_limit(&p), (MAX_READERS, CACHE_ENTRIES));
        let collage = Collage {
            layout: CollageLayout::SixGrid,
            slots: refs.iter().map(|r| r.id).collect(),
            background: Default::default(),
            spacing: CollageSpacing::None,
            framing: Vec::new(),
        };
        Command::InsertClips {
            entries: vec![
                (0, Clip::collage(collage.clone(), Ticks::SECOND)),
                (1, Clip::collage(collage, Ticks::SECOND)),
            ],
            media: refs,
        }
        .apply(&mut p)
        .unwrap();
        // Two collages of four videos meet in a transition: 8 + 2 slack.
        assert_eq!(reader_limit(&p), (10, CACHE_ENTRIES));
    }

    #[test]
    fn parallel_tone_mapping_matches_the_single_threaded_one() {
        // An odd size so the bands do not divide evenly.
        let frame = hlg_frame(37, 23);
        let parallel = sdr_frame(frame.clone());
        let single = clipforge_render::sdr_source(frame);
        assert_eq!(parallel.rgba, single.rgba);
        assert_eq!(parallel.rgba.len(), 37 * 23 * 4);
    }

    #[test]
    #[ignore = "timing, run manually"]
    #[allow(clippy::print_stderr)]
    fn parallel_tone_mapping_frame_time() {
        let frame = hlg_frame(3840, 2160);
        let start = std::time::Instant::now();
        for _ in 0..5 {
            std::hint::black_box(sdr_frame(frame.clone()));
        }
        eprintln!(
            "parallel tone map 4K: {:.1} ms/frame",
            start.elapsed().as_secs_f64() * 200.0
        );
    }

    /// Twelve videos in a row never keep more than `MAX_READERS` ffmpeg
    /// processes open.
    #[test]
    #[cfg(unix)]
    fn open_readers_are_capped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("ffmpeg");
        std::fs::write(&script, "#!/bin/sh\nexec cat /dev/zero\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut p = Project::new();
        let mut ids = Vec::new();
        for i in 0..12 {
            let mut v = media_ref(dir.path().join(format!("clip{i}.mov")));
            v.kind = RefKind::Video;
            ids.push(v.id);
            p.media.insert(v.id, v);
        }
        let mut s = FileSources::for_project(&p, Backends::new(None));
        s.ffmpeg = Some(FfmpegCli::new(clipforge_media::FfmpegLocation {
            ffmpeg: script.clone(),
            ffprobe: script,
        }));
        for id in &ids {
            s.infos.lock().unwrap().insert(*id, Some(video_info()));
        }
        for id in &ids {
            assert!(s.video_frame(*id, Ticks::ZERO, 64).is_some());
            assert!(s.readers.lock().unwrap().len() <= MAX_READERS);
        }
        assert!(s.undecodable().is_empty());
    }

    #[cfg(unix)]
    fn video_info() -> MediaInfo {
        MediaInfo {
            kind: clipforge_media::MediaKind::Video,
            width: Some(64),
            height: Some(36),
            rotation: clipforge_media::Rotation::None,
            duration: Some(Ticks::SECOND),
            frame_rate: Some(FrameRate::FPS_30),
            has_audio: false,
            transfer: clipforge_media::ColorTransfer::Sdr,
            captured_at_ms: None,
            codec: "h264".into(),
        }
    }

    /// A video whose decoder always crashes is given up after three tries
    /// and then costs nothing per frame.
    #[test]
    #[cfg(unix)]
    fn a_video_that_keeps_failing_is_given_up() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("ffmpeg");
        std::fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut v = media_ref(dir.path().join("clip.mov"));
        v.kind = RefKind::Video;
        let mut p = Project::new();
        p.media.insert(v.id, v.clone());
        let mut s = FileSources::for_project(&p, Backends::new(None));
        s.ffmpeg = Some(FfmpegCli::new(clipforge_media::FfmpegLocation {
            ffmpeg: script.clone(),
            ffprobe: script,
        }));
        s.infos.lock().unwrap().insert(v.id, Some(video_info()));
        for _ in 0..MAX_DECODE_FAILURES {
            assert!(s.video_frame(v.id, Ticks::ZERO, 64).is_none());
        }
        assert_eq!(s.undecodable(), [v.id]);
        // Given up: no more processes.
        std::fs::remove_file(dir.path().join("ffmpeg")).unwrap();
        assert!(s.video_frame(v.id, Ticks::ZERO, 64).is_none());
        assert_eq!(s.undecodable(), [v.id]);
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name)
    }

    fn media_ref(path: PathBuf) -> MediaRef {
        MediaRef {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            ..MediaRef::new(MediaId::new(), RefKind::Photo, path)
        }
    }

    /// A partly transparent PNG as the first photo was almost black in the
    /// video: the GPU blended it, the preview did not.
    #[test]
    fn a_transparent_photo_renders_the_same_on_gpu_and_cpu() {
        use clipforge_render::FrameRenderer;
        let a = media_ref(fixture("photo_portrait.png"));
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(a.id, Ticks::SECOND))],
            media: vec![a],
        }
        .apply(&mut p)
        .unwrap();
        let s = FileSources::for_project(&p, Backends::new(None));
        let mean = |r: &dyn FrameRenderer| {
            let f = r.render(&p, Ticks::ZERO, RenderQuality::Preview, &s);
            let sum: u64 = f
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| c[..3].iter().map(|v| u64::from(*v)).sum::<u64>())
                .sum();
            sum / (f.rgba.len() as u64 / 4 * 3)
        };
        let cpu = mean(&Compositor::new());
        assert!(cpu > 30, "the picture shows: {cpu}");
        let Some(gpu) = clipforge_render::GpuCompositor::new() else {
            eprintln!("no GPU; skipping");
            return;
        };
        assert!(mean(&gpu).abs_diff(cpu) <= 1, "{} != {cpu}", mean(&gpu));
    }

    #[test]
    fn decodes_real_files_and_caches() {
        let a = media_ref(fixture("photo_landscape.jpg"));
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(a.id, Ticks::SECOND))],
            media: vec![a.clone()],
        }
        .apply(&mut p)
        .unwrap();
        let s = FileSources::for_project(&p, Backends::new(None));
        let img = s.still(a.id, 4000).unwrap();
        assert_eq!((img.width, img.height), (320, 180));
        assert!(s.still(MediaId::new(), 100).is_none());
        assert_eq!(s.cache.lock().unwrap().len(), 1);
    }

    fn centre_rgb(img: &SourceImage) -> [u8; 3] {
        let i = ((img.height / 2 * img.width + img.width / 2) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    }

    #[test]
    fn a_cleaned_photo_is_decoded_instead_of_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let cleaned = dir.path().join("cleaned.jpg");
        let bytes = clipforge_media::DecodedImage {
            width: 320,
            height: 180,
            rgba: [255u8, 0, 255, 255].repeat(320 * 180),
        }
        .to_jpeg(95)
        .unwrap();
        std::fs::write(&cleaned, bytes).unwrap();
        let mut a = media_ref(fixture("photo_landscape.jpg"));
        a.cleaned = Some(cleaned);
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(a.id, Ticks::SECOND))],
            media: vec![a.clone()],
        }
        .apply(&mut p)
        .unwrap();
        let s = FileSources::for_project(&p, Backends::new(None));
        let [r, g, b] = centre_rgb(&s.still(a.id, 4000).unwrap());
        assert!(r > 200 && g < 60 && b > 200, "magenta, got {r},{g},{b}");

        // The cleaned file is gone: the original comes back.
        let mut gone = a.clone();
        gone.cleaned = Some(dir.path().join("missing.png"));
        let mut p2 = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(gone.id, Ticks::SECOND))],
            media: vec![gone.clone()],
        }
        .apply(&mut p2)
        .unwrap();
        let s2 = FileSources::for_project(&p2, Backends::new(None));
        let [r, g, b] = centre_rgb(&s2.still(gone.id, 4000).unwrap());
        assert!(!(r > 200 && g < 60 && b > 200), "original, got {r},{g},{b}");
    }

    /// Music path: a real song under photos, looped past its end.
    #[test]
    fn mixes_a_real_song_under_photos() {
        if FfmpegLocation::discover().is_none() {
            eprintln!("ffmpeg not installed; skipping");
            return;
        }
        let photo = media_ref(fixture("photo_landscape.jpg"));
        let mut song = media_ref(fixture("audio_stereo.m4a"));
        song.kind = RefKind::Audio;
        song.duration = Some(Ticks::from_seconds(3));
        let mut p = Project::new();
        Command::InsertClips {
            entries: vec![(0, Clip::photo(photo.id, Ticks::from_seconds(4)))],
            media: vec![photo],
        }
        .apply(&mut p)
        .unwrap();
        let music = clipforge_core::Music {
            songs: vec![clipforge_core::Song::new(song.id)],
            fade_out: Ticks::ZERO,
            ..clipforge_core::Music::default()
        };
        Command::SetMusic {
            music,
            media: vec![song],
        }
        .apply(&mut p)
        .unwrap();
        let sources = FileSources::for_project(&p, Backends::discover());
        let samples = crate::audio::mix(&p, &sources);
        assert_eq!(samples.len(), 4 * 48_000 * 2);
        let rms = |range: std::ops::Range<usize>| {
            let s = &samples[range.start * 96_000..range.end * 96_000];
            (s.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / s.len() as f64).sqrt()
        };
        assert!(rms(1..2) > 0.05, "song plays: {}", rms(1..2));
        assert!(rms(3..4) > 0.05, "and loops: {}", rms(3..4));
    }

    /// Video path: a trimmed clip with its audio, through readers, mix and ffmpeg.
    #[test]
    fn exports_a_trimmed_video_clip_with_audio() {
        let Some(loc) = FfmpegLocation::discover() else {
            eprintln!("ffmpeg not installed; skipping");
            return;
        };
        let mut v = media_ref(fixture("video_sdr_h264.mp4"));
        v.kind = RefKind::Video;
        v.duration = Some(Ticks::from_seconds(2));
        let mut p = Project::new();
        p.settings.frame_rate = FrameRate::FPS_25;
        let mut clip = Clip::video(v.id, Ticks::from_seconds(2));
        clip.source = clipforge_core::ClipSource::Video {
            in_point: Ticks::from_millis(500),
            out_point: Ticks::from_millis(1_500),
        };
        Command::InsertClips {
            entries: vec![(0, clip)],
            media: vec![v],
        }
        .apply(&mut p)
        .unwrap();

        let sources = FileSources::for_project(&p, Backends::discover());
        assert!(crate::audio::has_audio(&p));
        let samples = crate::audio::mix(&p, &sources);
        assert_eq!(samples.len(), 48_000 * 2, "one second of stereo");
        let rms = (samples
            .iter()
            .map(|s| f64::from(*s) * f64::from(*s))
            .sum::<f64>()
            / samples.len() as f64)
            .sqrt();
        assert!(rms > 0.05, "tone present: {rms}");

        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mix.wav");
        crate::audio::write_wav(&wav, &samples).unwrap();
        let out = dir.path().join("video.mp4");
        let mut plan = EncodePlan::build(
            &ExportOptions::default(),
            Aspect::Landscape16x9,
            FrameRate::FPS_25,
        );
        plan.width = 960;
        plan.height = 540;
        plan.video_bitrate_kbps = 1500;
        let mut exporter = Exporter::new(loc.ffmpeg.clone()).unwrap();
        exporter.prefer_hardware = false;
        let compositor = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &compositor, &sources, RenderQuality::Preview);
        let report = exporter
            .run(
                &plan,
                &mut frames,
                Some(&wav),
                &out,
                &CancellationToken::new(),
                |_| {},
            )
            .unwrap();
        assert_eq!(report.frames, 25);
        let info = clipforge_media::FfmpegCli::new(loc).probe(&out).unwrap();
        assert!(info.has_audio, "audio track muxed");
        assert_eq!((info.width, info.height), (Some(960), Some(540)));
        let d = info.duration.unwrap().as_seconds_f64();
        assert!((0.9..=1.1).contains(&d), "{d}");
        // The picture at the middle must not be the placeholder colour.
        let mid = compositor.render(
            &p,
            Ticks::from_millis(500),
            RenderQuality::Preview,
            &sources,
        );
        let px = mid.pixel(480, 270);
        assert_ne!(&px[..3], &[40, 42, 48], "video frame decoded");
    }

    fn tone_power(samples: &[f32], freq: f64) -> f64 {
        let mono: Vec<f64> = samples.chunks(2).map(|c| f64::from(c[0])).collect();
        let w = 2.0 * std::f64::consts::PI * freq / 48_000.0;
        let coeff = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0f64, 0.0f64);
        for x in &mono {
            let s0 = x + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - coeff * s1 * s2) / (mono.len() as f64).powi(2)
    }

    fn assert_both_tones(samples: &[f32], what: &str) {
        let (a, b, ctl) = (
            tone_power(samples, 440.0),
            tone_power(samples, 880.0),
            tone_power(samples, 660.0),
        );
        assert!(a > ctl * 50.0, "{what}: 440 Hz missing ({a} vs {ctl})");
        assert!(b > ctl * 50.0, "{what}: 880 Hz missing ({b} vs {ctl})");
    }

    /// Ticket #31: every audio track of a .mov is mixed into the export.
    #[test]
    fn exports_every_audio_track_of_a_mov() {
        let Some(loc) = FfmpegLocation::discover() else {
            eprintln!("ffmpeg not installed; skipping");
            return;
        };
        let mut v = media_ref(fixture("video_two_audio_tracks.mov"));
        v.kind = RefKind::Video;
        v.duration = Some(Ticks::from_seconds(2));
        let mut p = Project::new();
        p.settings.frame_rate = FrameRate::FPS_25;
        let mut clip = Clip::video(v.id, Ticks::from_seconds(2));
        clip.source = clipforge_core::ClipSource::Video {
            in_point: Ticks::ZERO,
            out_point: Ticks::SECOND,
        };
        Command::InsertClips {
            entries: vec![(0, clip)],
            media: vec![v],
        }
        .apply(&mut p)
        .unwrap();
        let sources = FileSources::for_project(&p, Backends::discover());
        let samples = crate::audio::mix(&p, &sources);
        assert_both_tones(&samples, "the mix");

        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mix.wav");
        crate::audio::write_wav(&wav, &samples).unwrap();
        let out = dir.path().join("video.mp4");
        let mut plan = EncodePlan::build(
            &ExportOptions::default(),
            Aspect::Landscape16x9,
            FrameRate::FPS_25,
        );
        plan.width = 960;
        plan.height = 540;
        plan.video_bitrate_kbps = 800;
        let mut exporter = Exporter::new(loc.ffmpeg.clone()).unwrap();
        exporter.prefer_hardware = false;
        let compositor = Compositor::new();
        let mut frames = TimelineFrames::new(&p, &compositor, &sources, RenderQuality::Preview);
        exporter
            .run(
                &plan,
                &mut frames,
                Some(&wav),
                &out,
                &CancellationToken::new(),
                |_| {},
            )
            .unwrap();
        let cli = clipforge_media::FfmpegCli::new(loc);
        assert!(cli.probe(&out).unwrap().has_audio, "audio track muxed");
        let mut reader = AudioReader::open(&cli, &out, Ticks::ZERO).unwrap();
        let mut decoded = Vec::new();
        let mut buf = vec![0.0f32; 4096];
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            decoded.extend_from_slice(&buf[..n]);
        }
        assert_both_tones(&decoded, "the exported file");
    }

    #[test]
    fn a_media_is_reported_once() {
        let reported = Mutex::new(std::collections::BTreeSet::new());
        let m = MediaId::new();
        assert!(first_audio_report(&reported, m));
        assert!(!first_audio_report(&reported, m));
    }

    /// The whole photo path: real JPEG/PNG files → compositor → yuv → ffmpeg → mp4.
    #[test]
    fn exports_a_two_photo_slideshow_with_a_dissolve() {
        let Some(loc) = FfmpegLocation::discover() else {
            eprintln!("ffmpeg not installed; skipping");
            return;
        };
        let a = media_ref(fixture("photo_landscape.jpg"));
        let b = media_ref(fixture("photo_portrait.png"));
        let mut p = Project::new();
        p.settings.frame_rate = FrameRate::FPS_25;
        let mut second = Clip::photo(b.id, Ticks::SECOND);
        second.transition_in = Transition {
            kind: TransitionKind::CrossDissolve,
            duration: Ticks::from_millis(400),
        };
        Command::InsertClips {
            entries: vec![(0, Clip::photo(a.id, Ticks::SECOND)), (1, second)],
            media: vec![a, b],
        }
        .apply(&mut p)
        .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("slideshow.mp4");
        let mut plan = EncodePlan::build(
            &ExportOptions::default(),
            Aspect::Landscape16x9,
            FrameRate::FPS_25,
        );
        // Preview quality renders 960x540; the plan must match the frames.
        plan.width = 960;
        plan.height = 540;
        plan.video_bitrate_kbps = 1500;
        let mut exporter = Exporter::new(loc.ffmpeg.clone()).unwrap();
        exporter.prefer_hardware = false;
        let compositor = Compositor::new();
        let sources = FileSources::for_project(&p, Backends::new(None));
        let mut frames = TimelineFrames::new(&p, &compositor, &sources, RenderQuality::Preview);
        let report = exporter
            .run(
                &plan,
                &mut frames,
                None,
                &out,
                &CancellationToken::new(),
                |_| {},
            )
            .unwrap();
        // 1.6 s total at 25 fps = 40 frames.
        assert_eq!(report.frames, 40);
        let info = clipforge_media::FfmpegCli::new(loc).probe(&out).unwrap();
        assert_eq!((info.width, info.height), (Some(960), Some(540)));
        let d = info.duration.unwrap().as_seconds_f64();
        assert!((1.5..=1.7).contains(&d), "{d}");
    }
}
