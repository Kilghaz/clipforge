//! A streaming ffmpeg child with a watchdog (M8). Reads that wait longer
//! than the limit kill the process, so a hung decoder turns into an error
//! instead of a frozen preview or export; the process is killed on drop.

use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::{MediaError, Result};
use crate::ffmpeg_cli::FfmpegCli;

/// Time allowed for the first bytes: opening, seeking, a cloud file being
/// fetched by the OS, a slow disk waking up.
pub(crate) const FIRST_DATA_LIMIT: Duration = Duration::from_secs(60);
/// Time allowed between later reads (one frame of 4K HEVC decodes in well
/// under a second even in software).
pub(crate) const NEXT_DATA_LIMIT: Duration = Duration::from_secs(15);
const CHECK_EVERY: Duration = Duration::from_millis(100);
/// How long a process may linger after closing its output.
const EXIT_WAIT: Duration = Duration::from_secs(5);

struct Watch {
    epoch: Instant,
    /// Milliseconds since `epoch` + 1 when the pending read started; 0 idle.
    waiting_since: AtomicU64,
    first_limit_ms: AtomicU64,
    next_limit_ms: AtomicU64,
    delivered: AtomicBool,
    stalled: AtomicBool,
    stop: AtomicBool,
}

impl Watch {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn limit_ms(&self) -> u64 {
        if self.delivered.load(Ordering::Relaxed) {
            self.next_limit_ms.load(Ordering::Relaxed)
        } else {
            self.first_limit_ms.load(Ordering::Relaxed)
        }
    }
}

pub(crate) struct Process {
    child: Arc<Mutex<Child>>,
    out: BufReader<ChildStdout>,
    watch: Arc<Watch>,
    /// Last bytes ffmpeg wrote to stderr (only when captured).
    stderr: Arc<Mutex<Vec<u8>>>,
}

/// How much of ffmpeg's stderr is kept.
const STDERR_KEEP: usize = 4096;

impl Process {
    /// Starts ffmpeg with `args` and a watchdog on its output.
    pub(crate) fn spawn(
        cli: &FfmpegCli,
        args: &[String],
        path: &Path,
        buffer: usize,
    ) -> Result<Process> {
        Self::spawn_with(cli, args, path, buffer, false)
    }

    /// Like [`Process::spawn`]; with `capture_stderr` the last 4 KB of
    /// stderr are kept for [`Process::stderr_tail`].
    pub(crate) fn spawn_with(
        cli: &FfmpegCli,
        args: &[String],
        path: &Path,
        buffer: usize,
        capture_stderr: bool,
    ) -> Result<Process> {
        let mut child = crate::stream::spawn(cli, args, path, capture_stderr)?;
        let stderr_buf = Arc::new(Mutex::new(Vec::new()));
        if let Some(mut err) = child.stderr.take() {
            let sink = Arc::clone(&stderr_buf);
            let _ = std::thread::Builder::new()
                .name("ffmpeg-stderr".into())
                .spawn(move || {
                    let mut chunk = [0u8; 1024];
                    while let Ok(n) = err.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        if let Ok(mut b) = sink.lock() {
                            b.extend_from_slice(&chunk[..n]);
                            if b.len() > STDERR_KEEP {
                                let cut = b.len() - STDERR_KEEP;
                                b.drain(..cut);
                            }
                        }
                    }
                });
        }
        let stdout = child.stdout.take().ok_or_else(|| MediaError::ToolFailed {
            tool: "ffmpeg".into(),
            detail: "no stdout".into(),
        })?;
        let child = Arc::new(Mutex::new(child));
        let watch = Arc::new(Watch {
            epoch: Instant::now(),
            waiting_since: AtomicU64::new(0),
            first_limit_ms: AtomicU64::new(ms(FIRST_DATA_LIMIT)),
            next_limit_ms: AtomicU64::new(ms(NEXT_DATA_LIMIT)),
            delivered: AtomicBool::new(false),
            stalled: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let (dog_child, dog_watch) = (Arc::clone(&child), Arc::clone(&watch));
        if let Err(e) = std::thread::Builder::new()
            .name("ffmpeg-watchdog".into())
            .spawn(move || watchdog(&dog_child, &dog_watch))
        {
            tracing::warn!(error = %e, "no watchdog for this ffmpeg process");
        }
        Ok(Process {
            child,
            out: BufReader::with_capacity(buffer, stdout),
            watch,
            stderr: stderr_buf,
        })
    }

    /// The captured stderr, trimmed (empty when not captured).
    pub(crate) fn stderr_tail(&self) -> String {
        self.stderr.lock().map_or_else(
            |_| String::new(),
            |b| String::from_utf8_lossy(&b).trim().to_string(),
        )
    }

    /// Replaces the limits (tests use short ones).
    pub(crate) fn set_limits(&self, first: Duration, next: Duration) {
        self.watch
            .first_limit_ms
            .store(ms(first), Ordering::Relaxed);
        self.watch.next_limit_ms.store(ms(next), Ordering::Relaxed);
    }

    pub(crate) fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        self.begin();
        let r = self.out.read_exact(buf);
        self.end(r.is_ok());
        r
    }

