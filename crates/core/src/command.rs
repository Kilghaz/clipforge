//! Commands: the only way to change a [`Project`]. Each `apply` returns the
//! inverse command, which is what undo replays.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::collage::Collage;
use crate::music::Music;
use crate::project::{
    Clip, ClipSource, Fit, MediaRef, Motion, Project, ProjectSettings, Quarter, TitleBackground,
    Transition,
};
use crate::text::TextItem;
use crate::time::Ticks;
use crate::transform::Transform;

/// Error for a command that cannot be applied to the current project.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("clip index {index} out of range (len {len})")]
    IndexOutOfRange { index: usize, len: usize },
    #[error("duplicate index {0}")]
    DuplicateIndex(usize),
    #[error("permutation must contain every index exactly once")]
    BadPermutation,
    #[error("duration must be positive")]
    NonPositiveDuration,
    #[error("trim range is invalid")]
    InvalidTrim,
    #[error("command does not apply to clip {index}: {reason}")]
    NotApplicable { index: usize, reason: &'static str },
    #[error("clip references unknown media")]
    UnknownMedia,
    #[error("music settings are invalid: {0}")]
    InvalidMusic(String),
    #[error("text is invalid: {0}")]
    InvalidText(String),
    #[error("collage is invalid: {0}")]
    InvalidCollage(&'static str),
    #[error("transform is out of range")]
    InvalidTransform,
}

/// Where a command's clips came from, for undo labels in the UI.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CommandLabel {
    Insert,
    Remove,
    Reorder,
    Duration,
    Fit,
    Rotate,
    Transition,
    Trim,
    Mute,
    Motion,
    Transform,
    Music,
    Text,
    Title,
    Collage,
    Settings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    /// Inserts clips so that each ends up at its given index (ascending).
    /// `media` is merged into the project's media table first.
    InsertClips {
        entries: Vec<(usize, Clip)>,
        media: Vec<MediaRef>,
    },
    /// Removes the clips at these indices.
    RemoveClips {
        indices: Vec<usize>,
    },
    /// Reorders all clips: `order[new_index] = old_index`.
    Reorder {
        order: Vec<usize>,
    },
    /// Sets the duration of photo clips and title cards. Video clips in
    /// the selection are rejected.
    SetPhotoDuration {
        indices: Vec<usize>,
        duration: Ticks,
    },
    /// Sets the trim range of a video clip.
    SetTrim {
        index: usize,
        in_point: Ticks,
        out_point: Ticks,
    },
    SetFit {
        indices: Vec<usize>,
        fit: Fit,
    },
    SetRotate {
        indices: Vec<usize>,
        rotate: Quarter,
    },
    SetTransition {
        indices: Vec<usize>,
        transition: Transition,
    },
    SetMuted {
        indices: Vec<usize>,
        muted: bool,
    },
    /// Sets the audio gain in percent (0–300).
    SetVolume {
        indices: Vec<usize>,
        percent: u16,
    },
    /// Sets the same Ken Burns movement on photo clips.
    SetMotion {
        indices: Vec<usize>,
        motion: Motion,
    },
    /// Sets an individual transition per clip (shuffle). One undo step.
    SetTransitionEach {
        entries: Vec<(usize, Transition)>,
    },
    /// Sets an individual movement per photo clip (shuffle). One undo step.
    SetMotionEach {
        entries: Vec<(usize, Motion)>,
    },
    /// Sets the free transform of photo clips, one value per clip (typed
    /// value, drag, nudge, Reset of several clips = one undo step). Rejects
    /// non-photo clips (`NotApplicable`) and invalid transforms.
    SetTransform {
        entries: Vec<(usize, Transform)>,
    },
    SetSettings {
        settings: ProjectSettings,
    },
    /// Title and event date (ADR-0014).
    SetProjectInfo {
        title: String,
        event_date_ms: Option<i64>,
    },
    /// Inserts text items so that each ends up at its index (ascending).
    InsertTexts {
        entries: Vec<(usize, TextItem)>,
    },
    /// Removes the text items at these indices.
    RemoveTexts {
        indices: Vec<usize>,
    },
    /// Replaces text items in place (move, resize, restyle, retime, edit).
    /// One undo step for any number of items.
    SetTexts {
        entries: Vec<(usize, TextItem)>,
    },
    /// Sets the background of title cards.
    SetTitleBackground {
        indices: Vec<usize>,
        background: TitleBackground,
    },
    /// Replaces the music track (songs and their settings). `media` is
    /// merged into the project's media table first.
    SetMusic {
        music: Music,
        media: Vec<MediaRef>,
    },
    /// Replays several commands as one undo step.
    Batch {
        commands: Vec<Command>,
    },
    /// Restores per-clip values (inverse of the bulk setters).
    RestoreClips {
        entries: Vec<(usize, Clip)>,
    },
    /// Sets where clips sit relative to the clip before (`Clip::offset`;
    /// `None` attaches them with their transition: "Remove gaps").
    SetOffsets {
        entries: Vec<(usize, Option<Ticks>)>,
    },
    /// Replaces media references with fresher copies of themselves (same
    /// ids): the library fixed a capture date or a rotation.
    UpdateMedia {
        refs: Vec<MediaRef>,
    },
    /// Replaces what a collage clip shows: layout, which picture sits in
    /// which cell, background and spacing. The duration is shortened to
    /// the shortest video if needed.
    SetCollage {
        index: usize,
        collage: Collage,
    },
    /// Replaces clips with edited versions of themselves (same ids): the
    /// result of an in-place trim or move, which changes lengths and gaps
    /// of neighbouring clips together. Rejected if the project would be
    /// invalid.
    UpdateClips {
        entries: Vec<(usize, Clip)>,
    },
}

impl Command {
    #[must_use]
    pub fn label(&self) -> CommandLabel {
        match self {
            Command::InsertClips { .. } => CommandLabel::Insert,
            Command::RemoveClips { .. } => CommandLabel::Remove,
            Command::Reorder { .. } => CommandLabel::Reorder,
            Command::SetPhotoDuration { .. } => CommandLabel::Duration,
            Command::SetTrim { .. } | Command::SetOffsets { .. } | Command::UpdateClips { .. } => {
                CommandLabel::Trim
            }
            Command::SetFit { .. } | Command::RestoreClips { .. } => CommandLabel::Fit,
            // Library fixes (rotation, date, crop area) arrive as `UpdateMedia`.
            Command::SetRotate { .. } | Command::UpdateMedia { .. } => CommandLabel::Rotate,
            Command::SetTransition { .. } | Command::SetTransitionEach { .. } => {
                CommandLabel::Transition
            }
            Command::SetMuted { .. } | Command::SetVolume { .. } => CommandLabel::Mute,
            Command::SetMotion { .. } | Command::SetMotionEach { .. } => CommandLabel::Motion,
            Command::SetTransform { .. } => CommandLabel::Transform,
            Command::SetSettings { .. } | Command::SetProjectInfo { .. } => CommandLabel::Settings,
            Command::SetMusic { .. } => CommandLabel::Music,
            Command::InsertTexts { .. }
            | Command::RemoveTexts { .. }
            | Command::SetTexts { .. } => CommandLabel::Text,
            Command::SetTitleBackground { .. } => CommandLabel::Title,
            Command::SetCollage { .. } => CommandLabel::Collage,
            Command::Batch { commands } => commands
                .first()
                .map_or(CommandLabel::Settings, Command::label),
        }
    }

