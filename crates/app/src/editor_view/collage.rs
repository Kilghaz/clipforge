//! Collages in the editor (ADR-0015, ADR-0016,
//! docs/ux/decisions/collage-focus.md): making, filling, emptying and
//! splitting them, and the cell geometry the inspector and timeline draw.

use clipforge_core::collage::{CellRect, MAX_SLOTS, MIN_SLOTS};
use clipforge_core::timeline::placements;
use clipforge_core::{
    CellFraming, Clip, ClipId, Collage, CollageLayout, CollageSpacing, Command, MediaRef, Project,
    RefKind, Ticks, Transform,
};

use super::clips_for;

/// Aspect (w/h) of a cell picture as shown: crop area (or whole picture) in
/// shown px, turned by the library turn + `framing.turn`, then the
/// transform crop.
#[must_use]
pub(crate) fn shown_aspect(r: &MediaRef, framing: CellFraming) -> f64 {
    let Some((w, h)) = r.pixel_size.filter(|&(w, h)| w > 0 && h > 0) else {
        return 1.5;
    };
    let turn = r.rotate.plus(framing.turn);
    let (w, h) = if turn.swaps_dimensions() {
        (h, w)
    } else {
        (w, h)
    };
    let (w, h) = (f64::from(w), f64::from(h));
    let base = match r.crop {
        Some(a) => a.rotated(turn).pixel_aspect(w, h),
        None => w / h,
    };
    let c = framing.transform.crop;
    let kept_w = 1.0 - (f64::from(c.left) + f64::from(c.right)) / 10_000.0;
    let kept_h = 1.0 - (f64::from(c.top) + f64::from(c.bottom)) / 10_000.0;
    if kept_w > 0.0 && kept_h > 0.0 {
        base * kept_w / kept_h
    } else {
        base
    }
}

/// Framing a clip carries into a collage cell: turn = clip.rotate,
/// transform = clip.transform (photos only; videos keep IDENTITY).
#[must_use]
pub(crate) fn framing_of_clip(clip: &Clip, kind: RefKind) -> CellFraming {
    CellFraming {
        turn: clip.rotate,
        transform: if kind == RefKind::Photo {
            clip.transform
        } else {
            Transform::IDENTITY
        },
    }
}

