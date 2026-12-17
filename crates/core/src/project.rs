//! The project document: settings, referenced media and the clip sequence.
//!
//! Transitions live on the clip they lead *into* (`transition_in`), so
//! inserting or removing a clip never leaves a dangling transition. The
//! first clip's `transition_in` is applied from black.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::collage::Collage;
use crate::crop::CropArea;
use crate::ids::MediaId;
use crate::music::Music;
use crate::settings::{Aspect, Resolution};
use crate::text::{TextId, TextItem};
use crate::time::{FrameRate, Ticks};
use crate::transform::Transform;

/// Identity of a clip on the timeline. Survives reordering and undo.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClipId(Uuid);

impl ClipId {
    #[must_use]
    pub fn new() -> Self {
        ClipId(Uuid::new_v4())
    }
}

impl Default for ClipId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ClipId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

impl FromStr for ClipId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(ClipId)
    }
}

/// What kind of media a reference points to.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    Photo,
    Video,
    Audio,
}

/// Everything the project needs to know about a media item without asking
/// the library, so a project file is self-describing and relinkable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRef {
    pub id: MediaId,
    pub kind: RefKind,
    /// Last known location, for relinking and display.
    pub path: PathBuf,
    /// Content fingerprint (hash) and size, matching the library's.
    pub fingerprint_hash: u64,
    pub size: u64,
    /// Displayed pixel size (after rotation). `None` for audio.
    #[serde(default)]
    pub pixel_size: Option<(u32, u32)>,
    /// Natural duration for video and audio.
    #[serde(default)]
    pub duration: Option<Ticks>,
    /// Capture time in Unix milliseconds, for sorting by date.
    #[serde(default)]
    pub captured_at_ms: Option<i64>,
    /// HLG or PQ video: enables the HDR export option.
    #[serde(default)]
    pub hdr: bool,
    /// Display name (file name at link time).
    #[serde(default)]
    pub name: String,
    /// Extra rotation the user set in the library (ADR-0013), on top of
    /// what the file shows; added to every clip's own rotation.
    #[serde(default, skip_serializing_if = "is_no_turn")]
    pub rotate: Quarter,
    /// The shown part of a photo (ADR-0022), library-owned like `rotate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<CropArea>,
    /// Absolute path of the cleaned copy of a photo (#36, ADR-0024),
    /// library-owned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleaned: Option<PathBuf>,
}

impl MediaRef {
    /// The file whose pixels are shown: `cleaned` for a photo when set,
    /// else `path`. Existence is NOT checked here; readers fall back to
    /// `path` when the cleaned file is missing.
    #[must_use]
    pub fn picture_path(&self) -> &Path {
        match (&self.cleaned, self.kind) {
            (Some(cleaned), RefKind::Photo) => cleaned,
            _ => &self.path,
        }
    }

    /// A reference with only the essentials: nothing probed yet (no size,
    /// duration or date), no fixes, and the file name as its name. Callers
    /// fill in what they know with struct update syntax.
    #[must_use]
    pub fn new(id: MediaId, kind: RefKind, path: impl Into<PathBuf>) -> MediaRef {
        let path = path.into();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        MediaRef {
            id,
            kind,
            path,
            fingerprint_hash: 0,
            size: 0,
            pixel_size: None,
            duration: None,
            captured_at_ms: None,
            hdr: false,
            name,
            rotate: Quarter::None,
            crop: None,
            cleaned: None,
        }
    }
}

pub(crate) fn is_no_turn(q: &Quarter) -> bool {
    *q == Quarter::None
}

/// How a picture is placed into the frame.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Whole picture visible, bars where the aspect differs.
    #[default]
    Contain,
    /// Frame filled, picture cropped where the aspect differs.
    Cover,
}

/// Quarter-turn rotation applied on top of the file's own orientation.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quarter {
    #[default]
    None,
    Cw90,
    Cw180,
    Cw270,
}

impl Quarter {
    #[must_use]
    pub const fn next(self) -> Quarter {
        match self {
            Quarter::None => Quarter::Cw90,
            Quarter::Cw90 => Quarter::Cw180,
            Quarter::Cw180 => Quarter::Cw270,
            Quarter::Cw270 => Quarter::None,
        }
    }

    /// Both turns together.
    #[must_use]
    pub const fn plus(self, other: Quarter) -> Quarter {
        let mut q = self;
        let mut n = match other {
            Quarter::None => 0,
            Quarter::Cw90 => 1,
            Quarter::Cw180 => 2,
            Quarter::Cw270 => 3,
        };
        while n > 0 {
            q = q.next();
            n -= 1;
        }
        q
    }

    /// The turn that undoes this one.
    #[must_use]
    pub const fn inverse(self) -> Quarter {
        match self {
            Quarter::None => Quarter::None,
            Quarter::Cw90 => Quarter::Cw270,
            Quarter::Cw180 => Quarter::Cw180,
            Quarter::Cw270 => Quarter::Cw90,
        }
    }

    #[must_use]
    pub const fn swaps_dimensions(self) -> bool {
        matches!(self, Quarter::Cw90 | Quarter::Cw270)
    }
}

/// Kind of transition into a clip. Serialised names are stable; new kinds
/// are appended, never renamed.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    #[default]
    Cut,
    CrossDissolve,
    FadeThroughBlack,
    FadeThroughWhite,
    /// The incoming clip pushes the outgoing one out towards the left.
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    /// A straight edge moving to the left reveals the incoming clip.
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    /// The incoming clip grows from the centre while fading in.
    Zoom,
}

