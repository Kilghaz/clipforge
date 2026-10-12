//! Online services (ADR-0019).
//!
//! Today: music generation with ElevenLabs Music and the user's own API key.
//! Blocking HTTP on job threads (no async runtime); every request goes
//! through the [`elevenlabs::Transport`] seam so tests stay offline.

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod elevenlabs;
pub mod generate;
pub mod split;

pub use elevenlabs::{Client, HttpTransport, Model, MusicError, MusicRequest, Transport};
pub use generate::{GenerateError, GenerateRequest, file_name, generate, remove_files};
pub use split::{MAX_TRACK_MS, MIN_TRACK_MS, track_lengths};
