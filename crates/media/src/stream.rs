//! Streaming decoders on top of the ffmpeg executable (ADR-0008).
//!
//! A [`VideoReader`] streams raw RGBA frames at a requested size from a
//! start time; an [`AudioReader`] streams interleaved stereo `f32` PCM at
//! 48 kHz. Both kill their child process on drop, and a watchdog kills it
//! when a read waits too long (`crate::process`).

use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use clipforge_core::{FrameRate, Ticks};

use crate::error::{MediaError, Result};
use crate::ffmpeg_cli::FfmpegCli;
use crate::info::MediaInfo;
use crate::kind::ColorTransfer;
use crate::probe::{DecodedImage, fit_within};
use crate::process::Process;

/// A decoded video frame. SDR sources arrive as 8-bit RGBA ready to show;
/// HDR sources (HLG, PQ) as 16-bit BT.2020 RGB in their own transfer, for
/// the colour pipeline to tone map (SDR output) or keep (HDR output).
#[derive(Clone, PartialEq, Eq)]
pub enum VideoFrame {
    Sdr(DecodedImage),
    Hdr(HdrImage),
}

/// 16-bit RGB samples of an HDR frame, exactly as coded (BT.2020 primaries,
/// full range, HLG or PQ transfer).
#[derive(Clone, PartialEq, Eq)]
pub struct HdrImage {
    pub width: u32,
    pub height: u32,
    pub transfer: ColorTransfer,
    /// Interleaved R, G, B; `width * height * 3` samples.
    pub rgb48: Vec<u16>,
}

impl std::fmt::Debug for HdrImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HdrImage")
            .field("size", &(self.width, self.height))
            .field("transfer", &self.transfer)
            .finish()
    }
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h) = self.size();
        f.debug_struct("VideoFrame")
            .field("size", &(w, h))
            .field("hdr", &matches!(self, VideoFrame::Hdr(_)))
            .finish()
    }
}

impl VideoFrame {
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        match self {
            VideoFrame::Sdr(i) => (i.width, i.height),
            VideoFrame::Hdr(i) => (i.width, i.height),
        }
    }
}

/// Sample rate every audio stream is converted to.
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
/// Channels every audio stream is converted to.
pub const AUDIO_CHANNELS: usize = 2;

/// Hardware decoder to request on this platform. ffmpeg treats a missing
/// device as a fatal option error, so [`VideoReader`] retries in software
/// when a hardware run yields no frames and remembers that here.
static HWACCEL_BROKEN: AtomicBool = AtomicBool::new(false);

fn default_hwaccel() -> Option<&'static str> {
    if HWACCEL_BROKEN.load(Ordering::Relaxed) {
        return None;
    }
    let platform = if cfg!(target_os = "macos") {
        Some("videotoolbox")
    } else if cfg!(windows) {
        Some("d3d11va")
    } else {
        None
    };
    hwaccel_unless_off(platform, std::env::var("CLIPFORGE_HWACCEL").ok().as_deref())
}

/// `CLIPFORGE_HWACCEL=off` decodes in software. CI sets it: the virtual
/// Macs of GitHub's runners have a VideoToolbox that fails mid-stream.
fn hwaccel_unless_off(platform: Option<&'static str>, env: Option<&str>) -> Option<&'static str> {
    if env.is_some_and(|v| v.trim().eq_ignore_ascii_case("off")) {
        None
    } else {
        platform
    }
}

fn seconds(t: Ticks) -> String {
    format!("{:.6}", t.as_seconds_f64().max(0.0))
}

pub(crate) fn spawn(
    cli: &FfmpegCli,
    args: &[String],
    path: &Path,
    capture_stderr: bool,
) -> Result<Child> {
    crate::quiet_command(&cli.location().ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if capture_stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()
        .map_err(|e| MediaError::ToolMissing {
            tool: "ffmpeg".into(),
            detail: format!("{e} ({})", path.display()),
        })
}

/// Streams video frames in presentation order from `start`.
pub struct VideoReader {
    /// The ffmpeg child, watched: a stalled read kills it.
    proc: Process,
    width: u32,
    height: u32,
    frame_rate: FrameRate,
    start: Ticks,
    /// Everything needed to respawn without hardware decoding.
    respawn: Option<(FfmpegCli, PathBuf, MediaInfo, u32)>,
    /// Index of the next frame to be read (relative to `start`).
    next: i64,
    /// Last frame read, kept for `frame_at` when the wanted time falls
    /// between frames.
    last: Option<(Ticks, VideoFrame)>,
    finished: bool,
    /// HLG / PQ sources are read as 16-bit RGB.
    hdr: Option<ColorTransfer>,
}

impl std::fmt::Debug for VideoReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoReader")
            .field("size", &(self.width, self.height))
            .field("next", &self.next)
            .finish()
    }
}