impl TransitionKind {
    /// Every kind, in the order the transition picker lists them.
    pub const ALL: [TransitionKind; 13] = [
        TransitionKind::Cut,
        TransitionKind::CrossDissolve,
        TransitionKind::FadeThroughBlack,
        TransitionKind::FadeThroughWhite,
        TransitionKind::SlideLeft,
        TransitionKind::SlideRight,
        TransitionKind::SlideUp,
        TransitionKind::SlideDown,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::WipeDown,
        TransitionKind::Zoom,
    ];

    /// Kinds the "shuffle" action picks from: everything but the cut.
    pub const SHUFFLE_POOL: [TransitionKind; 12] = [
        TransitionKind::CrossDissolve,
        TransitionKind::FadeThroughBlack,
        TransitionKind::FadeThroughWhite,
        TransitionKind::SlideLeft,
        TransitionKind::SlideRight,
        TransitionKind::SlideUp,
        TransitionKind::SlideDown,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::WipeDown,
        TransitionKind::Zoom,
    ];

    /// Position in [`TransitionKind::ALL`]; used as the picker index.
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|k| *k == self).unwrap_or(0)
    }

    /// Kind for a picker index; out-of-range means `Cut`.
    #[must_use]
    pub fn from_index(index: usize) -> TransitionKind {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// Transitions that pass through a solid colour between the clips.
    #[must_use]
    pub const fn is_fade(self) -> bool {
        matches!(
            self,
            TransitionKind::FadeThroughBlack | TransitionKind::FadeThroughWhite
        )
    }
}

/// Slow camera movement over a photo ("Ken Burns"). The movement spans
/// the whole time the clip is visible, including transition overlaps.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    #[default]
    None,
    ZoomIn,
    ZoomOut,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
}

impl Motion {
    /// Every preset, in picker order.
    pub const ALL: [Motion; 7] = [
        Motion::None,
        Motion::ZoomIn,
        Motion::ZoomOut,
        Motion::PanLeft,
        Motion::PanRight,
        Motion::PanUp,
        Motion::PanDown,
    ];

    /// Presets the shuffle action picks from.
    pub const SHUFFLE_POOL: [Motion; 6] = [
        Motion::ZoomIn,
        Motion::ZoomOut,
        Motion::PanLeft,
        Motion::PanRight,
        Motion::PanUp,
        Motion::PanDown,
    ];

    /// How much larger than the frame the picture is at the widest point of
    /// the movement. 1.15 is noticeable but calm over four seconds.
    pub const SCALE: f64 = 1.15;

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }

    #[must_use]
    pub fn from_index(index: usize) -> Motion {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// Camera state at `progress` (0..=1 over the clip): zoom factor (>= 1)
    /// and the offset of the visible window's centre from the picture's
    /// centre, as a fraction of the frame size in `-0.5..=0.5`. Eased so the
    /// movement starts and stops softly.
    #[must_use]
    pub fn camera(self, progress: f64) -> (f64, f64, f64) {
        let t = progress.clamp(0.0, 1.0);
        // Smoothstep easing.
        let e = t * t * (3.0 - 2.0 * t);
        // Maximum pan that keeps the zoomed picture covering the frame.
        let travel = (Self::SCALE - 1.0) / (2.0 * Self::SCALE);
        match self {
            Motion::None => (1.0, 0.0, 0.0),
            Motion::ZoomIn => (1.0 + (Self::SCALE - 1.0) * e, 0.0, 0.0),
            Motion::ZoomOut => (Self::SCALE - (Self::SCALE - 1.0) * e, 0.0, 0.0),
            Motion::PanLeft => (Self::SCALE, travel * (1.0 - 2.0 * e), 0.0),
            Motion::PanRight => (Self::SCALE, -travel * (1.0 - 2.0 * e), 0.0),
            Motion::PanUp => (Self::SCALE, 0.0, travel * (1.0 - 2.0 * e)),
            Motion::PanDown => (Self::SCALE, 0.0, -travel * (1.0 - 2.0 * e)),
        }
    }
}

/// Background colour of a colour card (title background).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleBackground {
    #[default]
    Black,
    Charcoal,
    Blue,
    Red,
    White,
}

impl TitleBackground {
    pub const ALL: [TitleBackground; 5] = [
        TitleBackground::Black,
        TitleBackground::Charcoal,
        TitleBackground::Blue,
        TitleBackground::Red,
        TitleBackground::White,
    ];

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|b| *b == self).unwrap_or(0)
    }

    #[must_use]
    pub fn from_index(index: usize) -> TitleBackground {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// Light backgrounds need dark text.
    #[must_use]
    pub const fn is_light(self) -> bool {
        matches!(self, TitleBackground::White)
    }
}

/// A transition from the previous clip into this one.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    /// Overlap with the previous clip. Ignored (treated as zero) for `Cut`.
    pub duration: Ticks,
}

impl Transition {
    pub const CUT: Transition = Transition {
        kind: TransitionKind::Cut,
        duration: Ticks::ZERO,
    };

    /// How much this transition overlaps the previous clip.
    #[must_use]
    pub fn overlap(self) -> Ticks {
        match self.kind {
            TransitionKind::Cut => Ticks::ZERO,
            _ => self.duration.max(Ticks::ZERO),
        }
    }
}

impl Default for Transition {
    fn default() -> Self {
        Self::CUT
    }
}