    /// Builds a `Reorder` that moves `indices` (any order) so that they sit,
    /// in their current relative order, before the clip currently at `to`
    /// (`to == len` appends). Returns `None` if nothing would change.
    #[must_use]
    pub fn move_clips(len: usize, indices: &[usize], to: usize) -> Option<Command> {
        let moving: BTreeSet<usize> = indices.iter().copied().filter(|i| *i < len).collect();
        if moving.is_empty() || to > len {
            return None;
        }
        let staying: Vec<usize> = (0..len).filter(|i| !moving.contains(i)).collect();
        // Position in `staying` where the moved block goes: number of
        // staying clips originally before `to`.
        let split = staying.iter().filter(|i| **i < to).count();
        let mut order: Vec<usize> = Vec::with_capacity(len);
        order.extend_from_slice(&staying[..split]);
        order.extend(moving.iter().copied());
        order.extend_from_slice(&staying[split..]);
        if order.iter().enumerate().all(|(i, o)| i == *o) {
            None
        } else {
            Some(Command::Reorder { order })
        }
    }

    /// Applies the command, returning its inverse. Texts anchored to clips
    /// follow their clips afterwards (in the same undo step: the inverse
    /// puts them back).
    pub fn apply(self, project: &mut Project) -> Result<Command, CommandError> {
        let inverse = self.apply_step(project)?;
        let moved = project.follow_text_anchors();
        if moved.is_empty() {
            Ok(inverse)
        } else {
            Ok(Command::Batch {
                commands: vec![inverse, Command::SetTexts { entries: moved }],
            })
        }
    }

