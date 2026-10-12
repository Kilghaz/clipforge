//! The music generation job: compose the tracks for a show one after the
//! other and write them to disk.
//!
//! Run it inside a [`clipforge_jobs::Scheduler`] job: it observes the
//! [`CancellationToken`] between tracks and while reading each response, and
//! reports [`Progress`] in thousandths of the whole run (per track, and
//! within a track while its audio arrives). Files are removed again on
//! cancel or error, so a failed run leaves nothing behind.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use clipforge_jobs::{CancellationToken, Progress};

use crate::elevenlabs::{Client, FILE_EXTENSION, Model, MusicError, MusicRequest};
use crate::split::track_lengths;

/// Folder below the app's data directory for generated tracks.
pub const FOLDER: &str = "generated-music";

/// Largest audio body we accept per track (a 5-minute MP3 at 192 kbit/s is
/// about 7 MB).
const MAX_TRACK_BYTES: u64 = 100 * 1024 * 1024;
/// Progress units per track.
const UNITS: u64 = 1000;

/// What to generate for a show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerateRequest {
    pub prompt: String,
    pub model: Model,
    pub instrumental: bool,
    /// Length of the slideshow in milliseconds.
    pub show_ms: u64,
}

/// Why a generation run ended without tracks.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GenerateError {
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Music(#[from] MusicError),
    /// The audio could not be written (disk full, no permission).
    #[error("could not save the track: {0}")]
    Write(String),
    /// The show is empty, so there is nothing to generate.
    #[error("nothing to generate")]
    Empty,
}

/// Composes all tracks for `request` into `out_dir` and returns their paths
/// in playback order.
pub fn generate(
    client: &Client,
    api_key: &str,
    request: &GenerateRequest,
    out_dir: &Path,
    token: &CancellationToken,
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<PathBuf>, GenerateError> {
    let lengths = track_lengths(request.show_ms);
    if lengths.is_empty() {
        return Err(GenerateError::Empty);
    }
    std::fs::create_dir_all(out_dir).map_err(|e| GenerateError::Write(e.to_string()))?;
    let total = lengths.len() as u64 * UNITS;
    let run = uuid::Uuid::new_v4().simple().to_string();
    let mut written = Vec::new();
    let result = (|| {
        for (i, &length_ms) in lengths.iter().enumerate() {
            let base = i as u64 * UNITS;
            progress(Progress::of(base, total, ""));
            check(token)?;
            let track = MusicRequest {
                prompt: request.prompt.clone(),
                length_ms,
                model: request.model,
                instrumental: request.instrumental,
            };
            let response = client.compose(api_key, &track)?;
            check(token)?;
            let path = out_dir.join(file_name(&request.prompt, &run[..8], i, lengths.len()));
            written.push(path.clone());
            let size = response.content_length;
            save(response.body, &path, token, &mut |bytes| {
                if let Some(size) = size.filter(|s| *s > 0) {
                    progress(Progress::of(
                        base + bytes.min(size) * UNITS / size,
                        total,
                        "",
                    ));
                }
            })?;
        }
        progress(Progress::of(total, total, ""));
        Ok(())
    })();
    match result {
        Ok(()) => Ok(written),
        Err(e) => {
            remove_files(&written);
            Err(e)
        }
    }
}

/// File name of track `index` of `count`: the start of the description
/// (letters, digits and spaces only, so it is valid everywhere), a short run
/// id that keeps names unique, and the track number when there are several.
/// The library and the Music inspector show this name.
#[must_use]
pub fn file_name(prompt: &str, run: &str, index: usize, count: usize) -> String {
    let words: String = prompt
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let mut stem = String::new();
    for word in words.split_whitespace() {
        if stem.chars().count() + word.chars().count() > 40 {
            break;
        }
        if !stem.is_empty() {
            stem.push(' ');
        }
        stem.push_str(word);
    }
    if stem.is_empty() {
        stem.push_str("music");
    }
    if count > 1 {
        format!("{stem} {run} {}.{FILE_EXTENSION}", index + 1)
    } else {
        format!("{stem} {run}.{FILE_EXTENSION}")
    }
}

/// Deletes generated files (Discard, or cleanup after a failed run).
pub fn remove_files(paths: &[PathBuf]) {
    for path in paths {
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("could not remove {}: {e}", path.display());
        }
    }
}

fn check(token: &CancellationToken) -> Result<(), GenerateError> {
    token.check().map_err(|_| GenerateError::Cancelled)
}