/// Where a clip's frames come from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipSource {
    /// A still shown for `duration`.
    Photo { duration: Ticks },
    /// A video trimmed to `in_point..out_point` of the source.
    Video { in_point: Ticks, out_point: Ticks },
    /// A colour card: a solid background for `duration`, typically under an
    /// opening title or closing text on the text track.
    Title {
        duration: Ticks,
        #[serde(default)]
        background: TitleBackground,
    },
    /// Several photos and videos side by side for `duration` (ADR-0015).
    /// Videos play from their start, without sound; the duration never
    /// exceeds the shortest of them.
    Collage { duration: Ticks, collage: Collage },
}

/// One item on the video track.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub media: MediaId,
    pub source: ClipSource,
    #[serde(default)]
    pub fit: Fit,
    #[serde(default)]
    pub rotate: Quarter,
    #[serde(default)]
    pub transition_in: Transition,
    #[serde(default)]
    pub muted: bool,
    /// Audio gain in percent (100 = unchanged). Only meaningful for video.
    #[serde(default = "default_volume")]
    pub volume_percent: u16,
    /// Ken Burns movement. Only applied to photos.
    #[serde(default)]
    pub motion: Motion,
    /// Where the clip starts relative to the end of the previous one (the
    /// start of the show for the first clip). `None`: attached, overlapping
    /// by its transition (the default). `Some(t)`: placed by hand; negative
    /// overlaps (the transition plays over the overlap), zero touches,
    /// positive leaves a gap (black). Without an overlap the transition
    /// plays in from black. Overlaps are capped at half of either clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<Ticks>,
    /// Free framing (photos only; ADR-0021). Identity for every other kind
    /// and for clips from older files.
    #[serde(default, skip_serializing_if = "Transform::is_identity")]
    pub transform: Transform,
}

fn default_volume() -> u16 {
    100
}

/// Where a clip's time starts for anchored texts: its start, or for a
/// video the start of its source (front trims keep captions on their
/// frames).
fn clip_origin(clip: &Clip, start: Ticks) -> Ticks {
    match clip.source {
        ClipSource::Video { in_point, .. } => start - in_point,
        _ => start,
    }
}

/// Highest volume for clips and music: 100 %, the source level. Louder
/// would only clip the audio.
pub const MAX_VOLUME_PERCENT: u16 = 100;

impl Clip {
    /// Sets the length of a photo or colour card (videos are trimmed via
    /// their in and out points instead); returns whether it applied.
    pub fn set_still_duration(&mut self, duration: Ticks) -> bool {
        match &mut self.source {
            ClipSource::Photo { duration: d }
            | ClipSource::Title { duration: d, .. }
            | ClipSource::Collage { duration: d, .. } => {
                *d = duration;
                true
            }
            ClipSource::Video { .. } => false,
        }
    }

    /// A copy with its own id (Duplicate): same picture, timing, framing,
    /// transition and movement.
    #[must_use]
    pub fn duplicate(&self) -> Clip {
        Clip {
            id: ClipId::new(),
            ..self.clone()
        }
    }

    /// A photo clip with the given duration.
    #[must_use]
    pub fn photo(media: MediaId, duration: Ticks) -> Clip {
        Clip {
            id: ClipId::new(),
            media,
            source: ClipSource::Photo { duration },
            fit: Fit::default(),
            rotate: Quarter::default(),
            transition_in: Transition::default(),
            muted: false,
            volume_percent: 100,
            motion: Motion::None,
            offset: None,
            transform: Transform::IDENTITY,
        }
    }

    /// A colour card on `background`.
    #[must_use]
    pub fn title(background: TitleBackground, duration: Ticks) -> Clip {
        Clip {
            id: ClipId::new(),
            media: MediaId::NONE,
            source: ClipSource::Title {
                duration,
                background,
            },
            fit: Fit::default(),
            rotate: Quarter::default(),
            transition_in: Transition::default(),
            muted: false,
            volume_percent: 100,
            motion: Motion::None,
            offset: None,
            transform: Transform::IDENTITY,
        }
    }

    /// A collage clip. `media` stays [`MediaId::NONE`]; the pictures are
    /// the collage's slots.
    #[must_use]
    pub fn collage(collage: Collage, duration: Ticks) -> Clip {
        Clip {
            media: MediaId::NONE,
            source: ClipSource::Collage { duration, collage },
            ..Clip::title(TitleBackground::Black, duration)
        }
    }

    /// Every media item the clip shows: its own, or a collage's pictures.
    #[must_use]
    pub fn media_ids(&self) -> Vec<MediaId> {
        match &self.source {
            ClipSource::Collage { collage, .. } => collage.slots.clone(),
            ClipSource::Title { .. } => Vec::new(),
            _ => vec![self.media],
        }
    }

    /// Whether the clip shows `id` (itself or in a collage cell).
    #[must_use]
    pub fn uses(&self, id: MediaId) -> bool {
        match &self.source {
            ClipSource::Collage { collage, .. } => collage.slots.contains(&id),
            ClipSource::Title { .. } => false,
            _ => self.media == id,
        }
    }

    /// The collage this clip shows, if it is one.
    #[must_use]
    pub fn as_collage(&self) -> Option<&Collage> {
        match &self.source {
            ClipSource::Collage { collage, .. } => Some(collage),
            _ => None,
        }
    }

