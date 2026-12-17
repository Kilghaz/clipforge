//! Which part of each photo a timeline card shows in the video, in output
//! pixels (#30). Pure: the scoring itself is `editor_ui::sharpness`.

use clipforge_core::collage::Collage;
use clipforge_core::transform::Area;
use clipforge_core::{Clip, Fit, MediaId, Project, Quarter, RefKind, Transform};
use clipforge_render::{NO_CAMERA, frame_placement, visible_in};

/// The visible part of one photo.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VisiblePart {
    pub media: MediaId,
    /// Total quarter turn the picture is drawn with (library fix + clip or cell).
    pub turn: Quarter,
    /// Fractions of the picture as shown (`Placement.src`, cut to the target).
    pub src: Area,
    /// Size of that part in output pixels.
    pub out_px: (f64, f64),
}

/// Photo clips: one part; collages: one part per photo cell; other clips:
/// none. Uses the renderer's `frame_placement` with the clip's fit, crop
/// area and transform and, for Ken Burns, the camera of the more zoomed end.
/// Cells: `Cover`, the cell's framing, no camera, the cell as the target.
#[must_use]
pub(crate) fn visible_parts(project: &Project, clip: &Clip, out: (u32, u32)) -> Vec<VisiblePart> {
    if let Some(collage) = clip.as_collage() {
        return collage_parts(project, collage, out);
    }
    if !clip.is_photo() {
        return Vec::new();
    }
    let turn = project.clip_rotation(clip);
    let target = Area {
        x: 0.0,
        y: 0.0,
        width: f64::from(out.0),
        height: f64::from(out.1),
    };
    let (c0, c1) = (clip.motion.camera(0.0), clip.motion.camera(1.0));
    let camera = if c1.0 > c0.0 { c1 } else { c0 };
    part(
        project,
        clip.media,
        turn,
        target,
        clip.fit,
        &clip.transform,
        camera,
    )
    .into_iter()
    .collect()
}

fn collage_parts(project: &Project, collage: &Collage, out: (u32, u32)) -> Vec<VisiblePart> {
    let cells = Collage::cell_rects(
        collage.layout,
        collage.spacing,
        f64::from(out.0),
        f64::from(out.1),
    );
    collage
        .slots
        .iter()
        .enumerate()
        .filter_map(|(i, &media)| {
            let r = project.media.get(&media)?;
            if r.kind != RefKind::Photo {
                return None;
            }
            let cell = cells.get(i)?;
            let framing = collage.framing_of(i);
            let target = Area {
                x: 0.0,
                y: 0.0,
                width: cell.width,
                height: cell.height,
            };
            part(
                project,
                media,
                r.rotate.plus(framing.turn),
                target,
                Fit::Cover,
                &framing.transform,
                NO_CAMERA,
            )
        })
        .collect()
}