impl VideoReader {
    /// Starts decoding `path` at `start`, scaled so the longer displayed
    /// edge is at most `max_edge`. `info` must come from probing the file
    /// (display size, frame rate). Frames are delivered at a constant rate
    /// even for variable-frame-rate sources.
    pub fn open(
        cli: &FfmpegCli,
        path: &Path,
        info: &MediaInfo,
        start: Ticks,
        max_edge: u32,
    ) -> Result<VideoReader> {
        Self::open_with(cli, path, info, start, max_edge, default_hwaccel())
    }

    /// Like [`VideoReader::open`] with an explicit hardware decoder
    /// (`None` = software). A hardware run that produces no frames is
    /// retried in software once.
    pub fn open_with(
        cli: &FfmpegCli,
        path: &Path,
        info: &MediaInfo,
        start: Ticks,
        max_edge: u32,
        hwaccel: Option<&str>,
    ) -> Result<VideoReader> {
        let (dw, dh) = info
            .display_size()
            .ok_or_else(|| MediaError::Unsupported("no picture".into()))?;
        let (width, height) = fit_within(dw, dh, max_edge);
        // Even dimensions keep every downstream consumer (yuv420, encoders) happy.
        let (width, height) = (width.max(2) & !1, height.max(2) & !1);
        let frame_rate = info.frame_rate.unwrap_or(FrameRate::FPS_30);
        // HDR video keeps its full precision and its own transfer: 16-bit
        // RGB with the BT.2020 matrix, full range. Converting it for display
        // is the colour pipeline's job (ffmpeg's default would flatten it).
        let hdr = matches!(info.transfer, ColorTransfer::Hlg | ColorTransfer::Pq)
            .then_some(info.transfer);
        let (filter, pix_fmt) = if hdr.is_some() {
            (
                format!(
                    "scale={width}:{height}:flags=bicubic:in_color_matrix=bt2020:in_range=tv:out_range=pc,format=rgb48le"
                ),
                "rgb48le",
            )
        } else {
            (
                format!("scale={width}:{height}:flags=bicubic,format=rgba"),
                "rgba",
            )
        };
        let fps = format!("{}/{}", frame_rate.numerator(), frame_rate.denominator());
        let mut args: Vec<String> = vec!["-nostdin".into(), "-loglevel".into(), "error".into()];
        if let Some(hw) = hwaccel {
            args.extend(["-hwaccel".into(), hw.to_owned()]);
        }
        args.extend([
            "-ss".into(),
            seconds(start),
            "-i".into(),
            path.to_string_lossy().into_owned(),
            "-an".into(),
            "-sn".into(),
            "-vf".into(),
            filter,
            "-fps_mode".into(),
            "cfr".into(),
            "-r".into(),
            fps,
            "-f".into(),
            "rawvideo".into(),
            "-pix_fmt".into(),
            pix_fmt.into(),
            "pipe:1".into(),
        ]);
        Ok(VideoReader {
            proc: Process::spawn(cli, &args, path, 1 << 20)?,
            width,
            height,
            frame_rate,
            start,
            respawn: hwaccel.map(|_| (cli.clone(), path.to_path_buf(), info.clone(), max_edge)),
            next: 0,
            last: None,
            finished: false,
            hdr,
        })
    }

    /// Replaces this reader's process with a software-decoding one if the
    /// hardware attempt ended before delivering a single frame.
    fn fall_back_to_software(&mut self) -> Result<bool> {
        let Some((cli, path, info, max_edge)) = self.respawn.take() else {
            return Ok(false);
        };
        if self.next != 0 {
            return Ok(false);
        }
        tracing::warn!(path = %path.display(), "hardware decoding produced no frames; using software");
        HWACCEL_BROKEN.store(true, Ordering::Relaxed);
        let fresh = Self::open_with(&cli, &path, &info, self.start, max_edge, None)?;
        // The old process is killed and reaped as it drops.
        self.proc = fresh.proc;
        self.finished = false;
        Ok(true)
    }

    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Changes how long the watchdog lets the first and later reads wait
    /// before it kills ffmpeg (defaults 60 s and 15 s).
    pub fn set_stall_limits(&self, first: std::time::Duration, next: std::time::Duration) {
        self.proc.set_limits(first, next);
    }