    /// A video clip using the whole source.
    #[must_use]
    pub fn video(media: MediaId, natural_duration: Ticks) -> Clip {
        Clip {
            id: ClipId::new(),
            media,
            source: ClipSource::Video {
                in_point: Ticks::ZERO,
                out_point: natural_duration,
            },
            fit: Fit::default(),
            rotate: Quarter::default(),
            transition_in: Transition::default(),
            muted: false,
            volume_percent: 100,
            motion: Motion::None,
            offset: None,
            transform: Transform::IDENTITY,
        }
    }

    /// Linear gain factor from `volume_percent`, 0 when muted.
    #[must_use]
    pub fn gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            f32::from(self.volume_percent.min(MAX_VOLUME_PERCENT)) / 100.0
        }
    }

    /// Time the clip occupies on the timeline (before transition overlap).
    #[must_use]
    pub fn duration(&self) -> Ticks {
        match self.source {
            ClipSource::Photo { duration }
            | ClipSource::Title { duration, .. }
            | ClipSource::Collage { duration, .. } => duration,
            ClipSource::Video {
                in_point,
                out_point,
            } => (out_point - in_point).max(Ticks::ZERO),
        }
    }

    #[must_use]
    pub const fn is_photo(&self) -> bool {
        matches!(self.source, ClipSource::Photo { .. })
    }

    #[must_use]
    pub const fn is_title(&self) -> bool {
        matches!(self.source, ClipSource::Title { .. })
    }

    #[must_use]
    pub const fn is_video(&self) -> bool {
        matches!(self.source, ClipSource::Video { .. })
    }

    #[must_use]
    pub const fn is_collage(&self) -> bool {
        matches!(self.source, ClipSource::Collage { .. })
    }

    /// Photos, title cards and collages: clips with a free duration (a
    /// collage's is capped by its videos, see
    /// [`Project::collage_limit`]).
    #[must_use]
    pub const fn is_still(&self) -> bool {
        !self.is_video()
    }
}

/// Project-wide settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub aspect: Aspect,
    pub frame_rate: FrameRate,
    /// Duration new photos get when added.
    pub default_photo_duration: Ticks,
    /// Transition new clips get when added.
    #[serde(default)]
    pub default_transition: Transition,
    /// Fit new clips get when added.
    #[serde(default)]
    pub default_fit: Fit,
    /// Ken Burns movement new photos get when added.
    #[serde(default)]
    pub default_motion: Motion,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        ProjectSettings {
            aspect: Aspect::default(),
            frame_rate: FrameRate::default(),
            default_photo_duration: Ticks::from_seconds(4),
            default_transition: Transition::default(),
            default_fit: Fit::default(),
            default_motion: Motion::None,
        }
    }
}

/// The document. Mutated only through [`crate::command::Command`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    /// The title (ADR-0014); empty: untitled.
    #[serde(default)]
    pub name: String,
    /// When the event happened (Unix ms, UTC date); `None`: not set.
    #[serde(default)]
    pub event_date_ms: Option<i64>,
    /// Set when the project is first saved; 0 for older files.
    #[serde(default)]
    pub created_at_ms: i64,
    /// Set on every save.
    #[serde(default)]
    pub modified_at_ms: i64,
    pub settings: ProjectSettings,
    /// Media referenced by clips (and possibly some no longer referenced;
    /// pruned on save).
    #[serde(default)]
    pub media: BTreeMap<MediaId, MediaRef>,
    #[serde(default)]
    pub clips: Vec<Clip>,
    /// Background music.
    #[serde(default)]
    pub music: Music,
    /// The text track; later items are drawn on top.
    #[serde(default)]
    pub texts: Vec<TextItem>,
    /// Resolution last chosen in this project's export dialog (#30
    /// enlargement reference). Not an undo step; set by the app when an
    /// export starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_resolution: Option<Resolution>,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            version: crate::PROJECT_FORMAT_VERSION,
            name: String::new(),
            event_date_ms: None,
            created_at_ms: 0,
            modified_at_ms: 0,
            settings: ProjectSettings::default(),
            media: BTreeMap::new(),
            clips: Vec::new(),
            music: Music::default(),
            texts: Vec::new(),
            export_resolution: None,
        }
    }
}

impl Project {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The earliest capture time of the project's media: a suggestion for
    /// the event date.
    #[must_use]
    pub fn earliest_capture_ms(&self) -> Option<i64> {
        self.clips
            .iter()
            .flat_map(Clip::media_ids)
            .filter_map(|id| self.media.get(&id).and_then(|m| m.captured_at_ms))
            .min()
    }

    /// Longest a collage may last: its shortest video (`None` without
    /// videos, or for other clips).
    #[must_use]
    pub fn collage_limit(&self, clip: &Clip) -> Option<Ticks> {
        let collage = clip.as_collage()?;
        self.videos_limit(&collage.slots)
    }

    /// Shortest natural length of the videos among `ids`.
    #[must_use]
    pub fn videos_limit(&self, ids: &[MediaId]) -> Option<Ticks> {
        ids.iter()
            .filter_map(|id| self.media.get(id))
            .filter(|m| m.kind == RefKind::Video)
            .filter_map(|m| m.duration)
            .min()
    }

    /// Whether the clip shows moving pictures: a video, or a collage with
    /// a video in it.
    #[must_use]
    pub fn clip_moves(&self, clip: &Clip) -> bool {
        match &clip.source {
            ClipSource::Video { .. } => true,
            ClipSource::Collage { collage, .. } => collage
                .slots
                .iter()
                .any(|id| self.media.get(id).is_some_and(|m| m.kind == RefKind::Video)),
            _ => false,
        }
    }