    pub(crate) fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.begin();
        let r = self.out.read(buf);
        self.end(matches!(r, Ok(n) if n > 0));
        r
    }

    fn begin(&self) {
        let now = self.watch.now_ms().saturating_add(1);
        self.watch.waiting_since.store(now, Ordering::Relaxed);
    }

    fn end(&self, got_data: bool) {
        self.watch.waiting_since.store(0, Ordering::Relaxed);
        if got_data {
            self.watch.delivered.store(true, Ordering::Relaxed);
        }
    }

    /// The watchdog killed the process because a read waited too long.
    pub(crate) fn stalled(&self) -> bool {
        self.watch.stalled.load(Ordering::Relaxed)
    }

    /// The limit that applied, in whole seconds (for the error message).
    pub(crate) fn limit_seconds(&self) -> u64 {
        self.watch.limit_ms() / 1000
    }

    /// Waits (up to a few seconds) for the process to end after its output
    /// closed; a process that lingers is killed and reports `None`.
    pub(crate) fn exit_status(&self) -> Option<ExitStatus> {
        let started = Instant::now();
        loop {
            let mut child = self.child.lock().ok()?;
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) if started.elapsed() < EXIT_WAIT => {}
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
            drop(child);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The error for a read that failed: stalled, crashed, or plain I/O.
    pub(crate) fn failure(&self, e: &std::io::Error) -> MediaError {
        if self.stalled() {
            MediaError::ToolStalled {
                tool: "ffmpeg".into(),
                seconds: self.limit_seconds(),
            }
        } else {
            MediaError::ToolFailed {
                tool: "ffmpeg".into(),
                detail: e.to_string(),
            }
        }
    }

    /// At end of output: `Ok(())` if ffmpeg finished normally, the error if
    /// it stalled or exited with a failure (a crash mid-stream must not look
    /// like the end of the video).
    pub(crate) fn finish(&self) -> Result<()> {
        if self.stalled() {
            return Err(MediaError::ToolStalled {
                tool: "ffmpeg".into(),
                seconds: self.limit_seconds(),
            });
        }
        match self.exit_status() {
            Some(status) if !status.success() => Err(MediaError::ToolFailed {
                tool: "ffmpeg".into(),
                detail: format!("stopped with {status}"),
            }),
            _ => Ok(()),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.watch.stop.store(true, Ordering::Relaxed);
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn watchdog(child: &Mutex<Child>, watch: &Watch) {
    loop {
        std::thread::sleep(CHECK_EVERY);
        if watch.stop.load(Ordering::Relaxed) {
            return;
        }
        let since = watch.waiting_since.load(Ordering::Relaxed);
        if since == 0 {
            continue;
        }
        let waited = watch.now_ms().saturating_sub(since - 1);
        if waited > watch.limit_ms() {
            watch.stalled.store(true, Ordering::Relaxed);
            if let Ok(mut c) = child.lock() {
                tracing::warn!(waited_ms = waited, "ffmpeg stopped responding; killing it");
                let _ = c.kill();
            }
            return;
        }
    }
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}
