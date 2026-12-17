//! Collages in the editor (ADR-0015, ADR-0016,
//! docs/ux/decisions/collage-focus.md): making, filling, emptying and
//! splitting them, and the cell geometry the inspector and timeline draw.

use clipforge_core::collage::{CellRect, MAX_SLOTS, MIN_SLOTS};
use clipforge_core::timeline::placements;
use clipforge_core::{
    Clip, ClipId, Collage, CollageLayout, CollageSpacing, Command, MediaRef, Project, RefKind,
    Ticks,
};

use super::clips_for;

/// Width / height of the part of a picture that is drawn: its crop area when
/// set, else the whole picture (its library turn applied).
fn drawn_aspect(r: &MediaRef) -> f64 {
    match r.pixel_size {
        Some((w, h)) if w > 0 && h > 0 => {
            let (w, h) = if r.rotate.swaps_dimensions() {
                (h, w)
            } else {
                (w, h)
            };
            let (w, h) = (f64::from(w), f64::from(h));
            match r.crop {
                Some(a) => a.rotated(r.rotate).pixel_aspect(w, h),
                None => w / h,
            }
        }
        _ => 1.5,
    }
}

/// A new collage clip of `refs` (2–6 photos or videos): the layout and cell
/// order that crop least, the project's transition, and the photo duration,
/// or with videos the length of the shortest (so they play to its end).
#[must_use]
pub(crate) fn collage_clip(project: &Project, refs: &[MediaRef]) -> Option<Clip> {
    if !(MIN_SLOTS..=MAX_SLOTS).contains(&refs.len())
        || refs.iter().any(|r| r.kind == RefKind::Audio)
    {
        return None;
    }
    let aspects: Vec<f64> = refs.iter().map(drawn_aspect).collect();
    let (layout, order) = Collage::arrange(&aspects, project.settings.aspect.ratio())?;
    let shortest = refs
        .iter()
        .filter(|r| r.kind == RefKind::Video)
        .filter_map(|r| r.duration)
        .min();
    let collage = Collage {
        layout,
        slots: order.iter().map(|&i| refs[i].id).collect(),
        background: clipforge_core::project::TitleBackground::Black,
        spacing: CollageSpacing::Thin,
        framing: Vec::new(),
    };
    let mut clip = Clip::collage(
        collage,
        shortest.unwrap_or(project.settings.default_photo_duration),
    );
    clip.transition_in = project.settings.default_transition;
    Some(clip)
}

/// "Add collage": an empty collage (only its background) to fill by
/// dropping photos and videos on it; the project's photo duration and
/// transition.
#[must_use]
pub(crate) fn empty_collage(project: &Project) -> Clip {
    let collage = Collage {
        layout: CollageLayout::Empty,
        slots: Vec::new(),
        background: clipforge_core::project::TitleBackground::Black,
        spacing: CollageSpacing::Thin,
        framing: Vec::new(),
    };
    let mut clip = Clip::collage(collage, project.settings.default_photo_duration);
    clip.transition_in = project.settings.default_transition;
    clip
}

/// Where "Add collage" puts it: after the clip under the playhead, or at
/// the end.
#[must_use]
pub(crate) fn collage_insert_index(clips: &[Clip], playhead: Ticks) -> usize {
    placements(clips)
        .iter()
        .rposition(|p| p.start <= playhead && playhead < p.end)
        .map_or(clips.len(), |i| i + 1)
}

/// The collage's pictures replaced by `slots` (already in order), in the
/// layout that crops least for them; the layout stays when the count does.
/// `lookup` finds references not in the project yet (just dropped).
fn relayout(
    project: &Project,
    collage: &Collage,
    slots: Vec<clipforge_core::MediaId>,
    lookup: &[MediaRef],
) -> Option<Collage> {
    let aspects: Vec<f64> = slots
        .iter()
        .map(|id| {
            project
                .media
                .get(id)
                .or_else(|| lookup.iter().find(|r| r.id == *id))
                .map_or(1.5, drawn_aspect)
        })
        .collect();
    let layout = if slots.len() == collage.slots.len() {
        collage.layout
    } else {
        Collage::best_layout(&aspects, project.settings.aspect.ratio())?
    };
    Some(Collage {
        layout,
        slots,
        ..collage.clone()
    })
}