    /// The crop area of `media` for a picture drawn turned by `rotate`
    /// (clip/cell turn plus library fix), i.e. `crop.rotated(rotate)`.
    #[must_use]
    pub fn crop_for(&self, media: MediaId, rotate: Quarter) -> Option<CropArea> {
        self.media
            .get(&media)
            .and_then(|m| m.crop)
            .map(|c| c.rotated(rotate))
    }

    /// Reference size for #30:
    /// `export_resolution.unwrap_or_default().dimensions(settings.aspect)`.
    #[must_use]
    pub fn reference_frame(&self) -> (u32, u32) {
        self.export_resolution
            .unwrap_or_default()
            .dimensions(self.settings.aspect)
    }

    #[must_use]
    pub fn media_ref(&self, id: MediaId) -> Option<&MediaRef> {
        self.media.get(&id)
    }

    /// The rotation a clip is drawn with: its own plus the library fix of
    /// its media.
    #[must_use]
    pub fn clip_rotation(&self, clip: &Clip) -> Quarter {
        self.media
            .get(&clip.media)
            .map_or(clip.rotate, |m| clip.rotate.plus(m.rotate))
    }

    /// Index of the clip with `id`.
    #[must_use]
    pub fn index_of(&self, id: ClipId) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    /// Whether a clip on the timeline is HLG or PQ video: the HDR export
    /// option is offered only then.
    #[must_use]
    pub fn has_hdr_sources(&self) -> bool {
        self.clips
            .iter()
            .flat_map(Clip::media_ids)
            .any(|id| self.media.get(&id).is_some_and(|m| m.hdr))
    }

    /// Drops media references no clip or song uses any more.
    pub fn prune_media(&mut self) {
        let used: std::collections::BTreeSet<MediaId> = self
            .clips
            .iter()
            .flat_map(Clip::media_ids)
            .chain(self.music.songs.iter().map(|s| s.media))
            .collect();
        self.media.retain(|id, _| used.contains(id));
    }

    /// Checks structural invariants. Used by tests and after loading.
    pub fn validate(&self) -> Result<(), String> {
        for (id, m) in &self.media {
            if m.duration.is_some_and(|d| !d.in_span()) {
                return Err(format!("media {id} has an impossible duration"));
            }
            if m.crop.is_some_and(|c| !c.is_valid()) {
                return Err(format!("media {id}: crop area out of range"));
            }
            if (m.crop.is_some() || m.cleaned.is_some()) && m.kind != RefKind::Photo {
                return Err(format!("media {id}: crop or cleaned copy on a non-photo"));
            }
        }
        let settings = &self.settings;
        if !settings.default_photo_duration.in_span()
            || settings.default_photo_duration <= Ticks::ZERO
            || !settings.default_transition.duration.in_span()
        {
            return Err("project defaults out of range".to_owned());
        }
        let mut total = 0i64;
        for (i, clip) in self.clips.iter().enumerate() {
            let length = match clip.source {
                ClipSource::Photo { duration }
                | ClipSource::Title { duration, .. }
                | ClipSource::Collage { duration, .. } => duration,
                ClipSource::Video {
                    in_point,
                    out_point,
                } => {
                    if !in_point.in_span() || !out_point.in_span() {
                        return Err(format!("clip {i} has an impossible trim range"));
                    }
                    out_point - in_point
                }
            };
            if !length.in_span()
                || !clip.transition_in.duration.in_span()
                || !crate::command::offset_in_span(clip.offset)
            {
                return Err(format!("clip {i} is longer than a project allows"));
            }
            if !clip.transform.is_valid() {
                return Err(format!("clip {i} has a transform out of range"));
            }
            if !clip.transform.is_identity() && !clip.is_photo() {
                return Err(format!("clip {i} has a transform but is not a photo"));
            }
            total = total
                .checked_add(length.flicks())
                .and_then(|t| t.checked_add(clip.offset.unwrap_or(Ticks::ZERO).flicks().abs()))
                .ok_or_else(|| "the show is longer than a project allows".to_owned())?;
            for id in clip.media_ids() {
                if !self.media.contains_key(&id) {
                    return Err(format!("clip {i} references unknown media {id}"));
                }
            }
            if let Some(collage) = clip.as_collage() {
                crate::command::check_collage(self, collage)
                    .map_err(|e| format!("clip {i}: {e}"))?;
                if self
                    .collage_limit(clip)
                    .is_some_and(|limit| clip.duration() > limit)
                {
                    return Err(format!(
                        "clip {i} outlasts the shortest video of its collage"
                    ));
                }
            }
            match clip.source {
                ClipSource::Photo { duration }
                | ClipSource::Title { duration, .. }
                | ClipSource::Collage { duration, .. }
                    if duration <= Ticks::ZERO =>
                {
                    return Err(format!("clip {i} has non-positive duration"));
                }
                ClipSource::Video {
                    in_point,
                    out_point,
                } => {
                    if in_point < Ticks::ZERO || out_point <= in_point {
                        return Err(format!("clip {i} has an invalid trim range"));
                    }
                    if let Some(natural) = self.media.get(&clip.media).and_then(|m| m.duration)
                        && out_point > natural
                    {
                        return Err(format!("clip {i} out point exceeds source duration"));
                    }
                }
                ClipSource::Photo { .. }
                | ClipSource::Title { .. }
                | ClipSource::Collage { .. } => {}
            }
            if clip.transition_in.duration < Ticks::ZERO {
                return Err(format!("clip {i} has a negative transition"));
            }
        }
        let mut ids: Vec<ClipId> = self.clips.iter().map(|c| c.id).collect();
        ids.sort();
        ids.dedup();
        if ids.len() != self.clips.len() {
            return Err("duplicate clip ids".to_owned());
        }
        self.validate_music()?;
        self.validate_texts()
    }

