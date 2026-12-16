//! Rows of the catalogue as Rust values.

use std::path::PathBuf;

use clipforge_core::MediaId;
use clipforge_media::{MediaInfo, MediaKind, Rotation};
use serde::{Deserialize, Serialize};

use crate::fingerprint::Fingerprint;

/// Whether the file's bytes are available locally.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudState {
    /// Bytes are on disk.
    Local,
    /// A cloud placeholder; reading it would trigger a download.
    Placeholder,
    /// Not checked yet.
    #[default]
    Unknown,
}

impl CloudState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            CloudState::Local => "local",
            CloudState::Placeholder => "placeholder",
            CloudState::Unknown => "unknown",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "local" => CloudState::Local,
            "placeholder" => CloudState::Placeholder,
            "unknown" => CloudState::Unknown,
            _ => return None,
        })
    }
}

/// Progress of metadata extraction for an item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeState {
    #[default]
    Pending,
    Done,
    Failed(String),
}

/// Thumbnail sizes kept in the cache. The value is the longest edge in pixels.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ThumbLevel {
    /// Grid cell.
    Small,
    /// Inspector and large grid cells.
    Medium,
    /// Preview-resolution still.
    Preview,
}

impl ThumbLevel {
    pub const ALL: [ThumbLevel; 3] = [ThumbLevel::Small, ThumbLevel::Medium, ThumbLevel::Preview];

    #[must_use]
    pub const fn long_edge(self) -> u32 {
        match self {
            ThumbLevel::Small => 256,
            ThumbLevel::Medium => 640,
            ThumbLevel::Preview => 1280,
        }
    }

    pub(crate) const fn as_i64(self) -> i64 {
        self.long_edge() as i64
    }

    pub(crate) fn from_i64(v: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.as_i64() == v)
    }
}

/// A cached thumbnail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbRecord {
    pub media_id: MediaId,
    pub level: ThumbLevel,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub generated_at_ms: i64,
}

/// Everything needed to register a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMedia {
    pub path: PathBuf,
    pub fingerprint: Fingerprint,
    pub mtime_ms: i64,
    pub kind: MediaKind,
    pub cloud_state: CloudState,
}

/// A virtual folder in the library (ADR-0013).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderId(pub i64);

/// A tag in the library.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TagId(pub i64);

/// Number of tag colours (red, orange, yellow, green, teal, blue, purple,
/// grey); a tag stores the index.
pub const TAG_COLORS: u8 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: FolderId,
    /// `None`: at the top level of the library.
    pub parent: Option<FolderId>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub id: TagId,
    pub label: String,
    /// Index below [`TAG_COLORS`].
    pub color: u8,
}

/// Where an item sits and how the user corrected it. Files are never
/// changed; these live in the catalogue only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Organise {
    pub folder: Option<FolderId>,
    /// Sorted.
    pub tags: Vec<TagId>,
    /// Capture time set by the user (overrides the file's).
    pub captured_override_ms: Option<i64>,
    /// Extra rotation on top of what the file shows.
    pub rotation_override: Option<Rotation>,
    /// The file was not found by the last rescan.
    pub missing: bool,
    /// The important part of the photo (ADR-0015), in the file's own
    /// orientation.
    pub focus: Option<clipforge_core::Focus>,
    /// The part of the photo that is shown (ADR-0022), in the file's own
    /// orientation.
    pub crop: Option<clipforge_core::CropArea>,
    /// The photo with objects removed (ADR-0024); `None`: the original.
    pub cleaned: Option<PathBuf>,
}

/// A library item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaRecord {
    pub id: MediaId,
    pub path: PathBuf,
    pub fingerprint: Fingerprint,
    pub mtime_ms: i64,
    pub kind: MediaKind,
    pub cloud_state: CloudState,
    pub probe: ProbeState,
    /// Present once probing succeeded.
    pub info: Option<MediaInfo>,
    pub added_at_ms: i64,
    pub organise: Organise,
    /// Sharpness score 0..=100; `None`: not checked yet.
    pub sharpness: Option<u8>,
}

impl MediaRecord {
    /// The file to show and export: the cleaned photo when there is one,
    /// else the original.
    #[must_use]
    pub fn picture_path(&self) -> &std::path::Path {
        self.organise.cleaned.as_deref().unwrap_or(&self.path)
    }

    /// File name for display.
    #[must_use]
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Best available timestamp: the user's fix, else the capture time,
    /// else the file modification time.
    #[must_use]
    pub fn sort_time_ms(&self) -> i64 {
        self.captured_at_ms().unwrap_or(self.mtime_ms)
    }

    /// Capture time as the user wants it: the fix, else the file's.
    #[must_use]
    pub fn captured_at_ms(&self) -> Option<i64> {
        self.organise
            .captured_override_ms
            .or_else(|| self.info.as_ref().and_then(|i| i.captured_at_ms))
    }

    /// Extra quarter turns the user added (none by default).
    #[must_use]
    pub fn extra_rotation(&self) -> Rotation {
        self.organise.rotation_override.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_levels_are_ascending_and_round_trip() {
        let edges: Vec<_> = ThumbLevel::ALL.iter().map(|l| l.long_edge()).collect();
        assert!(edges.windows(2).all(|w| w[0] < w[1]));
        for l in ThumbLevel::ALL {
            assert_eq!(ThumbLevel::from_i64(l.as_i64()), Some(l));
        }
        assert_eq!(ThumbLevel::from_i64(7), None);
    }

    #[test]
    fn cloud_state_round_trips() {
        for s in [
            CloudState::Local,
            CloudState::Placeholder,
            CloudState::Unknown,
        ] {
            assert_eq!(CloudState::parse(s.as_str()), Some(s));
        }
        assert_eq!(CloudState::parse("nope"), None);
    }
}