/// Photos and videos added to a collage before cell `at` (at the end with
/// `None`): the command (media merged first, then `SetCollage`) and how
/// many were left out (audio, pictures already in it, more than six).
#[must_use]
pub(crate) fn add_to_collage(
    project: &Project,
    index: usize,
    refs: &[MediaRef],
    at: Option<usize>,
) -> (Option<Command>, usize) {
    let Some(collage) = project.clips.get(index).and_then(Clip::as_collage) else {
        return (None, refs.len());
    };
    let mut slots = collage.slots.clone();
    let mut pos = at.unwrap_or(slots.len()).min(slots.len());
    let mut added = Vec::new();
    for r in refs {
        if r.kind == RefKind::Audio || slots.contains(&r.id) || slots.len() >= MAX_SLOTS {
            continue;
        }
        slots.insert(pos, r.id);
        pos += 1;
        added.push(r.clone());
    }
    let skipped = refs.len() - added.len();
    if added.is_empty() {
        return (None, skipped);
    }
    let Some(collage) = relayout(project, collage, slots, &added) else {
        return (None, refs.len());
    };
    let command = Command::Batch {
        commands: vec![
            Command::InsertClips {
                entries: Vec::new(),
                media: added,
            },
            Command::SetCollage { index, collage },
        ],
    };
    (Some(command), skipped)
}

/// The collage without the picture in cell `cell`, relaid out.
#[must_use]
pub(crate) fn remove_cell(project: &Project, collage: &Collage, cell: usize) -> Option<Collage> {
    if cell >= collage.slots.len() {
        return None;
    }
    let mut slots = collage.slots.clone();
    slots.remove(cell);
    relayout(project, collage, slots, &[])
}

/// Whether the clips at `indices` can become one collage: 2–6 photos or
/// videos.
#[must_use]
pub(crate) fn can_make_collage(project: &Project, indices: &[usize]) -> bool {
    (MIN_SLOTS..=MAX_SLOTS).contains(&indices.len())
        && indices.iter().all(|&i| {
            project
                .clips
                .get(i)
                .is_some_and(|c| c.is_photo() || c.is_video())
        })
}

/// "Make collage": the clips at `indices` become one collage at the place
/// of the first, keeping its transition and placement. One undo step.
/// Returns the command and the new clip's id (to select it).
#[must_use]
pub(crate) fn make_collage(project: &Project, indices: &[usize]) -> Option<(Command, ClipId)> {
    let mut indices = indices.to_vec();
    indices.sort_unstable();
    indices.dedup();
    if !can_make_collage(project, &indices) {
        return None;
    }
    let refs: Vec<MediaRef> = indices
        .iter()
        .map(|&i| project.media.get(&project.clips[i].media).cloned())
        .collect::<Option<_>>()?;
    let first = &project.clips[indices[0]];
    let mut clip = collage_clip(project, &refs)?;
    clip.transition_in = first.transition_in;
    clip.offset = first.offset;
    let id = clip.id;
    let at = indices[0];
    Some((
        Command::Batch {
            commands: vec![
                Command::RemoveClips { indices },
                Command::InsertClips {
                    entries: vec![(at, clip)],
                    media: Vec::new(),
                },
            ],
        },
        id,
    ))
}

/// "Split into clips": the collage at `index` becomes one clip per picture
/// in cell order, the first keeping its transition and placement.
#[must_use]
pub(crate) fn split_collage(project: &Project, index: usize) -> Option<Command> {
    let clip = project.clips.get(index)?;
    let collage = clip.as_collage()?;
    let refs: Vec<MediaRef> = collage
        .slots
        .iter()
        .map(|id| project.media.get(id).cloned())
        .collect::<Option<_>>()?;
    let mut clips = clips_for(project, &refs);
    if let Some(first) = clips.first_mut() {
        first.transition_in = clip.transition_in;
        first.offset = clip.offset;
    }
    Some(Command::Batch {
        commands: vec![
            Command::RemoveClips {
                indices: vec![index],
            },
            Command::InsertClips {
                entries: clips
                    .into_iter()
                    .enumerate()
                    .map(|(k, c)| (index + k, c))
                    .collect(),
                media: Vec::new(),
            },
        ],
    })
}

/// The collage with the pictures of cells `a` and `b` swapped.
#[must_use]
pub(crate) fn swap_cells(collage: &Collage, a: usize, b: usize) -> Option<Collage> {
    let n = collage.slots.len();
    if a >= n || b >= n || a == b {
        return None;
    }
    let mut out = collage.clone();
    out.slots.swap(a, b);
    Some(out)
}

