//! Which audio tracks of a file ffmpeg can actually decode.
//!
//! A `.mov` may carry several audio tracks, some of them in a codec the
//! bundled ffmpeg cannot play. Playback and export mix only the tracks
//! listed here (ticket #31).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use crate::{FfmpegCli, MediaError};

/// Upper bound for the probe and for each 0.2 s trial decode.
const STEP_TIMEOUT: Duration = Duration::from_secs(5);

type Entry = (u64, Option<SystemTime>, Vec<u32>);

/// One entry per path; replaced when the file's size or mtime changes.
static MEMO: LazyLock<Mutex<HashMap<PathBuf, Entry>>> = LazyLock::new(Mutex::default);

/// Indexes (`0:a:<i>`) of the audio tracks of `path` that ffmpeg can decode, in file order.
/// One ffprobe call lists the audio streams; each track is then trial-decoded
/// (`-map 0:a:<i> -t 0.2 -f null -`, stderr captured). Undecodable tracks are skipped with
/// `tracing::warn!(file = %path.display(), track = i, error = %stderr_tail, "audio track cannot be played")`.
/// Every process is limited to a few seconds. The result is memoised per path and replaced
/// when the file's size or mtime changes; results caused by a timeout, a spawn error or a
/// failed probe are not memoised, nor are files whose metadata cannot be read (cloud files);
/// they are scanned every time. A missing file, a file without audio or a failed probe
/// returns an empty Vec.
#[must_use]
pub fn decodable_audio_tracks(cli: &FfmpegCli, path: &Path) -> Vec<u32> {
    let stamp = match std::fs::metadata(path) {
        Ok(meta) => Stamp::Known(meta.len(), meta.modified().ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!(file = %path.display(), "no audio tracks: file missing");
            return Vec::new();
        }
        // Cloud files (OneDrive, iCloud on Windows) can refuse their
        // metadata while ffmpeg reads them fine.
        Err(error) => {
            tracing::debug!(file = %path.display(), %error, "file metadata unreadable; scanning anyway");
            Stamp::Unreadable
        }
    };
    tracks_for(cli, path, stamp)
}

/// What the memo checks a file against.
#[derive(Clone, Copy, PartialEq)]
enum Stamp {
    /// Size and modification time.
    Known(u64, Option<SystemTime>),
    /// No metadata: scan every time, remember nothing.
    Unreadable,
}

fn tracks_for(cli: &FfmpegCli, path: &Path, stamp: Stamp) -> Vec<u32> {
    if let Stamp::Known(size, mtime) = stamp
        && let Ok(memo) = MEMO.lock()
        && let Some((s, m, tracks)) = memo.get(path)
        && (*s, *m) == (size, mtime)
    {
        return tracks.clone();
    }
    let (tracks, is_final) = scan(cli, path);
    if let Stamp::Known(size, mtime) = stamp
        && is_final
        && let Ok(mut memo) = MEMO.lock()
    {
        memo.insert(path.to_path_buf(), (size, mtime, tracks.clone()));
    }
    tracks
}

/// The tracks and whether the verdict may be remembered.
fn scan(cli: &FfmpegCli, path: &Path) -> (Vec<u32>, bool) {
    let mut cli = cli.clone();
    cli.timeout = STEP_TIMEOUT;
    let count = match probe_count(&cli, path) {
        Ok(n) => n,
        Err(error) => {
            tracing::warn!(file = %path.display(), %error, "audio tracks cannot be listed");
            return (Vec::new(), false);
        }
    };
    let mut ok = Vec::new();
    let mut is_final = true;
    for i in 0..count {
        match trial_decode(&cli, path, i) {
            Ok(()) => ok.push(i),
            Err(error) => {
                tracing::warn!(
                    file = %path.display(),
                    track = i,
                    %error,
                    "audio track cannot be played"
                );
                is_final &= !is_transient(&error);
            }
        }
    }
    (ok, is_final)
}

/// A timeout or a spawn failure says nothing about the file.
fn is_transient(error: &MediaError) -> bool {
    match error {
        MediaError::ToolFailed { detail, .. } => detail.starts_with("timed out"),
        _ => true,
    }
}

fn probe_count(cli: &FfmpegCli, path: &Path) -> Result<u32, MediaError> {
    let p = path.to_string_lossy();
    let out = cli.run(
        &cli.location().ffprobe,
        &[
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "json",
            "-i",
            &p,
        ],
        path,
    )?;
    let json: serde_json::Value =
        serde_json::from_slice(&out).map_err(|e| MediaError::corrupt("ffprobe json", e))?;
    let n = json
        .get("streams")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    Ok(u32::try_from(n).unwrap_or(0))
}

fn trial_decode(cli: &FfmpegCli, path: &Path, track: u32) -> Result<(), MediaError> {
    let p = path.to_string_lossy();
    let map = format!("0:a:{track}");
    cli.run(
        &cli.location().ffmpeg,
        &[
            "-v", "error", "-nostdin", "-i", &p, "-map", &map, "-t", "0.2", "-f", "null", "-",
        ],
        path,
    )?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::print_stderr)]
mod tests {
    use super::*;
    use crate::test_support::fixture;

    fn cli() -> Option<FfmpegCli> {
        let c = FfmpegCli::discover();
        if c.is_none() {
            eprintln!("ffmpeg not installed; skipping");
        }
        c
    }

    #[test]
    fn two_track_fixture_lists_both() {
        let Some(cli) = cli() else { return };
        let got = decodable_audio_tracks(&cli, &fixture("video_two_audio_tracks.mov"));
        assert_eq!(got, vec![0, 1]);
    }