    /// Presentation time of the next frame to be read.
    #[must_use]
    pub fn next_pts(&self) -> Ticks {
        self.start + Ticks::from_frames(self.next, self.frame_rate)
    }

    /// Whether frames come as 16-bit HDR samples.
    #[must_use]
    pub fn is_hdr(&self) -> bool {
        self.hdr.is_some()
    }

    /// Reads the next frame. `None` at end of stream.
    pub fn next_frame(&mut self) -> Result<Option<VideoFrame>> {
        if self.finished {
            return Ok(None);
        }
        let pixels = self.width as usize * self.height as usize;
        let len = if self.hdr.is_some() {
            pixels * 6
        } else {
            pixels * 4
        };
        let mut bytes = vec![0u8; len];
        match self.proc.read_exact(&mut bytes) {
            Ok(()) => {
                let pts = self.next_pts();
                self.next += 1;
                let img = match self.hdr {
                    Some(transfer) => VideoFrame::Hdr(HdrImage {
                        width: self.width,
                        height: self.height,
                        transfer,
                        rgb48: bytes
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| u16::from_le_bytes(*b))
                            .collect(),
                    }),
                    None => VideoFrame::Sdr(DecodedImage {
                        width: self.width,
                        height: self.height,
                        rgba: bytes,
                    }),
                };
                self.last = Some((pts, img.clone()));
                Ok(Some(img))
            }
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && !self.proc.stalled() => {
                if self.fall_back_to_software()? {
                    return self.next_frame();
                }
                self.finished = true;
                // A crash mid-stream must not look like the end of the video.
                self.proc.finish()?;
                Ok(None)
            }
            Err(e) => {
                self.finished = true;
                Err(self.proc.failure(&e))
            }
        }
    }

    /// The frame shown at source time `t` (>= the last request). Advances
    /// the stream, skipping frames as needed; returns the last frame when
    /// the stream ended before `t`.
    pub fn frame_at(&mut self, t: Ticks) -> Result<Option<VideoFrame>> {
        // Already have a frame that covers t?
        if let Some((pts, img)) = &self.last
            && *pts <= t
            && t < *pts + self.frame_rate.frame_duration()
        {
            return Ok(Some(img.clone()));
        }
        while self.next_pts() + self.frame_rate.frame_duration() <= t {
            if self.next_frame()?.is_none() {
                break;
            }
        }
        if self.finished {
            return Ok(self.last.as_ref().map(|(_, img)| img.clone()));
        }
        self.next_frame()
    }

    /// True if `t` lies at or after the current position, i.e. the stream
    /// can reach it without seeking backwards.
    #[must_use]
    pub fn can_reach(&self, t: Ticks) -> bool {
        match &self.last {
            Some((pts, _)) => t >= *pts,
            None => t >= self.start,
        }
    }
}

/// Streams interleaved stereo `f32` samples at 48 kHz from `start`. The
/// sound is the mix of every audio track ffmpeg can decode (ticket #31).
pub struct AudioReader {
    /// `None`: no decodable track, the reader is silent.
    proc: Option<Process>,
    file: PathBuf,
    finished: bool,
    /// The empty-handed exit was already logged.
    warned: bool,
    /// Samples (per channel) delivered so far.
    position: u64,
    start: Ticks,
}

impl std::fmt::Debug for AudioReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioReader")
            .field("position", &self.position)
            .finish()
    }
}