/// The collage in the `index`-th layout for its number of pictures.
#[must_use]
pub(crate) fn with_layout(collage: &Collage, index: usize) -> Option<Collage> {
    let layout = *CollageLayout::for_count(collage.slots.len()).get(index)?;
    (layout != collage.layout).then(|| Collage {
        layout,
        ..collage.clone()
    })
}

/// The cells of `layout` as fractions of a frame of `aspect` (w / h), for
/// drawing the collage in the timeline and the inspector.
#[must_use]
pub(crate) fn cell_fractions(
    layout: CollageLayout,
    spacing: CollageSpacing,
    aspect: f64,
) -> Vec<CellRect> {
    let (w, h) = (1000.0 * aspect.max(0.1), 1000.0);
    Collage::cell_rects(layout, spacing, w, h)
        .into_iter()
        .map(|c| CellRect {
            x: c.x / w,
            y: c.y / h,
            width: c.width / w,
            height: c.height / h,
        })
        .collect()
}

/// The cell under a point given as fractions of the frame (`None` on a
/// gap or outside).
#[must_use]
pub(crate) fn cell_at(cells: &[CellRect], fx: f64, fy: f64) -> Option<usize> {
    cells
        .iter()
        .position(|c| fx >= c.x && fx < c.x + c.width && fy >= c.y && fy < c.y + c.height)
}

