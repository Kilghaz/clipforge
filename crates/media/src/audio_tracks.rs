//! Which audio tracks of a file ffmpeg can actually decode.
//!
//! A `.mov` may carry several audio tracks, some of them in a codec the
//! bundled ffmpeg cannot play. Playback and export mix only the tracks
//! listed here (ticket #31).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use crate::FfmpegCli;

type Key = (PathBuf, u64, Option<SystemTime>);

static MEMO: LazyLock<Mutex<HashMap<Key, Vec<u32>>>> = LazyLock::new(Mutex::default);

/// Indexes (`0:a:<i>`) of the audio tracks of `path` that ffmpeg can decode, in file order.
/// One ffprobe call lists the audio streams; with more than one, each is trial-decoded
/// (`-map 0:a:<i> -t 0.2 -f null -`, stderr captured). Undecodable tracks are skipped with
/// a warning. The result is memoised per (path, file size, mtime) for the process lifetime.
/// A file without audio or a failed probe returns an empty Vec (warned once).
#[must_use]
pub fn decodable_audio_tracks(cli: &FfmpegCli, path: &Path) -> Vec<u32> {
    let key = std::fs::metadata(path)
        .ok()
        .map(|m| (path.to_path_buf(), m.len(), m.modified().ok()));
    if let Some(key) = &key
        && let Ok(memo) = MEMO.lock()
        && let Some(hit) = memo.get(key)
    {
        return hit.clone();
    }
    let tracks = scan(cli, path);
    if let Some(key) = key
        && let Ok(mut memo) = MEMO.lock()
    {
        memo.insert(key, tracks.clone());
    }
    tracks
}

fn scan(cli: &FfmpegCli, path: &Path) -> Vec<u32> {
    let count = match probe_count(cli, path) {
        Ok(n) => n,
        Err(error) => {
            tracing::warn!(file = %path.display(), %error, "audio tracks cannot be listed");
            return Vec::new();
        }
    };
    if count <= 1 {
        return (0..count).collect();
    }
    let mut ok = Vec::new();
    for i in 0..count {
        match trial_decode(cli, path, i) {
            Ok(()) => ok.push(i),
            Err(error) => {
                tracing::warn!(
                    file = %path.display(),
                    track = i,
                    error = %error,
                    "audio track cannot be played"
                );
            }
        }
    }
    ok
}

fn probe_count(cli: &FfmpegCli, path: &Path) -> Result<u32, String> {
    let out = quiet(&cli.location().ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "json",
            "-i",
        ])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(tail(&out.stderr));
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let n = json
        .get("streams")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    u32::try_from(n).map_err(|e| e.to_string())
}

fn trial_decode(cli: &FfmpegCli, path: &Path, track: u32) -> Result<(), String> {
    let out = quiet(&cli.location().ffmpeg)
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-map",
            &format!("0:a:{track}"),
            "-t",
            "0.2",
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(tail(&out.stderr))
    }
}

fn quiet(program: &Path) -> std::process::Command {
    let mut cmd = crate::quiet_command(program);
    cmd.stdin(Stdio::null());
    cmd
}

fn tail(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("no output")
        .to_owned()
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
}