    /// Applies the command alone (texts not followed yet).
    fn apply_step(self, project: &mut Project) -> Result<Command, CommandError> {
        match self {
            Command::InsertClips { entries, media } => {
                let mut sorted = entries;
                sorted.sort_by_key(|(i, _)| *i);
                for m in media {
                    project.media.insert(m.id, m);
                }
                for (_, clip) in &sorted {
                    if clip
                        .media_ids()
                        .iter()
                        .any(|id| !project.media.contains_key(id))
                    {
                        return Err(CommandError::UnknownMedia);
                    }
                    check_clip(clip)?;
                    if let Some(collage) = clip.as_collage() {
                        check_collage(project, collage)?;
                        if project
                            .collage_limit(clip)
                            .is_some_and(|limit| clip.duration() > limit)
                        {
                            return Err(CommandError::InvalidCollage(
                                "longer than its shortest video",
                            ));
                        }
                    }
                }
                let mut indices = Vec::with_capacity(sorted.len());
                for (i, clip) in sorted {
                    if i > project.clips.len() {
                        return Err(CommandError::IndexOutOfRange {
                            index: i,
                            len: project.clips.len(),
                        });
                    }
                    project.clips.insert(i, clip);
                    indices.push(i);
                }
                Ok(Command::RemoveClips { indices })
            }
            Command::RemoveClips { indices } => {
                let indices = unique_sorted(&indices, project.clips.len())?;
                let mut removed = Vec::with_capacity(indices.len());
                for &i in indices.iter().rev() {
                    removed.push((i, project.clips.remove(i)));
                }
                removed.reverse();
                Ok(Command::InsertClips {
                    entries: removed,
                    media: Vec::new(),
                })
            }
            Command::Reorder { order } => {
                let len = project.clips.len();
                if order.len() != len {
                    return Err(CommandError::BadPermutation);
                }
                let mut seen = vec![false; len];
                for &o in &order {
                    if o >= len || seen[o] {
                        return Err(CommandError::BadPermutation);
                    }
                    seen[o] = true;
                }
                let old = std::mem::take(&mut project.clips);
                let mut slots: Vec<Option<Clip>> = old.into_iter().map(Some).collect();
                project.clips = order
                    .iter()
                    .map(|&o| slots[o].take().unwrap_or_else(unreachable_clip))
                    .collect();
                let mut inverse = vec![0; len];
                for (new_i, &old_i) in order.iter().enumerate() {
                    inverse[old_i] = new_i;
                }
                Ok(Command::Reorder { order: inverse })
            }
            Command::SetPhotoDuration { indices, duration } => {
                if duration <= Ticks::ZERO {
                    return Err(CommandError::NonPositiveDuration);
                }
                let indices = unique_sorted(&indices, project.clips.len())?;
                for &i in &indices {
                    if !project.clips[i].is_still() {
                        return Err(CommandError::NotApplicable {
                            index: i,
                            reason: "not a photo or title",
                        });
                    }
                }
                let before = snapshot(project, &indices);
                for &i in &indices {
                    // A collage with videos lasts at most its shortest video.
                    let limit = project.collage_limit(&project.clips[i]);
                    let d = limit.map_or(duration, |l| duration.min(l));
                    project.clips[i].set_still_duration(d);
                }
                Ok(Command::RestoreClips { entries: before })
            }
            Command::SetTrim {
                index,
                in_point,
                out_point,
            } => {
                let len = project.clips.len();
                if index >= len {
                    return Err(CommandError::IndexOutOfRange { index, len });
                }
                if in_point < Ticks::ZERO || out_point <= in_point {
                    return Err(CommandError::InvalidTrim);
                }
                let clip = &project.clips[index];
                if !clip.is_video() {
                    return Err(CommandError::NotApplicable {
                        index,
                        reason: "not a video",
                    });
                }
                if let Some(natural) = project.media.get(&clip.media).and_then(|m| m.duration)
                    && out_point > natural
                {
                    return Err(CommandError::InvalidTrim);
                }
                let before = snapshot(project, &[index]);
                project.clips[index].source = ClipSource::Video {
                    in_point,
                    out_point,
                };
                Ok(Command::RestoreClips { entries: before })
            }
            Command::SetFit { indices, fit } => set_field(project, &indices, |c| c.fit = fit),
            Command::SetRotate { indices, rotate } => {
                set_field(project, &indices, |c| c.rotate = rotate)
            }
            Command::SetTransition {
                indices,
                transition,
            } => {
                if transition.duration < Ticks::ZERO {
                    return Err(CommandError::NonPositiveDuration);
                }
                // Clips that touch or overlap their neighbour attach again,
                // so the new time is the overlap; clips after a gap stay.
                set_field(project, &indices, |c| {
                    c.transition_in = transition;
                    if c.offset.is_some_and(|o| o <= Ticks::ZERO) {
                        c.offset = None;
                    }
                })
            }
            Command::SetMuted { indices, muted } => {
                set_field(project, &indices, |c| c.muted = muted)
            }
            Command::SetVolume { indices, percent } => set_field(project, &indices, |c| {
                c.volume_percent = percent.min(crate::project::MAX_VOLUME_PERCENT);
            }),
            Command::SetMotion { indices, motion } => {
                let indices = unique_sorted(&indices, project.clips.len())?;
                require_photos(project, &indices)?;
                set_field(project, &indices, |c| c.motion = motion)
            }
            Command::SetTransitionEach { entries } => {
                if entries.iter().any(|(_, t)| t.duration < Ticks::ZERO) {
                    return Err(CommandError::NonPositiveDuration);
                }
                set_each(project, &entries, |c, t| c.transition_in = *t)
            }
            Command::SetMotionEach { entries } => {
                let indices: Vec<usize> = entries.iter().map(|(i, _)| *i).collect();
                let indices = unique_sorted(&indices, project.clips.len())?;
                require_photos(project, &indices)?;
                set_each(project, &entries, |c, m| c.motion = *m)
            }
            Command::SetTransform { entries } => {
                let indices: Vec<usize> = entries.iter().map(|(i, _)| *i).collect();
                let indices = unique_sorted(&indices, project.clips.len())?;
                require_photos(project, &indices)?;
                if entries.iter().any(|(_, t)| !t.is_valid()) {
                    return Err(CommandError::InvalidTransform);
                }
                let before = entries
                    .iter()
                    .map(|(i, _)| (*i, project.clips[*i].transform))
                    .collect();
                for (i, t) in &entries {
                    project.clips[*i].transform = *t;
                }
                Ok(Command::SetTransform { entries: before })
            }
            Command::SetSettings { settings } => {
                let before = std::mem::replace(&mut project.settings, settings);
                Ok(Command::SetSettings { settings: before })
            }
            Command::SetProjectInfo {
                title,
                event_date_ms,
            } => {
                let title = std::mem::replace(&mut project.name, title.trim().to_owned());
                let event_date_ms = std::mem::replace(&mut project.event_date_ms, event_date_ms);
                Ok(Command::SetProjectInfo {
                    title,
                    event_date_ms,
                })
            }
            Command::InsertTexts { entries } => {
                let mut sorted = anchored(project, entries);
                sorted.sort_by_key(|(i, _)| *i);
                for (_, t) in &sorted {
                    t.validate().map_err(CommandError::InvalidText)?;
                }
                let mut indices = Vec::with_capacity(sorted.len());
                for (i, t) in sorted {
                    if i > project.texts.len() {
                        // Roll back what was inserted so far.
                        for &j in indices.iter().rev() {
                            project.texts.remove(j);
                        }
                        return Err(CommandError::IndexOutOfRange {
                            index: i,
                            len: project.texts.len(),
                        });
                    }
                    project.texts.insert(i, t);
                    indices.push(i);
                }
                if let Err(e) = project.validate_texts() {
                    for &j in indices.iter().rev() {
                        project.texts.remove(j);
                    }
                    return Err(CommandError::InvalidText(e));
                }
                Ok(Command::RemoveTexts { indices })
            }
            Command::RemoveTexts { indices } => {
                let indices = unique_sorted(&indices, project.texts.len())?;
                let mut removed = Vec::with_capacity(indices.len());
                for &i in indices.iter().rev() {
                    removed.push((i, project.texts.remove(i)));
                }
                removed.reverse();
                Ok(Command::InsertTexts { entries: removed })
            }
            Command::SetTexts { entries } => {
                let entries = anchored(project, entries);
                let indices: Vec<usize> = entries.iter().map(|(i, _)| *i).collect();
                let indices = unique_sorted(&indices, project.texts.len())?;
                for (_, t) in &entries {
                    t.validate().map_err(CommandError::InvalidText)?;
                }
                let before: Vec<(usize, TextItem)> = indices
                    .iter()
                    .map(|&i| (i, project.texts[i].clone()))
                    .collect();
                for (i, t) in entries {
                    project.texts[i] = t;
                }
                if let Err(e) = project.validate_texts() {
                    for (i, t) in before {
                        project.texts[i] = t;
                    }
                    return Err(CommandError::InvalidText(e));
                }
                Ok(Command::SetTexts { entries: before })
            }

            Command::SetTitleBackground {
                indices,
                background,
            } => {
                let indices = unique_sorted(&indices, project.clips.len())?;
                for &i in &indices {
                    if !project.clips[i].is_title() {
                        return Err(CommandError::NotApplicable {
                            index: i,
                            reason: "not a title card",
                        });
                    }
                }
                set_field(project, &indices, |c| {
                    if let ClipSource::Title { background: b, .. } = &mut c.source {
                        *b = background;
                    }
                })
            }
            Command::SetCollage { index, collage } => {
                let len = project.clips.len();
                if index >= len {
                    return Err(CommandError::IndexOutOfRange { index, len });
                }
                if !project.clips[index].is_collage() {
                    return Err(CommandError::NotApplicable {
                        index,
                        reason: "not a collage",
                    });
                }
                check_collage(project, &collage)?;
                let before = snapshot(project, &[index]);
                let clip = &mut project.clips[index];
                let duration = clip.duration();
                clip.source = ClipSource::Collage { duration, collage };
                if let Some(limit) = project.collage_limit(&project.clips[index])
                    && duration > limit
                {
                    project.clips[index].set_still_duration(limit);
                }
                Ok(Command::RestoreClips { entries: before })
            }
            Command::SetMusic { music, media } => {
                for m in media {
                    project.media.insert(m.id, m);
                }
                let before = std::mem::replace(&mut project.music, music);
                if let Err(e) = project.validate_music() {
                    project.music = before;
                    return Err(CommandError::InvalidMusic(e));
                }
                Ok(Command::SetMusic {
                    music: before,
                    media: Vec::new(),
                })
            }
            Command::Batch { commands } => {
                let mut inverses = Vec::with_capacity(commands.len());
                for cmd in commands {
                    match cmd.apply_step(project) {
                        Ok(inv) => inverses.push(inv),
                        Err(e) => {
                            // Roll back what was applied so far.
                            for inv in inverses.into_iter().rev() {
                                let _ = inv.apply_step(project);
                            }
                            return Err(e);
                        }
                    }
                }
                inverses.reverse();
                Ok(Command::Batch { commands: inverses })
            }
            Command::SetOffsets { entries } => {
                let len = project.clips.len();
                let indices: Vec<usize> = entries.iter().map(|(i, _)| *i).collect();
                let indices = unique_sorted(&indices, len)?;
                if entries.iter().any(|(_, o)| !offset_in_span(*o)) {
                    return Err(CommandError::NonPositiveDuration);
                }
                let before = snapshot(project, &indices);
                for (i, offset) in entries {
                    project.clips[i].offset = offset;
                }
                Ok(Command::RestoreClips { entries: before })
            }
            Command::UpdateMedia { refs } => {
                let mut before = Vec::with_capacity(refs.len());
                for r in &refs {
                    let Some(old) = project.media.get(&r.id) else {
                        return Err(CommandError::UnknownMedia);
                    };
                    before.push(old.clone());
                }
                for r in refs {
                    project.media.insert(r.id, r);
                }
                // A file that got longer can make untrimmed songs stack
                // three deep (or shorter, cut a trim): the music follows in
                // the same step, so later music edits still validate.
                let music = project.music.clone();
                if crate::music::repair(project) {
                    return Ok(Command::Batch {
                        commands: vec![
                            Command::UpdateMedia { refs: before },
                            Command::SetMusic {
                                music,
                                media: Vec::new(),
                            },
                        ],
                    });
                }
                Ok(Command::UpdateMedia { refs: before })
            }
            Command::UpdateClips { entries } => {
                let len = project.clips.len();
                let indices: Vec<usize> = entries.iter().map(|(i, _)| *i).collect();
                let indices = unique_sorted(&indices, len)?;
                if entries.iter().any(|(i, c)| project.clips[*i].id != c.id) {
                    return Err(CommandError::NotApplicable {
                        index: entries[0].0,
                        reason: "a clip may only be replaced by an edited copy",
                    });
                }
                let before = snapshot(project, &indices);
                for (i, clip) in entries {
                    project.clips[i] = clip;
                }
                if let Err(reason) = project.validate() {
                    for (i, clip) in before {
                        project.clips[i] = clip;
                    }
                    let _ = reason;
                    return Err(CommandError::InvalidTrim);
                }
                Ok(Command::RestoreClips { entries: before })
            }
            Command::RestoreClips { entries } => {
                let len = project.clips.len();
                for (i, _) in &entries {
                    if *i >= len {
                        return Err(CommandError::IndexOutOfRange { index: *i, len });
                    }
                }
                let indices: Vec<usize> = entries.iter().map(|(i, _)| *i).collect();
                let before = snapshot(project, &indices);
                for (i, clip) in entries {
                    project.clips[i] = clip;
                }
                Ok(Command::RestoreClips { entries: before })
            }
        }
    }
}