    #[test]
    fn single_track_file_lists_one() {
        let Some(cli) = cli() else { return };
        assert_eq!(
            decodable_audio_tracks(&cli, &fixture("video_sdr_h264.mp4")),
            vec![0]
        );
    }

    /// OneDrive and iCloud files on Windows can fail `fs::metadata` while
    /// ffmpeg reads them fine: scan anyway, remember nothing.
    #[test]
    fn a_file_without_readable_metadata_is_still_scanned() {
        let Some(cli) = cli() else { return };
        // A copy only this test uses: other tests may remember the fixture.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.m4a");
        std::fs::copy(fixture("audio_stereo.m4a"), &path).unwrap();
        assert_eq!(tracks_for(&cli, &path, Stamp::Unreadable), vec![0]);
        let memo = MEMO.lock().unwrap();
        assert!(
            !memo.contains_key(&path),
            "nothing to check it against later"
        );
    }

    #[test]
    fn silent_video_and_photo_list_none() {
        let Some(cli) = cli() else { return };
        assert!(decodable_audio_tracks(&cli, &fixture("video_hlg_hevc.mp4")).is_empty());
        assert!(decodable_audio_tracks(&cli, &fixture("photo_landscape.jpg")).is_empty());
    }

    #[cfg(unix)]
    fn fake(dir: &Path, body: &str) -> FfmpegCli {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("ffmpeg");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        FfmpegCli::new(crate::FfmpegLocation {
            ffmpeg: script.clone(),
            ffprobe: script,
        })
    }

    /// Probe lists two audio streams; decoding track 1 fails; every call is logged.
    #[cfg(unix)]
    fn two_track_script(dir: &Path) -> String {
        let log = dir.join("calls.log");
        format!(
            r#"echo "$@" >> {log}
case "$*" in
  *show_entries*) echo '{{"streams":[{{"index":1}},{{"index":2}}]}}'; exit 0;;
  *0:a:1*) echo "Decoder (codec ac-3) not found" >&2; exit 1;;
  *) exit 0;;
esac"#,
            log = log.display()
        )
    }

    #[test]
    #[cfg(unix)]
    fn an_undecodable_track_is_skipped_and_the_result_memoised() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("clip.mov");
        std::fs::write(&media, b"x").unwrap();
        let cli = fake(dir.path(), &two_track_script(dir.path()));

        assert_eq!(decodable_audio_tracks(&cli, &media), vec![0]);
        let calls = std::fs::read_to_string(dir.path().join("calls.log"))
            .unwrap()
            .lines()
            .count();
        assert_eq!(calls, 3, "one probe, two trial decodes");

        assert_eq!(decodable_audio_tracks(&cli, &media), vec![0]);
        let again = std::fs::read_to_string(dir.path().join("calls.log"))
            .unwrap()
            .lines()
            .count();
        assert_eq!(again, 3, "second call comes from the memo");
    }

    #[test]
    #[cfg(unix)]
    fn a_failed_probe_gives_no_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("broken.mov");
        std::fs::write(&media, b"x").unwrap();
        let cli = fake(dir.path(), "echo boom >&2; exit 1");
        assert!(decodable_audio_tracks(&cli, &media).is_empty());
    }

    #[cfg(unix)]
    fn calls(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("calls.log")).map_or(0, |s| s.lines().count())
    }

    #[test]
    #[cfg(unix)]
    fn a_hung_tool_gives_no_tracks_quickly_and_is_not_memoised() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("clip.mov");
        std::fs::write(&media, b"x").unwrap();
        let cli = fake(dir.path(), "echo . >> calls.log; exec sleep 10");
        let started = std::time::Instant::now();
        assert!(decodable_audio_tracks(&cli, &media).is_empty());
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    #[test]
    #[cfg(unix)]
    fn a_failed_probe_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("clip.mov");
        std::fs::write(&media, b"x").unwrap();
        let flag = dir.path().join("up");
        let script = format!(
            r#"case "$*" in
  *show_entries*) if [ -f {flag} ]; then echo '{{"streams":[{{"index":1}}]}}'; exit 0; else echo boom >&2; exit 1; fi;;
  *) exit 0;;
esac"#,
            flag = flag.display()
        );
        let cli = fake(dir.path(), &script);
        assert!(decodable_audio_tracks(&cli, &media).is_empty());
        std::fs::write(&flag, b"").unwrap();
        assert_eq!(decodable_audio_tracks(&cli, &media), vec![0]);
    }

    #[test]
    #[cfg(unix)]
    fn a_single_undecodable_track_is_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("clip.mov");
        std::fs::write(&media, b"x").unwrap();
        let script = r#"case "$*" in
  *show_entries*) echo '{"streams":[{"index":1}]}'; exit 0;;
  *) echo "Decoder not found" >&2; exit 1;;
esac"#;
        let cli = fake(dir.path(), script);
        assert!(decodable_audio_tracks(&cli, &media).is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn a_missing_file_spawns_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let cli = fake(dir.path(), &two_track_script(dir.path()));
        assert!(decodable_audio_tracks(&cli, &dir.path().join("gone.mov")).is_empty());
        assert_eq!(calls(dir.path()), 0);
    }

    #[test]
    #[cfg(unix)]
    fn a_changed_file_is_scanned_again() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("clip.mov");
        std::fs::write(&media, b"x").unwrap();
        let cli = fake(dir.path(), &two_track_script(dir.path()));
        assert_eq!(decodable_audio_tracks(&cli, &media), vec![0]);
        assert_eq!(calls(dir.path()), 3);
        std::fs::write(&media, b"longer content").unwrap();
        assert_eq!(decodable_audio_tracks(&cli, &media), vec![0]);
        assert_eq!(calls(dir.path()), 6);
    }
}