fn part(
    project: &Project,
    media: MediaId,
    turn: Quarter,
    target: Area,
    fit: Fit,
    transform: &Transform,
    camera: (f64, f64, f64),
) -> Option<VisiblePart> {
    let (w, h) = project
        .media
        .get(&media)?
        .pixel_size
        .filter(|&(w, h)| w > 0 && h > 0)?;
    let shown = if turn.swaps_dimensions() {
        (h, w)
    } else {
        (w, h)
    };
    let area = project.crop_for(media, turn);
    let p = frame_placement(shown, target, fit, area, transform, camera)?;
    let v = visible_in(p, target);
    (v.dst.width > 0.0 && v.dst.height > 0.0 && v.src.width > 0.0 && v.src.height > 0.0).then_some(
        VisiblePart {
            media,
            turn,
            src: v.src,
            out_px: (v.dst.width, v.dst.height),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipforge_core::collage::{CellFraming, CollageLayout, CollageSpacing};
    use clipforge_core::project::TitleBackground;
    use clipforge_core::{CropArea, MediaRef, Motion, Ticks};

    const OUT: (u32, u32) = (1920, 1080);

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    fn project_with(kind: RefKind, size: (u32, u32)) -> (Project, MediaId) {
        let id = MediaId::new();
        let mut p = Project::new();
        p.media.insert(
            id,
            MediaRef {
                pixel_size: Some(size),
                duration: (kind == RefKind::Video).then(|| Ticks::from_seconds(3)),
                ..MediaRef::new(id, kind, "/p")
            },
        );
        (p, id)
    }

    fn photo(id: MediaId) -> Clip {
        Clip::photo(id, Ticks::from_seconds(3))
    }

    #[test]
    fn a_whole_photo_inside_the_frame_shows_all_of_it_at_the_fitted_size() {
        let (p, id) = project_with(RefKind::Photo, (320, 180));
        let parts = visible_parts(&p, &photo(id), OUT);
        assert_eq!(parts.len(), 1);
        let v = &parts[0];
        assert!(near(v.src.x, 0.0) && near(v.src.y, 0.0));
        assert!(near(v.src.width, 1.0) && near(v.src.height, 1.0));
        assert!(near(v.out_px.0, 1920.0) && near(v.out_px.1, 1080.0));
        // A portrait photo is letterboxed: only its height fills the frame.
        let (p, id) = project_with(RefKind::Photo, (900, 1600));
        let v = &visible_parts(&p, &photo(id), OUT)[0];
        assert!(near(v.src.width, 1.0) && near(v.src.height, 1.0));
        assert!(near(v.out_px.1, 1080.0) && v.out_px.0 < 1920.0);
    }

    #[test]
    fn fill_crops_the_part_that_does_not_fit() {
        let (p, id) = project_with(RefKind::Photo, (1000, 1000));
        let mut clip = photo(id);
        clip.fit = Fit::Cover;
        let v = &visible_parts(&p, &clip, OUT)[0];
        assert!(near(v.src.width, 1.0));
        assert!(near(v.src.height, 1080.0 / 1920.0), "{:?}", v.src);
        assert!(near(v.out_px.0, 1920.0) && near(v.out_px.1, 1080.0));
    }

    #[test]
    fn a_crop_area_shows_only_the_area() {
        let (mut p, id) = project_with(RefKind::Photo, (2000, 2000));
        if let Some(m) = p.media.get_mut(&id) {
            m.crop = Some(CropArea {
                x: 5000,
                y: 0,
                width: 5000,
                height: 5000,
            });
        }
        let v = &visible_parts(&p, &photo(id), OUT)[0];
        assert!(near(v.src.x, 0.5) && near(v.src.width, 0.5), "{:?}", v.src);
        assert!(near(v.src.height, 0.5));
    }

    #[test]
    fn a_zoom_of_200_percent_halves_the_shown_part() {
        let (p, id) = project_with(RefKind::Photo, (1920, 1080));
        let mut clip = photo(id);
        clip.transform.zoom = 20_000;
        let v = &visible_parts(&p, &clip, OUT)[0];
        assert!(
            near(v.src.width, 0.5) && near(v.src.height, 0.5),
            "{:?}",
            v.src
        );
        assert!(near(v.out_px.0, 1920.0) && near(v.out_px.1, 1080.0));
    }

    #[test]
    fn ken_burns_uses_the_more_zoomed_end() {
        let (p, id) = project_with(RefKind::Photo, (1920, 1080));
        for motion in [Motion::ZoomIn, Motion::ZoomOut] {
            let mut clip = photo(id);
            clip.motion = motion;
            let v = &visible_parts(&p, &clip, OUT)[0];
            assert!(
                v.src.width < 0.95 && v.src.height < 0.95,
                "{motion:?}: {:?}",
                v.src
            );
        }
    }

    #[test]
    fn fill_with_a_zoom_shows_the_cut_part_not_the_whole_window() {
        // ST-06 note: the source part comes from `visible_in`.
        let (p, id) = project_with(RefKind::Photo, (1000, 1000));
        let mut clip = photo(id);
        clip.fit = Fit::Cover;
        clip.transform.zoom = 20_000;
        let v = &visible_parts(&p, &clip, OUT)[0];
        assert!(near(v.src.width, 0.5), "{:?}", v.src);
        assert!(near(v.src.height, 0.5 * 1080.0 / 1920.0), "{:?}", v.src);
        assert!(near(v.out_px.0, 1920.0) && near(v.out_px.1, 1080.0));
    }

    #[test]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn ken_burns_zoom_in_and_out_use_the_zoomed_end() {
        let (p, id) = project_with(RefKind::Photo, (1920, 1080));
        let mut zoomed = photo(id);
        zoomed.transform.zoom = (Motion::SCALE * 10_000.0).round() as u32;
        let want = visible_parts(&p, &zoomed, OUT)[0].src.width;
        for motion in [Motion::ZoomIn, Motion::ZoomOut] {
            let mut clip = photo(id);
            clip.motion = motion;
            let got = visible_parts(&p, &clip, OUT)[0].src.width;
            assert!((got - want).abs() < 0.01, "{motion:?}: {got} vs {want}");
        }
    }

    #[test]
    fn a_library_turn_turns_the_crop_area() {
        let (mut p, id) = project_with(RefKind::Photo, (2000, 1000));
        let area = CropArea {
            x: 0,
            y: 0,
            width: 5000,
            height: 10_000,
        };
        if let Some(m) = p.media.get_mut(&id) {
            m.rotate = Quarter::Cw90;
            m.crop = Some(area);
        }
        let v = &visible_parts(&p, &photo(id), OUT)[0];
        assert_eq!(v.turn, Quarter::Cw90);
        let turned = area.rotated(Quarter::Cw90);
        let f = |n: u16| f64::from(n) / 10_000.0;
        assert!(
            near(v.src.x, f(turned.x)) && near(v.src.y, f(turned.y)),
            "{:?}",
            v.src
        );
        assert!(near(v.src.width, f(turned.width)) && near(v.src.height, f(turned.height)));
    }

    fn collage_clip(slots: Vec<MediaId>) -> Clip {
        let collage = Collage {
            layout: CollageLayout::TwoSideBySide,
            slots,
            background: TitleBackground::Black,
            spacing: CollageSpacing::default(),
            framing: Vec::new(),
        };
        Clip::collage(collage, Ticks::from_seconds(3))
    }

    #[test]
    fn a_collage_has_one_part_per_photo_cell_and_skips_videos() {
        let (mut p, a) = project_with(RefKind::Photo, (1600, 1200));
        let v = MediaId::new();
        p.media.insert(
            v,
            MediaRef {
                pixel_size: Some((1920, 1080)),
                duration: Some(Ticks::from_seconds(3)),
                ..MediaRef::new(v, RefKind::Video, "/v")
            },
        );
        let clip = collage_clip(vec![a, v]);
        let parts = visible_parts(&p, &clip, OUT);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].media, a);
        // The cell is about half the frame wide: the part is cell-sized.
        assert!(parts[0].out_px.0 < 1000.0 && parts[0].out_px.0 > 800.0);
    }

    #[test]
    fn a_cell_framing_changes_its_part() {
        let (p, a) = project_with(RefKind::Photo, (1600, 1200));
        let mut clip = collage_clip(vec![a, a]);
        let plain = visible_parts(&p, &clip, OUT)[0].clone();
        if let clipforge_core::ClipSource::Collage { collage, .. } = &mut clip.source {
            let mut t = Transform::IDENTITY;
            t.zoom = 20_000;
            collage.set_framing(
                0,
                CellFraming {
                    turn: Quarter::Cw90,
                    transform: t,
                },
            );
        }
        let framed = visible_parts(&p, &clip, OUT);
        assert_eq!(framed.len(), 2);
        assert_eq!(framed[0].turn, Quarter::Cw90);
        assert!(framed[0].src.width < plain.src.width, "zoomed in");
        assert_eq!(framed[1], plain, "the other cell is unchanged");
    }

    #[test]
    fn titles_and_videos_have_no_parts() {
        let (p, v) = project_with(RefKind::Video, (1920, 1080));
        let title = Clip::title(TitleBackground::Black, Ticks::from_seconds(3));
        assert!(visible_parts(&p, &title, OUT).is_empty());
        let mut clip = photo(v);
        clip.source = clipforge_core::ClipSource::Video {
            in_point: Ticks::ZERO,
            out_point: Ticks::from_seconds(3),
        };
        assert!(visible_parts(&p, &clip, OUT).is_empty());
    }
}