/// ffmpeg arguments that mix `tracks` (audio-relative indices) to stereo.
fn audio_args(path: &Path, start: Ticks, tracks: &[u32]) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-nostdin".into(),
        "-loglevel".into(),
        "error".into(),
        "-ss".into(),
        seconds(start),
        "-i".into(),
        path.to_string_lossy().into_owned(),
        "-vn".into(),
        "-sn".into(),
    ];
    if let [one] = tracks {
        args.push("-map".into());
        args.push(format!("0:a:{one}"));
    } else {
        let mut graph = String::new();
        for (k, i) in tracks.iter().enumerate() {
            graph.push_str(&format!(
                "[0:a:{i}]aformat=sample_fmts=flt:sample_rates={AUDIO_SAMPLE_RATE}:channel_layouts=stereo[a{k}];"
            ));
        }
        for k in 0..tracks.len() {
            graph.push_str(&format!("[a{k}]"));
        }
        graph.push_str(&format!(
            "amix=inputs={}:normalize=0:duration=longest[out]",
            tracks.len()
        ));
        args.push("-filter_complex".into());
        args.push(graph);
        args.push("-map".into());
        args.push("[out]".into());
    }
    args.extend(
        [
            "-ac",
            &AUDIO_CHANNELS.to_string(),
            "-ar",
            &AUDIO_SAMPLE_RATE.to_string(),
            "-f",
            "f32le",
            "pipe:1",
        ]
        .map(String::from),
    );
    args
}

impl AudioReader {
    /// Mixes every decodable audio track of `path`; a file without one
    /// yields a silent reader.
    pub fn open(cli: &FfmpegCli, path: &Path, start: Ticks) -> Result<AudioReader> {
        let tracks = crate::audio_tracks::decodable_audio_tracks(cli, path);
        Self::open_tracks(cli, path, start, &tracks)
    }

    pub(crate) fn open_tracks(
        cli: &FfmpegCli,
        path: &Path,
        start: Ticks,
        tracks: &[u32],
    ) -> Result<AudioReader> {
        let proc = if tracks.is_empty() {
            None
        } else {
            let args = audio_args(path, start, tracks);
            Some(Process::spawn_with(cli, &args, path, 1 << 16, true)?)
        };
        Ok(AudioReader {
            proc,
            file: path.to_path_buf(),
            finished: false,
            warned: false,
            position: 0,
            start,
        })
    }

    /// Fills `buf` (interleaved stereo) as far as possible. Returns the
    /// number of `f32` values written (a multiple of the channel count);
    /// zero at end of stream.
    pub fn read(&mut self, buf: &mut [f32]) -> Result<usize> {
        if self.finished || buf.is_empty() {
            return Ok(0);
        }
        let Some(proc) = self.proc.as_mut() else {
            return Ok(0);
        };
        let want = (buf.len() / AUDIO_CHANNELS) * AUDIO_CHANNELS;
        let mut bytes = vec![0u8; want * 4];
        let mut filled = 0;
        while filled < bytes.len() {
            match proc.read(&mut bytes[filled..]) {
                Ok(0) => {
                    self.finished = true;
                    if self.position > 0 || filled > 0 {
                        // A crash mid-stream must not sound like the end.
                        proc.finish()?;
                    } else if proc.stalled() {
                        return Err(proc.failure(&std::io::ErrorKind::TimedOut.into()));
                    } else if !self.warned {
                        self.warned = true;
                        let error = proc.stderr_tail();
                        tracing::warn!(file = %self.file.display(), %error, "audio decoder delivered nothing");
                    }
                    // No data and a failed exit: the file has no audio
                    // stream (ffmpeg refuses to write an empty output).
                    break;
                }
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted && !proc.stalled() => {}
                Err(e) => {
                    self.finished = true;
                    return Err(proc.failure(&e));
                }
            }
        }
        let values = filled / 4 / AUDIO_CHANNELS * AUDIO_CHANNELS;
        for (i, chunk) in bytes[..values * 4].as_chunks::<4>().0.iter().enumerate() {
            buf[i] = f32::from_le_bytes(*chunk);
        }
        self.position += (values / AUDIO_CHANNELS) as u64;
        Ok(values)
    }

    /// Source time of the next sample.
    #[must_use]
    pub fn position(&self) -> Ticks {
        #[allow(clippy::cast_possible_wrap)]
        let samples = self.position as i64;
        self.start + Ticks::from_samples(samples, AUDIO_SAMPLE_RATE)
    }
}

#[cfg(test)]
#[allow(clippy::print_stderr)]
mod tests {
    use super::*;
    use crate::probe::Prober;
    use crate::test_support::fixture;

    fn cli() -> Option<FfmpegCli> {
        let c = FfmpegCli::discover();
        if c.is_none() {
            eprintln!("ffmpeg not installed; skipping");
        }
        c
    }