fn save(
    mut body: Box<dyn Read + Send>,
    path: &Path,
    token: &CancellationToken,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<(), GenerateError> {
    let mut file = File::create(path).map_err(|e| GenerateError::Write(e.to_string()))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        check(token)?;
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(MusicError::Network(e.to_string()).into()),
        };
        total += n as u64;
        if total > MAX_TRACK_BYTES {
            return Err(MusicError::Service {
                status: 200,
                message: "response too large".into(),
            }
            .into());
        }
        file.write_all(&buf[..n])
            .map_err(|e| GenerateError::Write(e.to_string()))?;
        on_bytes(total);
    }
    if total == 0 {
        return Err(MusicError::Service {
            status: 200,
            message: "empty response".into(),
        }
        .into());
    }
    file.flush()
        .map_err(|e| GenerateError::Write(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elevenlabs::{Response, Transport};
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

    /// Answers each POST with the next scripted response and records the
    /// requested lengths.
    #[derive(Debug, Default)]
    struct Script {
        answers: Mutex<Vec<(u16, Vec<u8>)>>,
        lengths: Mutex<Vec<u64>>,
        cancel_after: Mutex<Option<(usize, CancellationToken)>>,
    }

    impl Transport for Script {
        fn post(&self, _: &str, _: &str, body: Vec<u8>) -> Result<Response, String> {
            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let mut lengths = self.lengths.lock().unwrap();
            lengths.push(json["music_length_ms"].as_u64().unwrap());
            if let Some((n, token)) = &*self.cancel_after.lock().unwrap()
                && lengths.len() == *n
            {
                token.cancel();
            }
            let (status, body) = self.answers.lock().unwrap().remove(0);
            Ok(Response {
                status,
                content_length: Some(body.len() as u64),
                body: Box::new(Cursor::new(body)),
            })
        }
    }

    fn script(answers: Vec<(u16, &[u8])>) -> Arc<Script> {
        Arc::new(Script {
            answers: Mutex::new(answers.into_iter().map(|(s, b)| (s, b.to_vec())).collect()),
            ..Script::default()
        })
    }

    fn request(show_ms: u64) -> GenerateRequest {
        GenerateRequest {
            prompt: "warm acoustic guitar".into(),
            model: Model::V2_5,
            instrumental: true,
            show_ms,
        }
    }

    fn files_in(dir: &Path) -> usize {
        std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
    }

    #[test]
    fn long_show_writes_consecutive_tracks_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join(FOLDER);
        let s = script(vec![(200, b"one"), (200, b"two"), (200, b"three")]);
        let mut seen = Vec::new();
        let paths = generate(
            &Client::new(s.clone()),
            "k",
            &request(12 * 60_000),
            &out,
            &CancellationToken::new(),
            &mut |p| seen.push(p),
        )
        .unwrap();
        assert_eq!(*s.lengths.lock().unwrap(), vec![240_000; 3]);
        let contents: Vec<_> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert_eq!(
            contents,
            vec![b"one".to_vec(), b"two".to_vec(), b"three".to_vec()]
        );
        assert!(paths.iter().all(|p| p.extension().unwrap() == "mp3"));
        // Progress rises monotonically to complete.
        assert!(seen.windows(2).all(|w| w[0].done <= w[1].done));
        assert_eq!(seen.last().unwrap().fraction(), Some(1.0));
    }

    #[test]
    fn error_on_a_later_track_removes_the_earlier_files() {
        let dir = tempfile::tempdir().unwrap();
        let s = script(vec![
            (200, b"one"),
            (402, br#"{"detail":{"status":"quota_exceeded"}}"#),
        ]);
        let err = generate(
            &Client::new(s),
            "k",
            &request(9 * 60_000),
            dir.path(),
            &CancellationToken::new(),
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err, GenerateError::Music(MusicError::Quota));
        assert_eq!(files_in(dir.path()), 0);
    }

    #[test]
    fn cancel_between_tracks_stops_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let token = CancellationToken::new();
        let s = script(vec![(200, b"one"), (200, b"two")]);
        *s.cancel_after.lock().unwrap() = Some((1, token.clone()));
        let err = generate(
            &Client::new(s.clone()),
            "k",
            &request(9 * 60_000),
            dir.path(),
            &token,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err, GenerateError::Cancelled);
        assert_eq!(s.lengths.lock().unwrap().len(), 1);
        assert_eq!(files_in(dir.path()), 0);
    }

    #[test]
    fn empty_body_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = generate(
            &Client::new(script(vec![(200, b"")])),
            "k",
            &request(60_000),
            dir.path(),
            &CancellationToken::new(),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(
            err,
            GenerateError::Music(MusicError::Service { .. })
        ));
        assert_eq!(files_in(dir.path()), 0);
    }

    #[test]
    fn empty_show_sends_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = script(vec![]);
        let err = generate(
            &Client::new(s.clone()),
            "k",
            &request(0),
            dir.path(),
            &CancellationToken::new(),
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err, GenerateError::Empty);
        assert!(s.lengths.lock().unwrap().is_empty());
    }

    #[test]
    fn file_names_come_from_the_description() {
        assert_eq!(
            file_name("Calm piano, slow / warm!", "ab12cd34", 0, 1),
            "Calm piano slow warm ab12cd34.mp3"
        );
        assert_eq!(
            file_name("Calm piano", "ab12cd34", 1, 3),
            "Calm piano ab12cd34 2.mp3"
        );
        assert_eq!(file_name("../..", "ab12cd34", 0, 1), "music ab12cd34.mp3");
        let long = file_name(&"word ".repeat(30), "ab12cd34", 0, 1);
        assert!(long.chars().count() <= 40 + " ab12cd34.mp3".len());
    }

    #[test]
    fn remove_files_ignores_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.mp3");
        std::fs::write(&p, b"x").unwrap();
        remove_files(&[p.clone(), dir.path().join("missing.mp3")]);
        assert!(!p.exists());
    }
}
