//! The music generation job: compose the tracks for a show one after the
//! other and write them to disk.
//!
//! Run it inside a [`clipforge_jobs::Scheduler`] job. Each track's request
//! runs on its own short-lived helper thread, because composing blocks for
//! minutes before the first byte: the job waits for the helper and checks
//! the [`CancellationToken`] several times a second, so a cancel (or quitting
//! the app) returns at once and never holds a scheduler worker. An abandoned
//! helper finishes on its own and deletes what it wrote; its result is never
//! handed out. [`Progress`] is reported in thousandths of the whole run (per
//! track, and within a track while its audio arrives). Files are removed
//! again on cancel or error, so a failed run leaves nothing behind.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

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
/// How often the job looks at the cancellation token while a helper works.
const CANCEL_POLL: Duration = Duration::from_millis(100);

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
    /// No API key is stored (found out on the job thread, where the key is
    /// read; the keychain must not be touched on the UI thread).
    #[error("no API key")]
    NoKey,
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
            let path = out_dir.join(file_name(&request.prompt, &run[..8], i, lengths.len()));
            let helper = Helper::start(client.clone(), api_key, track, path.clone(), token)?;
            helper.wait(token, &mut |bytes, size| {
                if let Some(size) = size.filter(|s| *s > 0) {
                    progress(Progress::of(
                        base + bytes.min(size) * UNITS / size,
                        total,
                        "",
                    ));
                }
            })?;
            written.push(path);
        }
        check(token)?;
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

enum Msg {
    /// Bytes saved so far and the announced size.
    Bytes(u64, Option<u64>),
    Done(Result<(), GenerateError>),
}

/// One track composed and saved on a detached thread.
struct Helper {
    events: Receiver<Msg>,
    /// Set by the job when it stops waiting; read by the helper under the
    /// same lock before it reports, so exactly one side owns the file.
    abandoned: Arc<Mutex<bool>>,
    path: PathBuf,
}

impl Helper {
    fn start(
        client: Client,
        api_key: &str,
        track: MusicRequest,
        path: PathBuf,
        token: &CancellationToken,
    ) -> Result<Helper, GenerateError> {
        let (tx, events) = crossbeam_channel::unbounded();
        let abandoned = Arc::new(Mutex::new(false));
        let key = api_key.to_owned();
        let token = token.clone();
        let flag = Arc::clone(&abandoned);
        let file = path.clone();
        std::thread::Builder::new()
            .name("clipforge-compose".into())
            .spawn(move || compose_and_save(&client, &key, &track, &file, &token, &tx, &flag))
            .map_err(|e| GenerateError::Write(e.to_string()))?;
        Ok(Helper {
            events,
            abandoned,
            path,
        })
    }

    /// Waits for the helper; on cancel returns at once and leaves the file
    /// to the helper (or deletes one it already reported).
    fn wait(
        self,
        token: &CancellationToken,
        on_bytes: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<(), GenerateError> {
        loop {
            if token.is_cancelled() {
                self.abandon();
                return Err(GenerateError::Cancelled);
            }
            match self.events.recv_timeout(CANCEL_POLL) {
                Ok(Msg::Bytes(bytes, size)) => on_bytes(bytes, size),
                Ok(Msg::Done(result)) => return result,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    remove_files(std::slice::from_ref(&self.path));
                    return Err(MusicError::Service {
                        status: 0,
                        message: "compose helper ended".into(),
                    }
                    .into());
                }
            }
        }
    }

    fn abandon(&self) {
        let mut abandoned = self
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *abandoned = true;
        // A result reported before we let go: its file is ours to delete.
        for msg in self.events.try_iter() {
            if let Msg::Done(Ok(())) = msg {
                remove_files(std::slice::from_ref(&self.path));
            }
        }
    }
}

fn compose_and_save(
    client: &Client,
    key: &str,
    track: &MusicRequest,
    path: &Path,
    token: &CancellationToken,
    tx: &Sender<Msg>,
    abandoned: &Mutex<bool>,
) {
    let result = client
        .compose(key, track)
        .map_err(GenerateError::from)
        .and_then(|response| {
            check(token)?;
            let size = response.content_length;
            save(response.body, path, token, &mut |bytes| {
                let _ = tx.send(Msg::Bytes(bytes, size));
            })
        });
    let abandoned = abandoned.lock().unwrap_or_else(PoisonError::into_inner);
    if result.is_err() || *abandoned {
        remove_files(&[path.to_path_buf()]);
    }
    if !*abandoned {
        let _ = tx.send(Msg::Done(result));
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

    /// Waits up to 3 s for an abandoned helper to clean up.
    fn eventually_empty(dir: &Path) -> bool {
        for _ in 0..300 {
            if files_in(dir) == 0 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    /// Blocks every POST until the test releases it, like a track that
    /// takes minutes to compose.
    #[derive(Debug)]
    struct Blocking {
        release: Mutex<Option<crossbeam_channel::Receiver<()>>>,
    }

    impl Transport for Blocking {
        fn post(&self, _: &str, _: &str, _: Vec<u8>) -> Result<Response, String> {
            let rx = self.release.lock().unwrap().take().unwrap();
            let _ = rx.recv();
            Ok(Response {
                status: 200,
                content_length: Some(5),
                body: Box::new(Cursor::new(b"audio".to_vec())),
            })
        }
    }

    #[test]
    fn cancel_returns_at_once_while_a_track_is_still_composing() {
        let dir = tempfile::tempdir().unwrap();
        let (release, gate) = crossbeam_channel::bounded(1);
        let client = Client::new(Arc::new(Blocking {
            release: Mutex::new(Some(gate)),
        }));
        let token = CancellationToken::new();
        let canceller = token.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            canceller.cancel();
        });
        let started = std::time::Instant::now();
        let err = generate(
            &client,
            "k",
            &request(60_000),
            dir.path(),
            &token,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err, GenerateError::Cancelled);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        // The helper finishes later and must not leave its track behind.
        release.send(()).unwrap();
        assert!(eventually_empty(dir.path()));
    }

    /// A body that cancels the run after its first chunk.
    struct CancelAfterFirstChunk {
        token: CancellationToken,
        sent: bool,
    }

    impl Read for CancelAfterFirstChunk {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.sent {
                self.token.cancel();
                std::thread::sleep(std::time::Duration::from_millis(20));
                buf[0] = 1;
                return Ok(1);
            }
            self.sent = true;
            buf[..4].copy_from_slice(b"ID3x");
            Ok(4)
        }
    }

    #[derive(Debug)]
    struct Chunked(CancellationToken);

    impl Transport for Chunked {
        fn post(&self, _: &str, _: &str, _: Vec<u8>) -> Result<Response, String> {
            Ok(Response {
                status: 200,
                content_length: None,
                body: Box::new(CancelAfterFirstChunk {
                    token: self.0.clone(),
                    sent: false,
                }),
            })
        }
    }

    #[test]
    fn cancel_while_saving_leaves_no_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let token = CancellationToken::new();
        let client = Client::new(Arc::new(Chunked(token.clone())));
        let err = generate(
            &client,
            "k",
            &request(60_000),
            dir.path(),
            &token,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err, GenerateError::Cancelled);
        assert!(eventually_empty(dir.path()));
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