/// Texts without an anchor get one from where they sit now (new texts, and
/// texts moved in time: moving a text anchors it anew).
fn anchored(project: &Project, entries: Vec<(usize, TextItem)>) -> Vec<(usize, TextItem)> {
    entries
        .into_iter()
        .map(|(i, mut t)| {
            if t.anchor.is_none() {
                t.anchor = project.text_anchor(t.start, t.end());
            }
            (i, t)
        })
        .collect()
}

fn unreachable_clip() -> Clip {
    // Only reachable if the permutation check above is wrong.
    Clip::photo(crate::ids::MediaId::new(), Ticks::SECOND)
}

/// A collage fills its layout with 2–6 known photos or videos.
pub(crate) fn check_collage(project: &Project, collage: &Collage) -> Result<(), CommandError> {
    if !collage.is_complete() {
        return Err(CommandError::InvalidCollage(
            "the pictures do not fill the layout",
        ));
    }
    for id in &collage.slots {
        match project.media.get(id).map(|m| m.kind) {
            Some(crate::project::RefKind::Photo | crate::project::RefKind::Video) => {}
            Some(crate::project::RefKind::Audio) => {
                return Err(CommandError::InvalidCollage("a song cannot be a picture"));
            }
            None => return Err(CommandError::UnknownMedia),
        }
    }
    if collage.framing.len() > collage.slots.len() {
        return Err(CommandError::InvalidCollage("more framing than cells"));
    }
    if collage.framing.last().is_some_and(|f| f.is_plain()) {
        return Err(CommandError::InvalidCollage("untrimmed framing"));
    }
    for (f, id) in collage.framing.iter().zip(&collage.slots) {
        if !f.transform.is_valid() {
            return Err(CommandError::InvalidCollage("invalid cell transform"));
        }
        let is_video =
            project.media.get(id).map(|m| m.kind) == Some(crate::project::RefKind::Video);
        if is_video && !f.transform.is_identity() {
            return Err(CommandError::InvalidCollage(
                "a video cell can only be turned",
            ));
        }
    }
    Ok(())
}

fn check_clip(clip: &Clip) -> Result<(), CommandError> {
    match clip.source {
        ClipSource::Photo { duration }
        | ClipSource::Title { duration, .. }
        | ClipSource::Collage { duration, .. }
            if duration <= Ticks::ZERO =>
        {
            Err(CommandError::NonPositiveDuration)
        }
        ClipSource::Video {
            in_point,
            out_point,
        } if in_point < Ticks::ZERO || out_point <= in_point => Err(CommandError::InvalidTrim),
        _ => Ok(()),
    }
}

fn unique_sorted(indices: &[usize], len: usize) -> Result<Vec<usize>, CommandError> {
    let mut out: Vec<usize> = indices.to_vec();
    out.sort_unstable();
    for w in out.windows(2) {
        if w[0] == w[1] {
            return Err(CommandError::DuplicateIndex(w[0]));
        }
    }
    if let Some(&max) = out.last()
        && max >= len
    {
        return Err(CommandError::IndexOutOfRange { index: max, len });
    }
    Ok(out)
}

fn snapshot(project: &Project, indices: &[usize]) -> Vec<(usize, Clip)> {
    indices
        .iter()
        .map(|&i| (i, project.clips[i].clone()))
        .collect()
}

fn require_photos(project: &Project, indices: &[usize]) -> Result<(), CommandError> {
    for &i in indices {
        if !project.clips[i].is_photo() {
            return Err(CommandError::NotApplicable {
                index: i,
                reason: "not a photo",
            });
        }
    }
    Ok(())
}

/// Applies a per-clip value; the inverse restores the previous clips.
fn set_each<T>(
    project: &mut Project,
    entries: &[(usize, T)],
    f: impl Fn(&mut Clip, &T),
) -> Result<Command, CommandError> {
    let indices: Vec<usize> = entries.iter().map(|(i, _)| *i).collect();
    let indices = unique_sorted(&indices, project.clips.len())?;
    let before = snapshot(project, &indices);
    for (i, v) in entries {
        f(&mut project.clips[*i], v);
    }
    Ok(Command::RestoreClips { entries: before })
}

/// Offsets may be negative (overlap); their size is bounded like a span.
pub(crate) fn offset_in_span(offset: Option<Ticks>) -> bool {
    offset.is_none_or(|o| {
        o.flicks()
            .checked_abs()
            .is_some_and(|a| Ticks::from_flicks(a).in_span())
    })
}