    #[test]
    fn streams_frames_at_constant_rate_from_a_start_time() {
        let Some(cli) = cli() else { return };
        let path = fixture("video_sdr_h264.mp4");
        let info = cli.probe(&path).unwrap();
        let mut r = VideoReader::open(&cli, &path, &info, Ticks::from_millis(500), 96).unwrap();
        assert_eq!(r.size(), (96, 54));
        assert_eq!(r.next_pts(), Ticks::from_millis(500));
        let mut n = 0;
        while let Some(f) = r.next_frame().unwrap() {
            let VideoFrame::Sdr(f) = f else {
                panic!("SDR source decodes to 8-bit")
            };
            assert_eq!(f.rgba.len(), 96 * 54 * 4);
            n += 1;
        }
        // 2 s at 25 fps minus 0.5 s = 37 or 38 frames depending on rounding.
        assert!((36..=39).contains(&n), "{n}");
        assert!(r.next_frame().unwrap().is_none(), "stays finished");
    }

    #[test]
    fn hwaccel_off_switch_turns_hardware_decoding_off() {
        let vt = Some("videotoolbox");
        assert_eq!(hwaccel_unless_off(vt, None), vt);
        assert_eq!(hwaccel_unless_off(vt, Some("")), vt);
        assert_eq!(hwaccel_unless_off(vt, Some("on")), vt);
        assert_eq!(hwaccel_unless_off(vt, Some("off")), None);
        assert_eq!(hwaccel_unless_off(vt, Some(" OFF ")), None);
        assert_eq!(hwaccel_unless_off(None, None), None);
    }

    #[test]
    fn frame_at_skips_forward_and_holds_the_last_frame() {
        let Some(cli) = cli() else { return };
        let path = fixture("video_sdr_h264.mp4");
        let info = cli.probe(&path).unwrap();
        let mut r = VideoReader::open(&cli, &path, &info, Ticks::ZERO, 64).unwrap();
        let a = r.frame_at(Ticks::from_millis(1_000)).unwrap().unwrap();
        assert_eq!(
            r.next_pts(),
            Ticks::from_millis(1_040),
            "25 frames consumed"
        );
        let b = r.frame_at(Ticks::from_millis(1_010)).unwrap().unwrap();
        assert_eq!(a, b, "same source frame within one frame duration");
        assert!(r.can_reach(Ticks::from_millis(1_500)));
        assert!(!r.can_reach(Ticks::from_millis(100)));
        let end = r.frame_at(Ticks::from_seconds(10)).unwrap();
        assert!(end.is_some(), "past the end returns the last frame");
    }

    #[test]
    fn rotated_video_streams_in_display_orientation() {
        let Some(cli) = cli() else { return };
        let path = fixture("video_rotated_90.mov");
        let info = cli.probe(&path).unwrap();
        let mut r = VideoReader::open(&cli, &path, &info, Ticks::ZERO, 64).unwrap();
        assert_eq!(r.size(), (36, 64));
        let f = r.next_frame().unwrap().unwrap();
        assert_eq!(f.size(), (36, 64));
    }

    #[test]
    fn unusable_hardware_decoder_falls_back_to_software() {
        let Some(cli) = cli() else { return };
        let path = fixture("video_sdr_h264.mp4");
        let info = cli.probe(&path).unwrap();
        let mut r = VideoReader::open_with(
            &cli,
            &path,
            &info,
            Ticks::ZERO,
            64,
            Some("definitely-not-a-hwaccel"),
        )
        .unwrap();
        let mut n = 0;
        while r.next_frame().unwrap().is_some() {
            n += 1;
        }
        assert!(
            (48..=51).contains(&n),
            "software fallback must deliver the clip: {n}"
        );
        assert!(HWACCEL_BROKEN.load(Ordering::Relaxed));
        HWACCEL_BROKEN.store(false, Ordering::Relaxed);
    }