    /// Checks the text track alone.
    pub fn validate_texts(&self) -> Result<(), String> {
        for (i, t) in self.texts.iter().enumerate() {
            t.validate().map_err(|e| format!("text {i}: {e}"))?;
        }
        let mut ids: Vec<TextId> = self.texts.iter().map(|t| t.id).collect();
        ids.sort();
        ids.dedup();
        if ids.len() != self.texts.len() {
            return Err("duplicate text ids".to_owned());
        }
        Ok(())
    }

    /// The anchor a text over `start..end` gets: the clip under most of that
    /// time (the earlier one on a tie); `None` over gaps only.
    #[must_use]
    pub fn text_anchor(&self, start: Ticks, end: Ticks) -> Option<crate::text::TextAnchor> {
        let places = crate::timeline::placements(&self.clips);
        let mut best: Option<(Ticks, usize)> = None;
        for p in &places {
            let covered = p.end.min(end) - p.start.max(start);
            if covered > Ticks::ZERO && best.is_none_or(|(b, _)| covered > b) {
                best = Some((covered, p.index));
            }
        }
        let (_, i) = best?;
        let clip = &self.clips[i];
        Some(crate::text::TextAnchor {
            clip: clip.id,
            offset: start - clip_origin(clip, places[i].start),
        })
    }

    /// Moves every anchored text to its clip (after clips were edited) and
    /// gives texts that now collide in a lane a free lane. Returns the texts
    /// as they were before, for the inverse of the edit.
    pub(crate) fn follow_text_anchors(&mut self) -> Vec<(usize, TextItem)> {
        let places = crate::timeline::placements(&self.clips);
        let origins: std::collections::HashMap<ClipId, Ticks> = self
            .clips
            .iter()
            .zip(&places)
            .map(|(c, p)| (c.id, clip_origin(c, p.start)))
            .collect();
        let mut before = Vec::new();
        for (i, t) in self.texts.iter_mut().enumerate() {
            let Some(a) = t.anchor else { continue };
            let Some(origin) = origins.get(&a.clip) else {
                continue; // the clip is gone (undo brings it back)
            };
            let start = (*origin + a.offset).max(Ticks::ZERO);
            if start != t.start {
                before.push((i, t.clone()));
                t.start = start;
            }
        }
        if before.is_empty() {
            return before;
        }
        // Texts that moved into another text of their lane take a free lane.
        let moved: Vec<usize> = before.iter().map(|(i, _)| *i).collect();
        for &i in &moved {
            let (lane, start, end) = (self.texts[i].lane, self.texts[i].start, self.texts[i].end());
            if !crate::text::lane_free(&self.texts, lane, start, end, &[i]) {
                let free = (0..crate::text::MAX_LANES)
                    .find(|l| crate::text::lane_free(&self.texts, *l, start, end, &[i]))
                    .unwrap_or(lane);
                self.texts[i].lane = free;
            }
        }
        before
    }

    /// Index of the text with `id`.
    #[must_use]
    pub fn text_index(&self, id: TextId) -> Option<usize> {
        self.texts.iter().position(|t| t.id == id)
    }