fn set_field(
    project: &mut Project,
    indices: &[usize],
    f: impl Fn(&mut Clip),
) -> Result<Command, CommandError> {
    let indices = unique_sorted(indices, project.clips.len())?;
    let before = snapshot(project, &indices);
    for &i in &indices {
        f(&mut project.clips[i]);
    }
    Ok(Command::RestoreClips { entries: before })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_are_set_and_undone_in_one_step() {
        let mut p = project_with(3); // 1 s, 2 s, 3 s
        let inv = Command::SetOffsets {
            entries: vec![(1, Some(Ticks::SECOND)), (2, Some(Ticks::from_seconds(2)))],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[1].offset, Some(Ticks::SECOND));
        assert_eq!(
            crate::timeline::total_duration(&p.clips),
            Ticks::from_seconds(9)
        );
        inv.apply(&mut p).unwrap();
        assert!(p.clips.iter().all(|c| c.offset.is_none()));
        assert!(
            Command::SetOffsets {
                entries: vec![(9, None)]
            }
            .apply(&mut p)
            .is_err()
        );
    }

    #[test]
    fn project_info_is_set_trimmed_and_undone() {
        let mut p = Project::new();
        let inv = Command::SetProjectInfo {
            title: "  Italy 2026 ".into(),
            event_date_ms: Some(5),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.name, "Italy 2026");
        assert_eq!(p.event_date_ms, Some(5));
        inv.apply(&mut p).unwrap();
        assert_eq!(p.name, "");
        assert_eq!(p.event_date_ms, None);
    }

    #[test]
    fn media_fixes_apply_to_the_project_in_one_step_and_undo() {
        let mut p = project_with(1);
        let id = p.clips[0].media;
        let mut fixed = p.media[&id].clone();
        fixed.rotate = Quarter::Cw90;
        fixed.captured_at_ms = Some(5);
        let inv = Command::UpdateMedia {
            refs: vec![fixed.clone()],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clip_rotation(&p.clips[0]), Quarter::Cw90);
        p.clips[0].rotate = Quarter::Cw270;
        assert_eq!(p.clip_rotation(&p.clips[0]), Quarter::None, "turns add up");
        inv.apply(&mut p).unwrap();
        assert_eq!(p.media[&id].rotate, Quarter::None);
        assert_eq!(p.media[&id].captured_at_ms, None);
        let stranger = MediaRef {
            id: MediaId::new(),
            ..fixed
        };
        assert!(
            Command::UpdateMedia {
                refs: vec![stranger]
            }
            .apply(&mut p)
            .is_err()
        );
    }

    #[test]
    fn a_new_transition_reattaches_touching_clips_and_keeps_gaps() {
        let mut p = project_with(3);
        p.clips[1].offset = Some(Ticks::ZERO);
        p.clips[2].offset = Some(Ticks::SECOND);
        let t = Transition {
            kind: TransitionKind::CrossDissolve,
            duration: Ticks::from_millis(400),
        };
        Command::SetTransition {
            indices: vec![1, 2],
            transition: t,
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[1].offset, None);
        assert_eq!(p.clips[2].offset, Some(Ticks::SECOND));
    }

    #[test]
    fn update_clips_replaces_edited_copies_only_and_keeps_the_project_valid() {
        let mut p = project_with(2); // 1 s, 2 s
        let mut edited = p.clips[0].clone();
        edited.offset = Some(Ticks::SECOND);
        edited.source = ClipSource::Photo {
            duration: Ticks::from_seconds(5),
        };
        let inv = Command::UpdateClips {
            entries: vec![(0, edited)],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].duration(), Ticks::from_seconds(5));
        inv.apply(&mut p).unwrap();
        assert_eq!(p.clips[0].duration(), Ticks::SECOND);
        // Another clip's id, or an invalid result, is refused and changes nothing.
        let stranger = Clip::photo(p.clips[0].media, Ticks::SECOND);
        assert!(
            Command::UpdateClips {
                entries: vec![(0, stranger)]
            }
            .apply(&mut p)
            .is_err()
        );
        let mut broken = p.clips[1].clone();
        broken.source = ClipSource::Photo {
            duration: Ticks::ZERO,
        };
        assert!(
            Command::UpdateClips {
                entries: vec![(1, broken)]
            }
            .apply(&mut p)
            .is_err()
        );
        assert_eq!(p.clips[1].duration(), Ticks::from_seconds(2));
    }
    use crate::ids::MediaId;
    use crate::project::{RefKind, TransitionKind};

    fn media_ref(kind: RefKind, duration: Option<Ticks>) -> MediaRef {
        MediaRef {
            pixel_size: Some((100, 50)),
            duration,
            ..MediaRef::new(MediaId::new(), kind, "/p")
        }
    }

    fn project_with(n: usize) -> Project {
        let mut p = Project::new();
        let m = media_ref(RefKind::Photo, None);
        let entries = (0..n)
            .map(|i| (i, Clip::photo(m.id, Ticks::from_seconds(i as i64 + 1))))
            .collect();
        Command::InsertClips {
            entries,
            media: vec![m],
        }
        .apply(&mut p)
        .unwrap();
        p
    }

    fn durations(p: &Project) -> Vec<i64> {
        p.clips
            .iter()
            .map(|c| c.duration().flicks() / crate::time::FLICKS_PER_SECOND)
            .collect()
    }

    #[test]
    fn insert_then_inverse_restores() {
        let mut p = Project::new();
        let original = p.clone();
        let m = media_ref(RefKind::Photo, None);
        let inv = Command::InsertClips {
            entries: vec![
                (0, Clip::photo(m.id, Ticks::SECOND)),
                (1, Clip::photo(m.id, Ticks::SECOND)),
            ],
            media: vec![m],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips.len(), 2);
        assert_eq!(
            inv,
            Command::RemoveClips {
                indices: vec![0, 1]
            }
        );
        inv.apply(&mut p).unwrap();
        p.prune_media();
        assert_eq!(p, original);
    }

    #[test]
    fn insert_rejects_unknown_media_and_bad_clips() {
        let mut p = Project::new();
        let err = Command::InsertClips {
            entries: vec![(0, Clip::photo(MediaId::new(), Ticks::SECOND))],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap_err();
        assert_eq!(err, CommandError::UnknownMedia);
        let m = media_ref(RefKind::Photo, None);
        let err = Command::InsertClips {
            entries: vec![(0, Clip::photo(m.id, Ticks::ZERO))],
            media: vec![m],
        }
        .apply(&mut p)
        .unwrap_err();
        assert_eq!(err, CommandError::NonPositiveDuration);
        assert!(p.clips.is_empty());
    }

    #[test]
    fn remove_non_contiguous_and_undo() {
        let mut p = project_with(5);
        let before = p.clone();
        let inv = Command::RemoveClips {
            indices: vec![3, 0, 4],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(durations(&p), [2, 3]);
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        assert_eq!(
            Command::RemoveClips { indices: vec![9] }
                .apply(&mut p)
                .unwrap_err(),
            CommandError::IndexOutOfRange { index: 9, len: 5 }
        );
        assert_eq!(
            Command::RemoveClips {
                indices: vec![1, 1]
            }
            .apply(&mut p)
            .unwrap_err(),
            CommandError::DuplicateIndex(1)
        );
    }

    #[test]
    fn reorder_and_inverse() {
        let mut p = project_with(4);
        let before = p.clone();
        let inv = Command::Reorder {
            order: vec![3, 1, 0, 2],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(durations(&p), [4, 2, 1, 3]);
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        assert_eq!(
            Command::Reorder {
                order: vec![0, 0, 1, 2]
            }
            .apply(&mut p)
            .unwrap_err(),
            CommandError::BadPermutation
        );
        assert_eq!(
            Command::Reorder { order: vec![0] }
                .apply(&mut p)
                .unwrap_err(),
            CommandError::BadPermutation
        );
    }

    #[test]
    fn move_clips_builds_the_right_permutation() {
        // [0 1 2 3 4], move {1,3} before 0 -> [1 3 0 2 4]
        assert_eq!(
            Command::move_clips(5, &[3, 1], 0),
            Some(Command::Reorder {
                order: vec![1, 3, 0, 2, 4]
            })
        );
        // move {0} to end -> [1 2 3 4 0]
        assert_eq!(
            Command::move_clips(5, &[0], 5),
            Some(Command::Reorder {
                order: vec![1, 2, 3, 4, 0]
            })
        );
        // move {1,2} before 3 (i.e. no change)
        assert_eq!(Command::move_clips(5, &[1, 2], 3), None);
        // move {1,2} before 4 -> [0 3 1 2 4]
        assert_eq!(
            Command::move_clips(5, &[1, 2], 4),
            Some(Command::Reorder {
                order: vec![0, 3, 1, 2, 4]
            })
        );
        assert_eq!(Command::move_clips(5, &[], 0), None);
        assert_eq!(Command::move_clips(5, &[1], 6), None);
    }

    #[test]
    fn bulk_duration_is_one_step_and_undoes_exactly() {
        let mut p = project_with(4);
        let before = p.clone();
        let inv = Command::SetPhotoDuration {
            indices: vec![0, 2, 3],
            duration: Ticks::from_seconds(7),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(durations(&p), [7, 2, 7, 7]);
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        assert_eq!(
            Command::SetPhotoDuration {
                indices: vec![0],
                duration: Ticks::ZERO
            }
            .apply(&mut p)
            .unwrap_err(),
            CommandError::NonPositiveDuration
        );
    }

    #[test]
    fn video_trim_rules() {
        let mut p = Project::new();
        let m = media_ref(RefKind::Video, Some(Ticks::from_seconds(10)));
        let clip = Clip::video(m.id, Ticks::from_seconds(10));
        Command::InsertClips {
            entries: vec![(0, clip)],
            media: vec![m],
        }
        .apply(&mut p)
        .unwrap();
        let before = p.clone();
        let inv = Command::SetTrim {
            index: 0,
            in_point: Ticks::from_seconds(2),
            out_point: Ticks::from_seconds(5),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].duration(), Ticks::from_seconds(3));
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        assert_eq!(
            Command::SetTrim {
                index: 0,
                in_point: Ticks::from_seconds(2),
                out_point: Ticks::from_seconds(11)
            }
            .apply(&mut p)
            .unwrap_err(),
            CommandError::InvalidTrim
        );
        assert_eq!(
            Command::SetPhotoDuration {
                indices: vec![0],
                duration: Ticks::SECOND
            }
            .apply(&mut p)
            .unwrap_err(),
            CommandError::NotApplicable {
                index: 0,
                reason: "not a photo or title"
            }
        );
    }

    #[test]
    fn setters_and_settings_round_trip() {
        let mut p = project_with(3);
        let before = p.clone();
        let t = Transition {
            kind: TransitionKind::CrossDissolve,
            duration: Ticks::SECOND,
        };
        let inv = Command::Batch {
            commands: vec![
                Command::SetFit {
                    indices: vec![0, 1],
                    fit: Fit::Cover,
                },
                Command::SetRotate {
                    indices: vec![2],
                    rotate: Quarter::Cw90,
                },
                Command::SetTransition {
                    indices: vec![1, 2],
                    transition: t,
                },
                Command::SetMuted {
                    indices: vec![0],
                    muted: true,
                },
                Command::SetVolume {
                    indices: vec![1],
                    percent: 50,
                },
                Command::SetSettings {
                    settings: ProjectSettings {
                        default_photo_duration: Ticks::SECOND,
                        ..ProjectSettings::default()
                    },
                },
            ],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].fit, Fit::Cover);
        assert_eq!(p.clips[2].rotate, Quarter::Cw90);
        assert_eq!(p.clips[1].transition_in, t);
        assert!(p.clips[0].muted);
        assert_eq!(p.clips[0].gain(), 0.0);
        assert_eq!(p.clips[1].volume_percent, 50);
        assert!((p.clips[1].gain() - 0.5).abs() < 1e-6);
        assert_eq!(p.settings.default_photo_duration, Ticks::SECOND);
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
    }

    #[test]
    fn motion_commands_apply_to_photos_and_undo() {
        let mut p = project_with(3);
        let before = p.clone();
        let inv = Command::SetMotion {
            indices: vec![0, 2],
            motion: Motion::ZoomIn,
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].motion, Motion::ZoomIn);
        assert_eq!(p.clips[1].motion, Motion::None);
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        let inv = Command::SetMotionEach {
            entries: vec![(0, Motion::PanLeft), (1, Motion::PanUp)],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(
            (p.clips[0].motion, p.clips[1].motion),
            (Motion::PanLeft, Motion::PanUp)
        );
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
    }

    fn transform(zoom: u32, x: i32, angle: i32) -> Transform {
        Transform {
            zoom,
            x,
            angle,
            ..Transform::IDENTITY
        }
    }

    #[test]
    fn set_transform_sets_and_undoes() {
        let mut p = project_with(3);
        let before = p.clone();
        let a = transform(20_000, 100, 450);
        let b = transform(5_000, -200, -900);
        let inv = Command::SetTransform {
            entries: vec![(2, b), (0, a)],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].transform, a);
        assert_eq!(p.clips[1].transform, Transform::IDENTITY);
        assert_eq!(p.clips[2].transform, b);
        assert!(matches!(inv, Command::SetTransform { .. }));
        let redo = inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        assert!(matches!(redo, Command::SetTransform { .. }));
        redo.apply(&mut p).unwrap();
        assert_eq!(p.clips[2].transform, b);
    }

    #[test]
    fn set_transform_rejects_videos_titles_and_collages() {
        let mut p = Project::new();
        let m = media_ref(RefKind::Video, Some(Ticks::from_seconds(5)));
        let photos = [
            media_ref(RefKind::Photo, None),
            media_ref(RefKind::Photo, None),
        ];
        let collage = Collage {
            layout: crate::collage::CollageLayout::TwoSideBySide,
            slots: vec![photos[0].id, photos[1].id],
            background: TitleBackground::Black,
            spacing: Default::default(),
            framing: Vec::new(),
        };
        Command::InsertClips {
            entries: vec![
                (0, Clip::video(m.id, Ticks::from_seconds(5))),
                (
                    1,
                    Clip::title(TitleBackground::Black, Ticks::from_seconds(3)),
                ),
                (2, Clip::collage(collage, Ticks::from_seconds(3))),
            ],
            media: vec![m, photos[0].clone(), photos[1].clone()],
        }
        .apply(&mut p)
        .unwrap();
        let before = p.clone();
        for i in 0..3 {
            assert_eq!(
                Command::SetTransform {
                    entries: vec![(i, transform(20_000, 0, 0))]
                }
                .apply(&mut p)
                .unwrap_err(),
                CommandError::NotApplicable {
                    index: i,
                    reason: "not a photo"
                }
            );
            assert_eq!(p, before);
        }
    }

    #[test]
    fn set_transform_rejects_invalid_values() {
        let mut p = project_with(2);
        let before = p.clone();
        assert_eq!(
            Command::SetTransform {
                entries: vec![(0, transform(20_000, 0, 0)), (1, transform(0, 0, 0))]
            }
            .apply(&mut p)
            .unwrap_err(),
            CommandError::InvalidTransform
        );
        assert_eq!(p, before);
    }

    #[test]
    fn set_transform_label_is_transform() {
        assert_eq!(
            Command::SetTransform { entries: vec![] }.label(),
            CommandLabel::Transform
        );
    }

    #[test]
    fn motion_is_rejected_for_videos() {
        let mut p = Project::new();
        let m = media_ref(RefKind::Video, Some(Ticks::from_seconds(5)));
        Command::InsertClips {
            entries: vec![(0, Clip::video(m.id, Ticks::from_seconds(5)))],
            media: vec![m],
        }
        .apply(&mut p)
        .unwrap();
        let before = p.clone();
        assert_eq!(
            Command::SetMotion {
                indices: vec![0],
                motion: Motion::ZoomIn
            }
            .apply(&mut p)
            .unwrap_err(),
            CommandError::NotApplicable {
                index: 0,
                reason: "not a photo"
            }
        );
        assert!(
            Command::SetMotionEach {
                entries: vec![(0, Motion::ZoomIn)]
            }
            .apply(&mut p)
            .is_err()
        );
        assert_eq!(p, before);
    }

    #[test]
    fn transition_each_sets_individual_values_in_one_step() {
        let mut p = project_with(3);
        let before = p.clone();
        let a = Transition {
            kind: TransitionKind::WipeLeft,
            duration: Ticks::from_millis(500),
        };
        let b = Transition {
            kind: TransitionKind::Zoom,
            duration: Ticks::from_millis(800),
        };
        let inv = Command::SetTransitionEach {
            entries: vec![(1, a), (2, b)],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!((p.clips[1].transition_in, p.clips[2].transition_in), (a, b));
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        let bad = Transition {
            kind: TransitionKind::Zoom,
            duration: Ticks::from_flicks(-1),
        };
        assert!(
            Command::SetTransitionEach {
                entries: vec![(0, bad)]
            }
            .apply(&mut p)
            .is_err()
        );
        assert!(
            Command::SetTransitionEach {
                entries: vec![(0, a), (0, b)]
            }
            .apply(&mut p)
            .is_err(),
            "duplicate index"
        );
    }

    #[test]
    fn batch_rolls_back_on_failure() {
        let mut p = project_with(3);
        let before = p.clone();
        let err = Command::Batch {
            commands: vec![
                Command::SetFit {
                    indices: vec![0],
                    fit: Fit::Cover,
                },
                Command::RemoveClips { indices: vec![42] },
            ],
        }
        .apply(&mut p)
        .unwrap_err();
        assert!(matches!(err, CommandError::IndexOutOfRange { .. }));
        assert_eq!(p, before);
    }

    #[test]
    fn title_cards_need_no_media_and_take_a_duration() {
        use crate::project::TitleBackground;
        let mut p = project_with(2);
        let title = Clip::title(TitleBackground::Blue, Ticks::from_seconds(3));
        Command::InsertClips {
            entries: vec![(0, title)],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        assert!(p.validate().is_ok());
        assert!(p.clips[0].is_title() && p.clips[0].is_still());
        Command::SetPhotoDuration {
            indices: vec![0, 1],
            duration: Ticks::from_seconds(5),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(durations(&p), vec![5, 5, 2]);
        assert!(matches!(
            p.clips[0].source,
            ClipSource::Title {
                background: TitleBackground::Blue,
                ..
            }
        ));
        // Background: titles only, undoable.
        let inv = Command::SetTitleBackground {
            indices: vec![0],
            background: TitleBackground::White,
        }
        .apply(&mut p)
        .unwrap();
        assert!(matches!(
            p.clips[0].source,
            ClipSource::Title {
                background: TitleBackground::White,
                ..
            }
        ));
        inv.apply(&mut p).unwrap();
        assert!(matches!(
            p.clips[0].source,
            ClipSource::Title {
                background: TitleBackground::Blue,
                ..
            }
        ));
        assert!(
            Command::SetTitleBackground {
                indices: vec![1],
                background: TitleBackground::Red,
            }
            .apply(&mut p)
            .is_err()
        );
        // Motion stays photo-only.
        assert!(
            Command::SetMotion {
                indices: vec![0],
                motion: Motion::ZoomIn,
            }
            .apply(&mut p)
            .is_err()
        );
    }

    #[test]
    fn texts_insert_edit_remove_and_undo() {
        use crate::text::{TextItem, TextMotion};
        let mut p = project_with(2);
        let original = p.clone();
        let a = TextItem::new("Rome", Ticks::ZERO, Ticks::from_seconds(2));
        let b = TextItem::new("Paris", Ticks::SECOND, Ticks::from_seconds(2));
        let undo_insert = Command::InsertTexts {
            entries: vec![(0, a.clone()), (1, b.clone())],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.texts.len(), 2);
        let mut moved = p.texts[1].clone();
        moved.x = 2_000;
        moved.enter.kind = TextMotion::SlideLeft;
        let undo_set = Command::SetTexts {
            entries: vec![(1, moved)],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.texts[1].x, 2_000);
        let undo_remove = Command::RemoveTexts { indices: vec![0] }
            .apply(&mut p)
            .unwrap();
        assert_eq!(p.texts.len(), 1);
        assert_eq!(p.texts[0].text, "Paris");
        undo_remove.apply(&mut p).unwrap();
        undo_set.apply(&mut p).unwrap();
        // The commands anchored the texts to the clips under them.
        let unanchored: Vec<TextItem> = p
            .texts
            .iter()
            .map(|t| TextItem {
                anchor: None,
                ..t.clone()
            })
            .collect();
        assert_eq!(unanchored, vec![a.clone(), b]);
        assert!(p.texts.iter().all(|t| t.anchor.is_some()));
        undo_insert.apply(&mut p).unwrap();
        assert_eq!(p, original);
        // Invalid items and duplicate ids are rejected without changes.
        let mut bad = a.clone();
        bad.duration = Ticks::ZERO;
        assert!(
            Command::InsertTexts {
                entries: vec![(0, bad)]
            }
            .apply(&mut p)
            .is_err()
        );
        Command::InsertTexts {
            entries: vec![(0, a.clone())],
        }
        .apply(&mut p)
        .unwrap();
        assert!(
            Command::InsertTexts {
                entries: vec![(1, a)]
            }
            .apply(&mut p)
            .is_err()
        );
        assert_eq!(p.texts.len(), 1);
    }

    /// Two photos and a 3 s video in the media table, no clips.
    fn collage_media(p: &mut Project) -> (MediaId, MediaId, MediaId) {
        let a = media_ref(RefKind::Photo, None);
        let b = media_ref(RefKind::Photo, None);
        let v = media_ref(RefKind::Video, Some(Ticks::from_seconds(3)));
        let ids = (a.id, b.id, v.id);
        for m in [a, b, v] {
            p.media.insert(m.id, m);
        }
        ids
    }

    fn collage_of(slots: Vec<MediaId>) -> Collage {
        use crate::collage::{CollageLayout, CollageSpacing};
        let layout = CollageLayout::for_count(slots.len())[0];
        Collage {
            layout,
            slots,
            background: TitleBackground::Black,
            spacing: CollageSpacing::Thin,
            framing: Vec::new(),
        }
    }

    #[test]
    fn collages_insert_validate_and_prune_like_other_clips() {
        let mut p = Project::new();
        let (a, b, v) = collage_media(&mut p);
        let clip = Clip::collage(collage_of(vec![a, b, v]), Ticks::from_seconds(2));
        assert_eq!(clip.media_ids(), vec![a, b, v]);
        assert!(clip.is_still() && clip.is_collage() && clip.uses(v));
        let inv = Command::InsertClips {
            entries: vec![(0, clip)],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        assert!(p.validate().is_ok(), "{:?}", p.validate());
        assert_eq!(p.collage_limit(&p.clips[0]), Some(Ticks::from_seconds(3)));
        assert!(p.clip_moves(&p.clips[0]));
        p.prune_media();
        assert_eq!(p.media.len(), 3, "collage pictures stay referenced");
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(back, p);
        inv.apply(&mut p).unwrap();
        p.prune_media();
        assert!(p.media.is_empty());
    }

    #[test]
    fn collages_are_rejected_when_incomplete_unknown_or_too_long() {
        let mut p = Project::new();
        let (a, b, v) = collage_media(&mut p);
        let mut short = collage_of(vec![a, b]);
        short.slots.pop();
        let song = media_ref(RefKind::Audio, Some(Ticks::SECOND));
        let song_id = song.id;
        p.media.insert(song.id, song);
        for (collage, secs) in [
            (short, 2),
            (collage_of(vec![a, MediaId::new()]), 2),
            (collage_of(vec![a, song_id]), 2),
            (collage_of(vec![a, v]), 4),
        ] {
            let clip = Clip::collage(collage.clone(), Ticks::from_seconds(secs));
            assert!(
                Command::InsertClips {
                    entries: vec![(0, clip)],
                    media: vec![],
                }
                .apply(&mut p)
                .is_err(),
                "{collage:?} {secs}"
            );
        }
        assert!(p.clips.is_empty());
    }

    #[test]
    fn collage_durations_stop_at_the_shortest_video() {
        let mut p = Project::new();
        let (a, b, v) = collage_media(&mut p);
        Command::InsertClips {
            entries: vec![
                (
                    0,
                    Clip::collage(collage_of(vec![a, v]), Ticks::from_seconds(2)),
                ),
                (
                    1,
                    Clip::collage(collage_of(vec![a, b]), Ticks::from_seconds(2)),
                ),
            ],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let inv = Command::SetPhotoDuration {
            indices: vec![0, 1],
            duration: Ticks::from_seconds(10),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].duration(), Ticks::from_seconds(3), "capped");
        assert_eq!(
            p.clips[1].duration(),
            Ticks::from_seconds(10),
            "photos only"
        );
        assert!(p.validate().is_ok());
        inv.apply(&mut p).unwrap();
        assert_eq!(p.clips[1].duration(), Ticks::from_seconds(2));
    }

    #[test]
    fn set_collage_swaps_cells_in_one_undoable_step() {
        let mut p = Project::new();
        let (a, b, v) = collage_media(&mut p);
        Command::InsertClips {
            entries: vec![(
                0,
                Clip::collage(collage_of(vec![a, b]), Ticks::from_seconds(5)),
            )],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let before = p.clone();
        let swapped = collage_of(vec![b, a]);
        let inv = Command::SetCollage {
            index: 0,
            collage: swapped.clone(),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].as_collage(), Some(&swapped));
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
        // Putting a 3 s video in shortens the 5 s collage.
        Command::SetCollage {
            index: 0,
            collage: collage_of(vec![v, a]),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.clips[0].duration(), Ticks::from_seconds(3));
        assert!(p.validate().is_ok());
        // A broken collage is refused.
        let mut broken = collage_of(vec![a, b]);
        broken.slots.pop();
        assert!(
            Command::SetCollage {
                index: 0,
                collage: broken,
            }
            .apply(&mut p)
            .is_err()
        );
    }

    #[test]
    fn cell_framing_is_checked_and_set_collage_undoes_it() {
        use crate::collage::CellFraming;
        let mut p = Project::new();
        let (a, _, v) = collage_media(&mut p);
        Command::InsertClips {
            entries: vec![(
                0,
                Clip::collage(collage_of(vec![a, v]), Ticks::from_seconds(2)),
            )],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let before = p.clone();
        let set = |p: &mut Project, c: Collage| {
            Command::SetCollage {
                index: 0,
                collage: c,
            }
            .apply(p)
        };
        let zoom = |z: u32| CellFraming {
            turn: Quarter::Cw270,
            transform: Transform {
                zoom: z,
                ..Transform::IDENTITY
            },
        };
        let mut c = collage_of(vec![a, v]);
        c.framing = vec![zoom(20_000); 3];
        assert_eq!(
            set(&mut p, c).unwrap_err(),
            CommandError::InvalidCollage("more framing than cells")
        );
        let mut c = collage_of(vec![a, v]);
        c.framing = vec![zoom(20_000), CellFraming::PLAIN];
        assert_eq!(
            set(&mut p, c).unwrap_err(),
            CommandError::InvalidCollage("untrimmed framing")
        );
        let mut c = collage_of(vec![a, v]);
        c.set_framing(0, zoom(1));
        assert_eq!(
            set(&mut p, c).unwrap_err(),
            CommandError::InvalidCollage("invalid cell transform")
        );
        let mut c = collage_of(vec![a, v]);
        c.set_framing(1, zoom(20_000));
        assert_eq!(
            set(&mut p, c).unwrap_err(),
            CommandError::InvalidCollage("a video cell can only be turned")
        );
        assert_eq!(p, before);
        let mut c = collage_of(vec![a, v]);
        c.set_framing(0, zoom(20_000));
        c.set_framing(
            1,
            CellFraming {
                turn: Quarter::Cw180,
                ..CellFraming::PLAIN
            },
        );
        let inv = set(&mut p, c.clone()).unwrap();
        assert_eq!(p.clips[0].as_collage(), Some(&c));
        inv.apply(&mut p).unwrap();
        assert_eq!(p, before);
    }

    /// Three photos of 1 s, 2 s, 3 s (starting at 0, 1 s, 3 s) and a text
    /// over the middle of the third one.
    fn captioned() -> Project {
        let mut p = project_with(3);
        let text = TextItem::new("Rome", Ticks::from_millis(3_500), Ticks::from_millis(1_000));
        Command::InsertTexts {
            entries: vec![(0, text)],
        }
        .apply(&mut p)
        .unwrap();
        p
    }

    #[test]
    fn a_new_text_anchors_to_the_clip_under_most_of_it() {
        let p = captioned();
        let a = p.texts[0].anchor.unwrap();
        assert_eq!(a.clip, p.clips[2].id);
        assert_eq!(a.offset, Ticks::from_millis(500));
        // Straddling two clips: the one it covers longer wins.
        let span = p.text_anchor(Ticks::from_millis(800), Ticks::from_millis(2_800));
        assert_eq!(span.unwrap().clip, p.clips[1].id);
        assert!(
            p.text_anchor(Ticks::from_seconds(99), Ticks::from_seconds(100))
                .is_none()
        );
    }

    #[test]
    fn texts_follow_their_clip_through_edits_and_undo_restores_them() {
        let mut p = captioned();
        let before = p.clone();
        // Removing the first clip moves the third one 1 s earlier.
        let undo = Command::RemoveClips { indices: vec![0] }
            .apply(&mut p)
            .unwrap();
        assert_eq!(
            p.texts[0].start,
            Ticks::from_millis(2_500),
            "the caption moved along"
        );
        undo.apply(&mut p).unwrap();
        assert_eq!(p, before, "one undo step puts clip and caption back");
        // Longer photos before it, a reorder, an inserted card: always with it.
        let mut p = before.clone();
        Command::SetPhotoDuration {
            indices: vec![0, 1],
            duration: Ticks::from_seconds(4),
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.texts[0].start, Ticks::from_millis(8_500));
        Command::Reorder {
            order: vec![2, 0, 1],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.texts[0].start, Ticks::from_millis(500));
        Command::InsertClips {
            entries: vec![(0, Clip::title(TitleBackground::Black, Ticks::SECOND))],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(p.texts[0].start, Ticks::from_millis(1_500));
        assert!(p.validate().is_ok());
    }

    #[test]
    fn a_moved_text_anchors_anew_and_a_removed_clip_leaves_it_in_place() {
        let mut p = captioned();
        // The app clears the anchor when it moves a text in time.
        let mut moved = p.texts[0].clone();
        moved.start = Ticks::from_millis(1_200);
        moved.anchor = None;
        Command::SetTexts {
            entries: vec![(0, moved)],
        }
        .apply(&mut p)
        .unwrap();
        let a = p.texts[0].anchor.unwrap();
        assert_eq!((a.clip, a.offset), (p.clips[1].id, Ticks::from_millis(200)));
        // Its clip removed: the text stays where it is (undo brings both back).
        let at = p.texts[0].start;
        let undo = Command::RemoveClips { indices: vec![1] }
            .apply(&mut p)
            .unwrap();
        assert_eq!(p.texts[0].start, at);
        undo.apply(&mut p).unwrap();
        assert_eq!(p.texts[0].anchor.unwrap().clip, p.clips[1].id);
    }

    #[test]
    fn texts_that_meet_in_a_lane_move_to_a_free_lane_and_undo_exactly() {
        let mut p = project_with(3);
        // One text on clip 0 (0–1 s) and one on clip 1 (1–3 s), lane 0.
        Command::InsertTexts {
            entries: vec![
                (0, TextItem::new("a", Ticks::ZERO, Ticks::from_millis(900))),
                (
                    1,
                    TextItem::new("b", Ticks::SECOND, Ticks::from_millis(900)),
                ),
            ],
        }
        .apply(&mut p)
        .unwrap();
        let before = p.clone();
        // Clip 0 goes: "a" stays, "b" moves onto its time and changes lane.
        let undo = Command::RemoveClips { indices: vec![0] }
            .apply(&mut p)
            .unwrap();
        let (a, b) = (&p.texts[0], &p.texts[1]);
        assert_eq!((a.start, b.start), (Ticks::ZERO, Ticks::ZERO));
        assert_ne!(a.lane, b.lane, "no overlap in one lane");
        undo.apply(&mut p).unwrap();
        assert_eq!(p, before);
    }

    #[test]
    fn colour_cards_and_texts_survive_a_save() {
        use crate::project::TitleBackground;
        use crate::text::TextItem;
        let mut p = project_with(1);
        Command::InsertClips {
            entries: vec![(1, Clip::title(TitleBackground::Red, Ticks::SECOND))],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let mut t = TextItem::new("Line one\nLine two", Ticks::ZERO, Ticks::SECOND);
        t.style.font = "Caveat".into();
        t.style.underline = true;
        t.style.background = Some([0, 0, 0, 128]);
        Command::InsertTexts {
            entries: vec![(0, t)],
        }
        .apply(&mut p)
        .unwrap();
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(back, p);
    }
}
