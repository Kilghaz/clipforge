//! ClipForge domain core.
//!
//! This crate holds the project model, the command/undo machinery and all
//! timeline maths. It must never depend on IO, threads, the OS or the UI.
//! Everything here is a pure function of its inputs so it can be tested
//! without any fixtures.

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod collage;
pub mod command;
pub mod crop;
pub mod focus;
pub mod history;
pub mod ids;
pub mod music;
pub mod persist;
pub mod project;
pub mod settings;
pub mod shuffle;
pub mod text;
pub mod text_preset;
pub mod time;
pub mod timeline;
pub mod transform;

pub use collage::{CellFraming, Collage, CollageLayout, CollageSpacing};
pub use command::{Command, CommandError, CommandLabel};
pub use crop::CropArea;
pub use focus::Focus;
pub use history::History;
pub use ids::MediaId;
pub use music::{Music, Song, SongId};
pub use project::{
    Clip, ClipId, ClipSource, Fit, MediaRef, Motion, Project, ProjectSettings, Quarter, RefKind,
    Transition, TransitionKind,
};
pub use settings::{Aspect, Resolution};
pub use text::{
    BUNDLED_FONTS, DEFAULT_FONT, TextAlign, TextAnchor, TextAnimation, TextId, TextItem,
    TextMotion, TextStyle, compact_lanes,
};
pub use time::{FrameRate, Ticks};
pub use transform::{Crop, Transform};

/// Version of the project file format written by this build.
pub const PROJECT_FORMAT_VERSION: u32 = 1;