/// A new collage clip of `refs` (2–6 photos or videos): the layout and cell
/// order that crop least, the project's transition, and the photo duration,
/// or with videos the length of the shortest (so they play to its end).
#[must_use]
pub(crate) fn collage_clip(
    project: &Project,
    refs: &[MediaRef],
    framings: &[CellFraming],
) -> Option<Clip> {
    if !(MIN_SLOTS..=MAX_SLOTS).contains(&refs.len())
        || refs.iter().any(|r| r.kind == RefKind::Audio)
    {
        return None;
    }
    let framing_of = |i: usize| framings.get(i).copied().unwrap_or(CellFraming::PLAIN);
    let aspects: Vec<f64> = refs
        .iter()
        .enumerate()
        .map(|(i, r)| shown_aspect(r, framing_of(i)))
        .collect();
    let (layout, order) = Collage::arrange(&aspects, project.settings.aspect.ratio())?;
    let shortest = refs
        .iter()
        .filter(|r| r.kind == RefKind::Video)
        .filter_map(|r| r.duration)
        .min();
    let mut collage = Collage {
        layout,
        slots: order.iter().map(|&i| refs[i].id).collect(),
        background: clipforge_core::project::TitleBackground::Black,
        spacing: CollageSpacing::Thin,
        framing: order.iter().map(|&i| framing_of(i)).collect(),
    };
    collage.normalise_framing();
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
    framing: Vec<CellFraming>,
    lookup: &[MediaRef],
) -> Option<Collage> {
    let framing_of = |i: usize| framing.get(i).copied().unwrap_or(CellFraming::PLAIN);
    let aspects: Vec<f64> = slots
        .iter()
        .enumerate()
        .map(|(i, id)| {
            project
                .media
                .get(id)
                .or_else(|| lookup.iter().find(|r| r.id == *id))
                .map_or(1.5, |r| shown_aspect(r, framing_of(i)))
        })
        .collect();
    let layout = if slots.len() == collage.slots.len() {
        collage.layout
    } else {
        Collage::best_layout(&aspects, project.settings.aspect.ratio())?
    };
    let mut out = Collage {
        layout,
        slots,
        framing,
        ..collage.clone()
    };
    out.normalise_framing();
    Some(out)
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
    let mut framing: Vec<CellFraming> = (0..slots.len()).map(|i| collage.framing_of(i)).collect();
    let mut pos = at.unwrap_or(slots.len()).min(slots.len());
    let mut added = Vec::new();
    for r in refs {
        if r.kind == RefKind::Audio || slots.contains(&r.id) || slots.len() >= MAX_SLOTS {
            continue;
        }
        slots.insert(pos, r.id);
        framing.insert(pos, CellFraming::PLAIN);
        pos += 1;
        added.push(r.clone());
    }
    let skipped = refs.len() - added.len();
    if added.is_empty() {
        return (None, skipped);
    }
    let Some(collage) = relayout(project, collage, slots, framing, &added) else {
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
    let mut framing: Vec<CellFraming> = (0..collage.slots.len())
        .map(|i| collage.framing_of(i))
        .collect();
    framing.remove(cell);
    relayout(project, collage, slots, framing, &[])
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
    let framings: Vec<CellFraming> = indices
        .iter()
        .zip(&refs)
        .map(|(&i, r)| framing_of_clip(&project.clips[i], r.kind))
        .collect();
    let mut clip = collage_clip(project, &refs, &framings)?;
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
    for (i, c) in clips.iter_mut().enumerate() {
        let f = collage.framing_of(i);
        c.rotate = f.turn;
        if c.is_photo() {
            c.transform = f.transform;
        }
    }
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
    out.swap_framing(a, b);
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
    use clipforge_core::project::{Transition, TransitionKind};
    use clipforge_core::{CellFraming, Crop, MediaId, Quarter, Transform};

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
    fn projects_adopt_the_library_fixes_and_paths() {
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
            std::path::PathBuf::from("/moved/elsewhere.jpg"),
            "the library's current path (#43)"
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

    // ----- framing (#34) ---------------------------------------------------

    fn framed_project() -> Project {
        let mut p = collage_project();
        p.clips[0].rotate = Quarter::Cw90;
        p.clips[0].transform = Transform {
            zoom: 15_000,
            x: 500,
            ..Transform::IDENTITY
        };
        p.clips[3].rotate = Quarter::Cw180;
        p
    }

    #[test]
    fn making_a_collage_copies_turn_and_transform_into_the_cells() {
        let mut p = framed_project();
        let photo = p.clips[0].media;
        let video = p.clips[3].media;
        let (cmd, _) = make_collage(&p, &[0, 3]).unwrap();
        cmd.apply(&mut p).unwrap();
        let c = p.clips[0].as_collage().unwrap();
        let cell = |id| c.slots.iter().position(|s| *s == id).unwrap();
        assert_eq!(
            c.framing_of(cell(photo)),
            CellFraming {
                turn: Quarter::Cw90,
                transform: Transform {
                    zoom: 15_000,
                    x: 500,
                    ..Transform::IDENTITY
                },
            }
        );
        assert_eq!(
            c.framing_of(cell(video)),
            CellFraming {
                turn: Quarter::Cw180,
                transform: Transform::IDENTITY,
            }
        );
    }

    #[test]
    fn splitting_gives_the_clips_their_turn_and_transform_back() {
        let mut p = framed_project();
        let before: Vec<_> = p.clips.clone();
        let (cmd, _) = make_collage(&p, &[0, 3]).unwrap();
        cmd.apply(&mut p).unwrap();
        let after_make = p.clone();
        let split = split_collage(&p, 0).unwrap();
        let undo = split.apply(&mut p).unwrap();
        let by_media = |m| p.clips.iter().find(|c| c.media == m).unwrap().clone();
        let photo = by_media(before[0].media);
        assert_eq!(photo.rotate, Quarter::Cw90);
        assert_eq!(photo.transform, before[0].transform);
        assert_eq!(photo.fit, p.settings.default_fit, "fit stays the default");
        let video = by_media(before[3].media);
        assert_eq!(video.rotate, Quarter::Cw180);
        assert_eq!(video.transform, Transform::IDENTITY);
        undo.apply(&mut p).unwrap();
        assert_eq!(p.clips, after_make.clips, "undo of split");
    }

    #[test]
    fn undo_of_make_restores_the_clips_exactly() {
        let mut p = framed_project();
        let before = p.clips.clone();
        let (cmd, _) = make_collage(&p, &[0, 3]).unwrap();
        let undo = cmd.apply(&mut p).unwrap();
        undo.apply(&mut p).unwrap();
        assert_eq!(p.clips, before);
    }

    #[test]
    fn shown_aspect_follows_turns_areas_and_transform_crops() {
        let landscape = pic(RefKind::Photo, (1600, 1200), None);
        assert!((shown_aspect(&landscape, CellFraming::PLAIN) - 4.0 / 3.0).abs() < 1e-9);
        let turned = CellFraming {
            turn: Quarter::Cw90,
            ..CellFraming::PLAIN
        };
        assert!(shown_aspect(&landscape, turned) < 1.0);
        let library_turned = MediaRef {
            rotate: Quarter::Cw90,
            ..landscape.clone()
        };
        assert!(shown_aspect(&library_turned, CellFraming::PLAIN) < 1.0);
        assert!(
            (shown_aspect(&library_turned, turned) - 4.0 / 3.0).abs() < 1e-9,
            "library turn and cell turn add up"
        );
        let area = clipforge_core::CropArea {
            x: 0,
            y: 0,
            width: 5_000,
            height: 10_000,
        };
        let cropped = MediaRef {
            crop: Some(area),
            ..landscape.clone()
        };
        let a = shown_aspect(&cropped, CellFraming::PLAIN);
        assert!((a - 0.5 * 4.0 / 3.0).abs() < 1e-9, "area narrows it: {a}");
        let t = CellFraming {
            turn: Quarter::None,
            transform: Transform {
                crop: Crop {
                    left: 5_000,
                    ..Crop::default()
                },
                ..Transform::IDENTITY
            },
        };
        let a = shown_aspect(&landscape, t);
        assert!((a - 0.5 * 4.0 / 3.0).abs() < 1e-9, "transform crop: {a}");
    }

    #[test]
    fn framing_of_clip_keeps_the_transform_for_photos_only() {
        let p = framed_project();
        let f = framing_of_clip(&p.clips[0], RefKind::Photo);
        assert_eq!(f.turn, Quarter::Cw90);
        assert_eq!(f.transform, p.clips[0].transform);
        let mut v = p.clips[3].clone();
        v.transform = Transform {
            zoom: 20_000,
            ..Transform::IDENTITY
        };
        let f = framing_of_clip(&v, RefKind::Video);
        assert_eq!(f.turn, Quarter::Cw180);
        assert!(f.transform.is_identity());
    }

    #[test]
    fn arrange_gives_turned_landscape_photos_portrait_cells() {
        let landscape = pic(RefKind::Photo, (1600, 1200), None);
        let turned = CellFraming {
            turn: Quarter::Cw90,
            ..CellFraming::PLAIN
        };
        let refs = [landscape.clone(), landscape.clone(), landscape.clone()];
        let p = Project::new();
        let aspect = p.settings.aspect.ratio();
        let cells = |framings: &[CellFraming]| {
            let clip = collage_clip(&p, &refs, framings).unwrap();
            let col = clip.as_collage().unwrap().clone();
            let widest = col
                .rects(aspect * 100.0, 100.0)
                .iter()
                .map(|r| r.aspect())
                .fold(0.0_f64, f64::max);
            (col, widest)
        };
        let (plain_col, plain) = cells(&[CellFraming::PLAIN; 3]);
        let (turned_col, both) = cells(&[turned; 3]);
        assert_ne!(
            plain_col.layout, turned_col.layout,
            "the layout follows the shown shape"
        );
        assert!(both < plain, "turned pictures: {both}, plain: {plain}");
        assert_eq!(turned_col.framing, vec![turned; 3]);
    }

    fn collage_of(p: &Project) -> Collage {
        let refs: Vec<MediaRef> = p.media.values().take(3).cloned().collect();
        let framings = [
            CellFraming {
                turn: Quarter::Cw90,
                ..CellFraming::PLAIN
            },
            CellFraming::PLAIN,
            CellFraming {
                turn: Quarter::Cw270,
                ..CellFraming::PLAIN
            },
        ];
        let mut c = collage_clip(p, &refs, &framings)
            .unwrap()
            .as_collage()
            .unwrap()
            .clone();
        // Fix the order so the cells are predictable.
        c.slots = refs.iter().map(|r| r.id).collect();
        c.framing = framings.to_vec();
        c.normalise_framing();
        c
    }

    #[test]
    fn swapping_cells_moves_the_framing_with_the_picture() {
        let p = collage_project();
        let c = collage_of(&p);
        let out = swap_cells(&c, 0, 2).unwrap();
        assert_eq!(out.framing_of(0).turn, Quarter::Cw270);
        assert_eq!(out.framing_of(2).turn, Quarter::Cw90);
        assert_eq!(out.slots[0], c.slots[2]);
    }

    #[test]
    fn removing_a_cell_drops_its_framing() {
        let p = collage_project();
        let c = collage_of(&p);
        let out = remove_cell(&p, &c, 0).unwrap();
        assert_eq!(out.slots, c.slots[1..].to_vec());
        assert_eq!(out.framing_of(0), CellFraming::PLAIN);
        assert_eq!(out.framing_of(1).turn, Quarter::Cw270);
    }

    #[test]
    fn added_pictures_get_plain_cells_and_the_rest_keep_theirs() {
        let p = collage_project();
        let mut p2 = p.clone();
        let c = collage_of(&p);
        let (make, _) = make_collage(&p2, &[0, 1]).unwrap();
        make.apply(&mut p2).unwrap();
        Command::SetCollage {
            index: 0,
            collage: c.clone(),
        }
        .apply(&mut p2)
        .unwrap();
        let extra = pic(RefKind::Photo, (800, 600), None);
        let (cmd, skipped) = add_to_collage(&p2, 0, std::slice::from_ref(&extra), Some(1));
        assert_eq!(skipped, 0);
        cmd.unwrap().apply(&mut p2).unwrap();
        let out = p2.clips[0].as_collage().unwrap();
        assert_eq!(out.slots[1], extra.id);
        assert_eq!(out.framing_of(0).turn, Quarter::Cw90);
        assert_eq!(out.framing_of(1), CellFraming::PLAIN);
        assert_eq!(out.framing_of(3).turn, Quarter::Cw270);
    }
}