    #[test]
    fn audio_reader_delivers_stereo_48k_and_reports_position() {
        let Some(cli) = cli() else { return };
        let path = fixture("video_sdr_h264.mp4");
        let mut r = AudioReader::open(&cli, &path, Ticks::from_millis(500)).unwrap();
        let mut total = 0usize;
        let mut energy = 0.0f64;
        let mut buf = vec![0.0f32; 4096];
        loop {
            let n = r.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            total += n;
            energy += buf[..n]
                .iter()
                .map(|s| f64::from(*s) * f64::from(*s))
                .sum::<f64>();
        }
        let per_channel = total / AUDIO_CHANNELS;
        // 1.5 s of 48 kHz = 72 000 samples, allow codec padding.
        assert!((70_000..=74_000).contains(&per_channel), "{per_channel}");
        let rms = (energy / total as f64).sqrt();
        assert!(rms > 0.05, "the 440 Hz tone must be audible: rms {rms}");
        let pos = r.position().as_seconds_f64();
        assert!((1.95..=2.05).contains(&pos), "{pos}");
    }

    #[test]
    fn silent_video_yields_no_audio_and_photos_have_no_video_stream() {
        let Some(cli) = cli() else { return };
        let mut r = AudioReader::open(&cli, &fixture("video_hlg_hevc.mp4"), Ticks::ZERO).unwrap();
        let mut buf = vec![0.0f32; 1024];
        assert_eq!(r.read(&mut buf).unwrap(), 0);
        let info = cli.probe(&fixture("audio_mono.wav")).unwrap();
        assert!(matches!(
            VideoReader::open(&cli, &fixture("audio_mono.wav"), &info, Ticks::ZERO, 64),
            Err(MediaError::Unsupported(_))
        ));
    }

    #[test]
    fn hdr_video_decodes_to_16_bit_samples_in_its_own_transfer() {
        let Some(cli) = cli() else { return };
        let path = fixture("video_hlg_hevc.mp4");
        let info = cli.probe(&path).unwrap();
        let mut r = VideoReader::open(&cli, &path, &info, Ticks::ZERO, 96).unwrap();
        assert!(r.is_hdr());
        let f = r.frame_at(Ticks::from_millis(500)).unwrap().unwrap();
        let VideoFrame::Hdr(img) = f else {
            panic!("HLG source decodes to 16-bit")
        };
        assert_eq!(img.transfer, ColorTransfer::Hlg);
        assert_eq!(img.rgb48.len(), (img.width * img.height * 3) as usize);
        // Real 16-bit values: more distinct levels than 8 bits could hold
        // in the (smooth) test pattern, and within range.
        let mut levels: Vec<u16> = img.rgb48.iter().map(|v| v >> 4).collect();
        levels.sort_unstable();
        levels.dedup();
        assert!(
            levels.len() > 256,
            "{} distinct 12-bit levels",
            levels.len()
        );
    }