    /// Checks the music track alone (used by `SetMusic`).
    pub fn validate_music(&self) -> Result<(), String> {
        let music = &self.music;
        for (i, song) in music.songs.iter().enumerate() {
            if !self.media.contains_key(&song.media) {
                return Err(format!("song {i} references unknown media {}", song.media));
            }
        }
        let mut ids: Vec<crate::music::SongId> = music.songs.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        if ids.len() != music.songs.len() {
            return Err("duplicate song ids".to_owned());
        }
        if music.volume_percent > Music::MAX_VOLUME {
            return Err("music volume out of range".to_owned());
        }
        if !music.fade_in.in_span() || !music.fade_out.in_span() {
            return Err("music fade out of range".to_owned());
        }
        for (i, song) in music.songs.iter().enumerate() {
            if !song.start.in_span()
                || !song.source_in.in_span()
                || !song.source_out.is_none_or(Ticks::in_span)
            {
                return Err(format!("song {i} time out of range"));
            }
            if song.source_out.is_some_and(|o| o <= song.source_in) {
                return Err(format!("song {i} ends before it starts"));
            }
            let duration = self.media_ref(song.media).and_then(|m| m.duration);
            if let Some(d) = duration
                && ((song.source_in > Ticks::ZERO && song.source_in >= d)
                    || song.source_out.is_some_and(|o| o > d))
            {
                return Err(format!("song {i} is trimmed beyond its file"));
            }
        }
        if crate::music::too_many_at_once(self, music) {
            return Err("three songs play at once".to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_media_ref_is_named_after_its_file_and_knows_nothing_else() {
        let id = MediaId::new();
        let r = MediaRef::new(id, RefKind::Video, "/trips/rome.mov");
        assert_eq!(
            (r.id, r.kind, r.name.as_str()),
            (id, RefKind::Video, "rome.mov")
        );
        assert_eq!((r.duration, r.pixel_size, r.crop), (None, None, None));
        assert!(!r.hdr && r.rotate == Quarter::None);
        assert_eq!(MediaRef::new(id, RefKind::Photo, "/").name, "");
    }

    fn photo_ref() -> MediaRef {
        MediaRef::new(MediaId::new(), RefKind::Photo, "/p/a.jpg")
    }

    #[test]
    fn crop_cleaned_and_export_resolution_round_trip() {
        let mut p = Project::new();
        let mut m = photo_ref();
        m.crop = Some(CropArea {
            x: 100,
            y: 200,
            width: 5_000,
            height: 4_000,
        });
        m.cleaned = Some(PathBuf::from("/c/a.png"));
        let id = m.id;
        p.media.insert(id, m);
        p.export_resolution = Some(Resolution::Uhd4k);
        let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn a_v0_4_file_without_the_new_fields_loads_and_none_is_not_written() {
        let p = Project::new();
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("export_resolution"));
        let m = serde_json::to_string(&photo_ref()).unwrap();
        assert!(!m.contains("crop") && !m.contains("cleaned"));
        let back: MediaRef = serde_json::from_str(&m).unwrap();
        assert_eq!((back.crop, back.cleaned), (None, None));
        let old: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(old.export_resolution, None);
    }

    #[test]
    fn picture_path_prefers_the_cleaned_copy_of_a_photo_only() {
        let mut m = photo_ref();
        assert_eq!(m.picture_path(), Path::new("/p/a.jpg"));
        m.cleaned = Some(PathBuf::from("/c/a.png"));
        assert_eq!(m.picture_path(), Path::new("/c/a.png"));
        let mut v = MediaRef::new(MediaId::new(), RefKind::Video, "/p/v.mov");
        v.cleaned = Some(PathBuf::from("/c/v.png"));
        assert_eq!(v.picture_path(), Path::new("/p/v.mov"));
    }

    #[test]
    fn crop_for_turns_with_the_picture() {
        let mut p = Project::new();
        let mut m = photo_ref();
        let a = CropArea {
            x: 1_000,
            y: 2_000,
            width: 3_000,
            height: 4_000,
        };
        m.crop = Some(a);
        let id = m.id;
        p.media.insert(id, m);
        assert_eq!(p.crop_for(id, Quarter::None), Some(a));
        assert_eq!(
            p.crop_for(id, Quarter::Cw90),
            Some(a.rotated(Quarter::Cw90))
        );
        assert_eq!(p.crop_for(MediaId::new(), Quarter::None), None);
    }

    #[test]
    fn validate_rejects_a_bad_crop_and_crop_or_cleaned_on_a_video() {
        let mut p = Project::new();
        let mut m = photo_ref();
        m.crop = Some(CropArea {
            x: 9_000,
            y: 0,
            width: 5_000,
            height: 5_000,
        });
        let id = m.id;
        p.media.insert(id, m);
        assert!(p.validate().unwrap_err().contains("crop area out of range"));
        p.media.get_mut(&id).unwrap().crop = Some(CropArea::WHOLE);
        assert!(p.validate().is_ok());
        let mut v = MediaRef::new(MediaId::new(), RefKind::Video, "/p/v.mov");
        v.crop = Some(CropArea::WHOLE);
        let vid = v.id;
        let mut q = Project::new();
        q.media.insert(vid, v);
        assert!(q.validate().is_err());
        q.media.get_mut(&vid).unwrap().crop = None;
        q.media.get_mut(&vid).unwrap().cleaned = Some(PathBuf::from("/c"));
        assert!(q.validate().is_err());
    }

    #[test]
    fn the_reference_frame_follows_aspect_and_export_resolution() {
        let mut p = Project::new();
        assert_eq!(p.reference_frame(), (1920, 1080));
        p.settings.aspect = Aspect::Portrait9x16;
        assert_eq!(p.reference_frame(), (1080, 1920));
        p.settings.aspect = Aspect::Landscape16x9;
        p.export_resolution = Some(Resolution::Uhd4k);
        assert_eq!(p.reference_frame(), (3840, 2160));
    }

    #[test]
    fn a_duplicate_has_its_own_id_and_everything_else_the_same() {
        let mut c = Clip::photo(MediaId::new(), Ticks::from_seconds(3));
        c.motion = Motion::ZoomIn;
        let d = c.duplicate();
        assert_ne!(d.id, c.id);
        assert_eq!(Clip { id: c.id, ..d }, c);
    }

    #[test]
    fn duplicate_keeps_the_transform() {
        let mut c = Clip::photo(MediaId::new(), Ticks::from_seconds(3));
        c.transform = Transform {
            zoom: 20_000,
            angle: 450,
            ..Transform::IDENTITY
        };
        assert_eq!(c.duplicate().transform, c.transform);
    }

    #[test]
    fn validate_rejects_bad_transforms() {
        let mut p = Project::new();
        let pm = MediaRef::new(MediaId::new(), RefKind::Photo, "/a.jpg");
        let vm = MediaRef::new(MediaId::new(), RefKind::Video, "/b.mov");
        let mut photo = Clip::photo(pm.id, Ticks::from_seconds(3));
        photo.transform.zoom = 20_000;
        p.media.insert(pm.id, pm);
        p.clips.push(photo);
        assert!(p.validate().is_ok());
        p.clips[0].transform.zoom = 100_001;
        assert!(p.validate().unwrap_err().contains("out of range"));
        let json = serde_json::to_string(&p).unwrap();
        assert!(matches!(
            Project::from_json(&json),
            Err(crate::persist::PersistError::Invalid(_))
        ));
        let mut video = Clip::video(vm.id, Ticks::from_seconds(5));
        video.transform.zoom = 20_000;
        p.media.insert(vm.id, vm);
        p.clips = vec![video];
        assert!(p.validate().unwrap_err().contains("not a photo"));
    }

    #[test]
    fn validate_rejects_a_loaded_file_with_bad_collage_framing() {
        use crate::collage::{CellFraming, Collage, CollageLayout, CollageSpacing};
        let mut p = Project::new();
        let m = MediaRef::new(MediaId::new(), RefKind::Photo, "/a.jpg");
        let n = MediaRef::new(MediaId::new(), RefKind::Photo, "/b.jpg");
        let slots = vec![m.id, n.id];
        p.media.insert(m.id, m);
        p.media.insert(n.id, n);
        let collage = Collage {
            layout: CollageLayout::for_count(2)[0],
            slots,
            background: TitleBackground::Black,
            spacing: CollageSpacing::Thin,
            framing: vec![CellFraming::PLAIN; 3],
        };
        p.clips.push(Clip::collage(collage, Ticks::from_seconds(2)));
        let json = serde_json::to_string(&p).unwrap();
        assert!(matches!(
            Project::from_json(&json),
            Err(crate::persist::PersistError::Invalid(_))
        ));
    }

    #[test]
    fn hdr_sources_count_only_when_on_the_timeline() {
        let mut p = Project::new();
        let id = MediaId::new();
        p.media.insert(
            id,
            MediaRef {
                duration: Some(Ticks::SECOND),
                hdr: true,
                name: "v".into(),
                ..MediaRef::new(id, RefKind::Video, "/v.mov")
            },
        );
        assert!(!p.has_hdr_sources(), "linked but not placed");
        p.clips.push(Clip::video(id, Ticks::SECOND));
        assert!(p.has_hdr_sources());
        // Old project files without the flag load as SDR.
        let json = serde_json::to_value(&p.media[&id]).unwrap();
        let mut obj = json.as_object().unwrap().clone();
        obj.remove("hdr");
        let back: MediaRef = serde_json::from_value(obj.into()).unwrap();
        assert!(!back.hdr);
    }

    #[test]
    fn transition_catalogue_is_complete_and_indexable() {
        for (i, k) in TransitionKind::ALL.iter().enumerate() {
            assert_eq!(k.index(), i);
            assert_eq!(TransitionKind::from_index(i), *k);
        }
        assert_eq!(TransitionKind::from_index(999), TransitionKind::Cut);
        assert!(!TransitionKind::SHUFFLE_POOL.contains(&TransitionKind::Cut));
        assert_eq!(
            TransitionKind::SHUFFLE_POOL.len() + 1,
            TransitionKind::ALL.len()
        );
        assert!(TransitionKind::FadeThroughWhite.is_fade() && !TransitionKind::WipeLeft.is_fade());
    }

    #[test]
    fn transition_names_are_stable_on_disk() {
        let json = serde_json::to_string(&TransitionKind::FadeThroughWhite).unwrap();
        assert_eq!(json, "\"fade_through_white\"");
        assert_eq!(
            serde_json::to_string(&TransitionKind::SlideLeft).unwrap(),
            "\"slide_left\""
        );
        assert_eq!(serde_json::to_string(&Motion::PanUp).unwrap(), "\"pan_up\"");
    }

    #[test]
    fn camera_starts_and_ends_at_the_preset_extremes() {
        assert_eq!(Motion::None.camera(0.3), (1.0, 0.0, 0.0));
        let (z0, ..) = Motion::ZoomIn.camera(0.0);
        let (z1, ..) = Motion::ZoomIn.camera(1.0);
        assert!((z0 - 1.0).abs() < 1e-12 && (z1 - Motion::SCALE).abs() < 1e-12);
        let (z0, ..) = Motion::ZoomOut.camera(0.0);
        assert!((z0 - Motion::SCALE).abs() < 1e-12);
        // Pans travel from one side to the other and pass the centre half way.
        let (_, x0, _) = Motion::PanLeft.camera(0.0);
        let (_, xm, _) = Motion::PanLeft.camera(0.5);
        let (_, x1, _) = Motion::PanLeft.camera(1.0);
        assert!(x0 > 0.0 && xm.abs() < 1e-12 && x1 < 0.0);
        assert!((x0 + x1).abs() < 1e-12, "symmetric travel");
        // The zoomed picture always covers the frame: |offset| <= (s-1)/(2s).
        for m in Motion::ALL {
            for i in 0..=20 {
                let (z, x, y) = m.camera(f64::from(i) / 20.0);
                assert!(z >= 1.0);
                let limit = (z - 1.0) / (2.0 * z) + 1e-12;
                assert!(
                    x.abs() <= limit && y.abs() <= limit,
                    "{m:?} at {i}: {z} {x} {y}"
                );
            }
        }
        // Clamped outside 0..1 and eased (slow at the ends).
        assert_eq!(Motion::ZoomIn.camera(-1.0), Motion::ZoomIn.camera(0.0));
        let (a, ..) = Motion::ZoomIn.camera(0.05);
        let (b, ..) = Motion::ZoomIn.camera(0.5);
        assert!(a - 1.0 < (b - 1.0) * 0.1, "ease-in");
    }

    #[test]
    fn old_project_files_default_the_new_fields() {
        let json = r#"{"id":"00000000-0000-0000-0000-000000000001","media":"00000000-0000-0000-0000-000000000002","source":{"photo":{"duration":705600000}}}"#;
        let clip: Clip = serde_json::from_str(json).unwrap();
        assert_eq!(clip.motion, Motion::None);
        assert_eq!(clip.volume_percent, 100);
    }
}