/// The filled cell under a point on a timeline card's picture area (fractions
/// of the frame); an empty cell, a gap or a point outside finds nothing.
#[must_use]
pub(crate) fn card_cell_at(collage: &Collage, aspect: f64, fx: f64, fy: f64) -> Option<usize> {
    cell_at(
        &cell_fractions(collage.layout, collage.spacing, aspect),
        fx,
        fy,
    )
    .filter(|i| *i < collage.slots.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_view::{adopt_library_fixes, trim_in_place};
    use clipforge_core::MediaId;
    use clipforge_core::project::{Transition, TransitionKind};

    // ----- collages -------------------------------------------------------

    fn pic(kind: RefKind, size: (u32, u32), secs: Option<i64>) -> MediaRef {
        MediaRef {
            pixel_size: Some(size),
            duration: secs.map(Ticks::from_seconds),
            ..MediaRef::new(MediaId::new(), kind, "/p")
        }
    }

    /// Landscape photo, portrait photo, landscape photo, 3 s video.
    fn collage_project() -> Project {
        let refs = vec![
            pic(RefKind::Photo, (1600, 1200), None),
            pic(RefKind::Photo, (900, 1600), None),
            pic(RefKind::Photo, (1600, 1200), None),
            pic(RefKind::Video, (1920, 1080), Some(3)),
        ];
        let mut p = Project::new();
        let clips = clips_for(&p, &refs);
        Command::InsertClips {
            entries: clips.into_iter().enumerate().collect(),
            media: refs,
        }
        .apply(&mut p)
        .unwrap();
        p
    }

    #[test]
    fn a_collage_is_made_from_two_to_six_pictures_in_one_step() {
        let mut p = collage_project();
        p.clips[1].transition_in = Transition {
            kind: TransitionKind::CrossDissolve,
            duration: Ticks::SECOND,
        };
        assert!(!can_make_collage(&p, &[1]));
        assert!(can_make_collage(&p, &[1, 2, 3]));
        let before = p.clone();
        let (cmd, id) = make_collage(&p, &[3, 1, 2]).unwrap();
        let mut h = clipforge_core::History::new();
        h.apply(&mut p, cmd).unwrap();
        assert_eq!(p.clips.len(), 2);
        assert_eq!(p.clips[1].id, id);
        let c = p.clips[1].as_collage().unwrap();
        assert_eq!(c.slots.len(), 3);
        assert_eq!(c.layout, CollageLayout::ThreeBigLeft, "a portrait is in it");
        assert_eq!(
            c.slots[0], before.clips[1].media,
            "the portrait takes the tall cell"
        );
        assert_eq!(p.clips[1].transition_in.kind, TransitionKind::CrossDissolve);
        assert_eq!(
            p.clips[1].duration(),
            Ticks::from_seconds(3),
            "the video plays out"
        );
        assert!(p.validate().is_ok());
        h.undo(&mut p).unwrap();
        assert_eq!(p, before, "one undo step");
        // Colour cards cannot join.
        p.clips.push(Clip::title(Default::default(), Ticks::SECOND));
        assert!(!can_make_collage(&p, &[0, 4]));
        assert!(make_collage(&p, &[0, 4]).is_none());
    }

    #[test]
    fn a_collage_splits_back_into_clips() {
        let mut p = collage_project();
        let (cmd, _) = make_collage(&p, &[0, 1]).unwrap();
        cmd.apply(&mut p).unwrap();
        assert_eq!(p.clips.len(), 3);
        let slots = p.clips[0].as_collage().unwrap().slots.clone();
        let cmd = split_collage(&p, 0).unwrap();
        cmd.apply(&mut p).unwrap();
        assert_eq!(p.clips.len(), 4);
        assert_eq!(
            vec![p.clips[0].media, p.clips[1].media],
            slots,
            "cell order"
        );
        assert!(split_collage(&p, 0).is_none(), "not a collage");
    }

    #[test]
    fn collage_cells_swap_and_layouts_change_in_place() {
        let p = collage_project();
        let (cmd, _) = make_collage(&p, &[0, 2]).unwrap();
        let mut p = p;
        cmd.apply(&mut p).unwrap();
        let c = p.clips[0].as_collage().unwrap().clone();
        let s = swap_cells(&c, 0, 1).unwrap();
        assert_eq!(s.slots, vec![c.slots[1], c.slots[0]]);
        assert!(swap_cells(&c, 0, 0).is_none() && swap_cells(&c, 0, 9).is_none());
        let other = with_layout(&c, 1).unwrap();
        assert_eq!(other.layout, CollageLayout::for_count(2)[1]);
        assert!(with_layout(&c, c.layout.index()).is_none(), "no change");
        assert!(with_layout(&c, 99).is_none());
        // Cells as fractions for the UI; hit testing finds them.
        let cells = cell_fractions(
            CollageLayout::TwoSideBySide,
            CollageSpacing::None,
            16.0 / 9.0,
        );
        assert!((cells[1].x - 0.5).abs() < 1e-3 && (cells[0].height - 1.0).abs() < 1e-3);
        assert_eq!(cell_at(&cells, 0.75, 0.5), Some(1));
        assert_eq!(cell_at(&cells, 1.5, 0.5), None);
        let gapped = cell_fractions(
            CollageLayout::TwoSideBySide,
            CollageSpacing::Wide,
            16.0 / 9.0,
        );
        assert_eq!(cell_at(&gapped, 0.5, 0.5), None, "the gap");
    }

    #[test]
    fn trimming_a_collage_stops_at_its_shortest_video() {
        let mut p = collage_project();
        let (cmd, _) = make_collage(&p, &[0, 3]).unwrap();
        cmd.apply(&mut p).unwrap();
        // Shorten to 2 s first, then drag the end far right.
        p.clips[0].set_still_duration(Ticks::from_seconds(2));
        let naturals: Vec<Option<Ticks>> = p.clips.iter().map(|c| p.collage_limit(c)).collect();
        let out = trim_in_place(&p.clips, 0, false, Ticks::from_seconds(10), &naturals);
        assert_eq!(out[0].duration(), Ticks::from_seconds(3));
    }

    #[test]
    fn projects_adopt_the_library_fixes_but_keep_their_own_paths() {
        let mut p = collage_project();
        let id = p.clips[0].media;
        let mut fresh = p.media[&id].clone();
        fresh.path = "/moved/elsewhere.jpg".into();
        fresh.crop = Some(clipforge_core::CropArea {
            x: 0,
            y: 0,
            width: 5_000,
            height: 5_000,
        });
        fresh.rotate = clipforge_core::project::Quarter::Cw90;
        let fresh_c = fresh.clone();
        let n = adopt_library_fixes(&mut p, |m| (m == id).then(|| fresh_c.clone()));
        assert_eq!(n, 1);
        let r = &p.media[&id];
        assert_eq!(r.crop, fresh.crop);
        assert_eq!(r.rotate, fresh.rotate);
        assert_eq!(
            r.path,
            std::path::PathBuf::from("/p"),
            "the project's path stays"
        );
        // Nothing new: nothing changes.
        assert_eq!(
            adopt_library_fixes(&mut p, |m| (m == id).then(|| fresh.clone())),
            0
        );
    }

    #[test]
    fn empty_collages_fill_by_adding_and_empty_by_removing() {
        let mut p = collage_project();
        let refs: Vec<MediaRef> = p.clips.iter().map(|c| p.media[&c.media].clone()).collect();
        let at = collage_insert_index(&p.clips, Ticks::SECOND);
        assert_eq!(at, 1, "after the clip under the playhead");
        assert_eq!(
            collage_insert_index(&p.clips, Ticks::from_seconds(999)),
            p.clips.len()
        );
        Command::InsertClips {
            entries: vec![(at, empty_collage(&p))],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        assert!(p.validate().is_ok(), "an empty collage is valid");
        // Add the portrait, then the two landscapes before it.
        let (cmd, skipped) = add_to_collage(&p, at, &refs[1..2], None);
        cmd.unwrap().apply(&mut p).unwrap();
        assert_eq!(skipped, 0);
        let c = p.clips[at].as_collage().unwrap().clone();
        assert_eq!(c.layout, CollageLayout::One);
        let (cmd, _) = add_to_collage(&p, at, &[refs[0].clone(), refs[2].clone()], Some(0));
        cmd.unwrap().apply(&mut p).unwrap();
        let c = p.clips[at].as_collage().unwrap().clone();
        assert_eq!(
            c.slots,
            vec![refs[0].id, refs[2].id, refs[1].id],
            "inserted before cell 0"
        );
        assert_eq!(c.slots.len(), c.layout.slot_count());
        // Doubles and audio are left out; nothing to add: no command.
        let mut song = refs[0].clone();
        song.id = clipforge_core::MediaId::new();
        song.kind = RefKind::Audio;
        let (cmd, skipped) = add_to_collage(&p, at, &[refs[0].clone(), song], None);
        assert!(cmd.is_none());
        assert_eq!(skipped, 2);
        // Removing goes back down to the empty background.
        for _ in 0..3 {
            let c = p.clips[at].as_collage().unwrap().clone();
            let smaller = remove_cell(&p, &c, 0).unwrap();
            Command::SetCollage {
                index: at,
                collage: smaller,
            }
            .apply(&mut p)
            .unwrap();
        }
        let c = p.clips[at].as_collage().unwrap();
        assert_eq!((c.layout, c.slots.len()), (CollageLayout::Empty, 0));
        assert!(remove_cell(&p, c, 0).is_none());
        assert!(p.validate().is_ok());
    }

    #[test]
    fn adding_a_new_library_item_merges_its_media_and_stops_at_six() {
        let p0 = collage_project();
        let mut p = p0;
        let refs: Vec<MediaRef> = p.clips.iter().map(|c| p.media[&c.media].clone()).collect();
        let (cmd, _) = make_collage(&p, &[0, 1]).unwrap();
        cmd.apply(&mut p).unwrap();
        let fresh: Vec<MediaRef> = (0..6)
            .map(|_| MediaRef {
                id: clipforge_core::MediaId::new(),
                ..refs[0].clone()
            })
            .collect();
        let (cmd, skipped) = add_to_collage(&p, 0, &fresh, None);
        cmd.unwrap().apply(&mut p).unwrap();
        assert_eq!(skipped, 2, "two already, room for four");
        assert_eq!(p.clips[0].as_collage().unwrap().slots.len(), 6);
        assert!(
            p.media.contains_key(&fresh[0].id),
            "the new media came along"
        );
        assert!(p.validate().is_ok());
    }

    #[test]
    fn a_point_on_a_filled_card_cell_finds_it() {
        let collage = Collage {
            layout: CollageLayout::TwoSideBySide,
            slots: vec![MediaId::new(), MediaId::new()],
            background: Default::default(),
            spacing: CollageSpacing::None,
            framing: Vec::new(),
        };
        assert_eq!(card_cell_at(&collage, 16.0 / 9.0, 0.25, 0.5), Some(0));
        assert_eq!(card_cell_at(&collage, 16.0 / 9.0, 0.75, 0.5), Some(1));
    }

    #[test]
    fn an_empty_cell_or_a_gap_finds_nothing() {
        let mut collage = Collage {
            layout: CollageLayout::FourGrid,
            slots: vec![MediaId::new(), MediaId::new()],
            background: Default::default(),
            spacing: CollageSpacing::None,
            framing: Vec::new(),
        };
        let a = 16.0 / 9.0;
        assert_eq!(card_cell_at(&collage, a, 0.75, 0.75), None);
        assert_eq!(card_cell_at(&collage, a, -0.1, 0.5), None);
        assert_eq!(card_cell_at(&collage, a, 1.1, 0.5), None);
        collage.layout = CollageLayout::TwoSideBySide;
        collage.spacing = CollageSpacing::Wide;
        assert_eq!(card_cell_at(&collage, a, 0.5, 0.5), None);
    }
}