    /// A stand-in for ffmpeg: a shell script with `body`.
    #[cfg(unix)]
    fn fake_ffmpeg(body: &str) -> (tempfile::TempDir, FfmpegCli, MediaInfo) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("ffmpeg");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cli = FfmpegCli::new(crate::ffmpeg_cli::FfmpegLocation {
            ffmpeg: script.clone(),
            ffprobe: script,
        });
        let info = MediaInfo {
            kind: crate::kind::MediaKind::Video,
            width: Some(64),
            height: Some(36),
            rotation: crate::info::Rotation::None,
            duration: Some(Ticks::SECOND),
            frame_rate: Some(FrameRate::FPS_30),
            has_audio: false,
            transfer: ColorTransfer::Sdr,
            captured_at_ms: None,
            codec: "h264".into(),
        };
        (dir, cli, info)
    }

    #[test]
    #[cfg(unix)]
    fn a_hung_decoder_is_killed_and_reported() {
        let (_dir, cli, info) = fake_ffmpeg("exec sleep 30");
        let mut r =
            VideoReader::open_with(&cli, Path::new("x.mov"), &info, Ticks::ZERO, 64, None).unwrap();
        r.set_stall_limits(
            std::time::Duration::from_millis(300),
            std::time::Duration::from_millis(300),
        );
        let started = std::time::Instant::now();
        let err = r.next_frame().unwrap_err();
        assert!(matches!(err, MediaError::ToolStalled { .. }), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(r.next_frame().unwrap(), None, "finished after the stall");
    }

    #[test]
    #[cfg(unix)]
    fn a_crashed_decoder_is_an_error_not_the_end_of_the_video() {
        let (_dir, cli, info) = fake_ffmpeg("exit 3");
        let mut r =
            VideoReader::open_with(&cli, Path::new("x.mov"), &info, Ticks::ZERO, 64, None).unwrap();
        let err = r.next_frame().unwrap_err();
        assert!(matches!(err, MediaError::ToolFailed { .. }), "{err}");
    }

    #[test]
    #[cfg(unix)]
    fn a_decoder_that_ends_cleanly_is_the_end_of_the_video() {
        let (_dir, cli, info) = fake_ffmpeg("exit 0");
        let mut r =
            VideoReader::open_with(&cli, Path::new("x.mov"), &info, Ticks::ZERO, 64, None).unwrap();
        assert_eq!(r.next_frame().unwrap(), None);
    }

    #[test]
    #[cfg(unix)]
    fn a_hung_audio_decoder_is_killed_too() {
        let (_dir, cli, _) = fake_ffmpeg("exec sleep 30");
        let mut r = AudioReader::open_tracks(&cli, Path::new("x.m4a"), Ticks::ZERO, &[0]).unwrap();
        r.proc.as_ref().unwrap().set_limits(
            std::time::Duration::from_millis(300),
            std::time::Duration::from_millis(300),
        );
        let mut buf = [0f32; 64];
        let err = r.read(&mut buf).unwrap_err();
        assert!(matches!(err, MediaError::ToolStalled { .. }), "{err}");
        // A crash after some samples is an error...
        let (_dir2, cli2, _) =
            fake_ffmpeg("printf '\\000\\000\\000\\000\\000\\000\\000\\000'; exit 2");
        let mut crashed =
            AudioReader::open_tracks(&cli2, Path::new("x.m4a"), Ticks::ZERO, &[0]).unwrap();
        assert!(crashed.read(&mut buf).is_err(), "crash is an error");
        // ...a failed exit without any data means "no audio stream".
        let (_dir3, cli3, _) = fake_ffmpeg("exit 234");
        let mut silent =
            AudioReader::open_tracks(&cli3, Path::new("x.m4a"), Ticks::ZERO, &[0]).unwrap();
        assert_eq!(silent.read(&mut buf).unwrap(), 0);
    }

    /// Power of `freq` in interleaved stereo `samples` (Goertzel, left channel).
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

    fn read_all(r: &mut AudioReader, limit: usize) -> Vec<f32> {
        let mut out = Vec::new();
        let mut buf = vec![0.0f32; 4096];
        while out.len() < limit {
            let n = r.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        out
    }

    #[test]
    fn both_audio_tracks_of_a_mov_are_in_the_mix() {
        let Some(cli) = cli() else { return };
        let path = fixture("video_two_audio_tracks.mov");
        for start in [Ticks::ZERO, Ticks::from_millis(300)] {
            let mut r = AudioReader::open(&cli, &path, start).unwrap();
            let pcm = read_all(&mut r, 96_000);
            assert!(
                pcm.len() >= 48_000,
                "at least 0.5 s of stereo: {}",
                pcm.len()
            );
            let (p440, p880, ctl) = (
                tone_power(&pcm, 440.0),
                tone_power(&pcm, 880.0),
                tone_power(&pcm, 660.0),
            );
            assert!(p440 > ctl * 50.0, "440 Hz missing: {p440} vs {ctl}");
            assert!(p880 > ctl * 50.0, "880 Hz missing: {p880} vs {ctl}");
        }
    }

    #[test]
    fn a_file_without_decodable_tracks_is_silent() {
        let Some(cli) = cli() else { return };
        let mut r =
            AudioReader::open_tracks(&cli, &fixture("video_hlg_hevc.mp4"), Ticks::ZERO, &[])
                .unwrap();
        let mut buf = [0f32; 64];
        assert_eq!(r.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn the_mix_filter_normalises_every_track_to_stereo() {
        let args = audio_args(Path::new("a.mov"), Ticks::ZERO, &[0, 2]);
        let graph = args.iter().find(|a| a.contains("amix")).unwrap();
        assert_eq!(
            graph,
            "[0:a:0]aformat=sample_fmts=flt:sample_rates=48000:channel_layouts=stereo[a0];\
             [0:a:2]aformat=sample_fmts=flt:sample_rates=48000:channel_layouts=stereo[a1];\
             [a0][a1]amix=inputs=2:normalize=0:duration=longest[out]"
        );
        let single = audio_args(Path::new("a.mov"), Ticks::ZERO, &[1]);
        assert!(single.windows(2).any(|w| w == ["-map", "0:a:1"]));
    }
}
