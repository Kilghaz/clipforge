//! Project file format: JSON with a version number and forward-compatible
//! parsing (unknown fields are ignored, missing new fields get defaults).

use crate::PROJECT_FORMAT_VERSION;
use crate::project::Project;

#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("not a ClipForge project: {0}")]
    Parse(#[from] serde_json::Error),
    #[error(
        "project was saved by a newer ClipForge (format {found}, this build reads up to {supported})"
    )]
    TooNew { found: u32, supported: u32 },
    #[error("project is inconsistent: {0}")]
    Invalid(String),
}

impl Project {
    /// Serialises to pretty JSON. Unused media references are dropped.
    pub fn to_json(&self) -> Result<String, PersistError> {
        let mut copy = self.clone();
        copy.version = PROJECT_FORMAT_VERSION;
        copy.prune_media();
        Ok(serde_json::to_string_pretty(&copy)?)
    }

    /// Parses and validates a project file.
    pub fn from_json(json: &str) -> Result<Project, PersistError> {
        let mut value: serde_json::Value = serde_json::from_str(json)?;
        let captions = take_legacy_captions(&mut value);
        // Texts from before lanes were stored get the rows they showed.
        let needs_lanes = value
            .get("texts")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|a| a.iter().any(|t| t.get("lane").is_none()));
        // Texts from before anchors were stored have no `anchor` key.
        let unanchored: Vec<usize> = value
            .get("texts")
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .enumerate()
                    .filter(|(_, t)| t.get("anchor").is_none())
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
        // Songs from before they could move have no `start` (#37).
        let unplaced_songs: Vec<usize> = value
            .pointer("/music/songs")
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .enumerate()
                    .filter(|(_, s)| s.get("start").is_none())
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
        sizes_to_points(&mut value);
        focus_to_crop(&mut value);
        gaps_to_offsets(&mut value);
        let mut project: Project = serde_json::from_value(value)?;
        if project.version > PROJECT_FORMAT_VERSION {
            return Err(PersistError::TooNew {
                found: project.version,
                supported: PROJECT_FORMAT_VERSION,
            });
        }
        // Volumes above 100 % (allowed before 2026-09-29) become 100 %.
        cap_volumes(&mut project);
        // Old songs play back to back, as they did; trims follow files that
        // got shorter and songs that files made stack move to the end.
        // Before validating: songs all at zero would overlap.
        crate::music::place_back_to_back(&mut project, &unplaced_songs);
        crate::music::repair(&mut project);
        // The migrations compute timeline positions: only on a project that
        // is sound (found by fuzzing: a huge duration overflowed here).
        project.validate().map_err(PersistError::Invalid)?;
        let migrated_captions = !captions.is_empty();
        captions_to_texts(&mut project, captions);
        if needs_lanes || migrated_captions {
            crate::text::assign_lanes(&mut project.texts);
        }
        for (i, t) in crate::text::compact_lanes(&project.texts) {
            project.texts[i] = t;
        }
        let mut project = migrate(project);
        // Texts from before anchors were stored follow the clip under them
        // (captions converted above are new texts and count as such).
        for i in 0..project.texts.len() {
            if (migrated_captions || unanchored.contains(&i)) && project.texts[i].anchor.is_none() {
                let t = &project.texts[i];
                project.texts[i].anchor = project.text_anchor(t.start, t.end());
            }
        }
        project.validate().map_err(PersistError::Invalid)?;
        Ok(project)
    }
}

/// A caption as the milestone-5 preview stored it on a clip.
struct LegacyCaption {
    clip: usize,
    text: String,
    style: String,
}

/// Removes `caption` from every clip (the field was replaced by the text
/// track) and returns what was there.
fn take_legacy_captions(value: &mut serde_json::Value) -> Vec<LegacyCaption> {
    let mut out = Vec::new();
    let Some(clips) = value.get_mut("clips").and_then(|c| c.as_array_mut()) else {
        return out;
    };
    for (i, clip) in clips.iter_mut().enumerate() {
        let Some(obj) = clip.as_object_mut() else {
            continue;
        };
        let Some(caption) = obj.remove("caption") else {
            continue;
        };
        let text = caption.get("text").and_then(|t| t.as_str()).unwrap_or("");
        if text.trim().is_empty() {
            continue;
        }
        out.push(LegacyCaption {
            clip: i,
            text: text.to_owned(),
            style: caption
                .get("style")
                .and_then(|s| s.as_str())
                .unwrap_or("classic")
                .to_owned(),
        });
    }
    out
}

/// The first text-track format stored the size as 1/10 000 of the short
/// side (`size`); now it is points on a 1080-line frame (`points`).
fn sizes_to_points(value: &mut serde_json::Value) {
    let Some(texts) = value.get_mut("texts").and_then(|t| t.as_array_mut()) else {
        return;
    };
    for text in texts {
        let Some(style) = text.get_mut("style").and_then(|s| s.as_object_mut()) else {
            continue;
        };
        if style.contains_key("points") {
            continue;
        }
        if let Some(size) = style.remove("size").and_then(|v| v.as_u64()) {
            let points =
                (size * u64::from(crate::text::TextStyle::REFERENCE_LINES) + 5_000) / 10_000;
            style.insert("points".to_owned(), serde_json::Value::from(points));
        }
    }
}

/// Focus points became crop areas (ADR-0022): the smallest rectangle of the
/// project's aspect around the old ellipse. A media without a known size
/// (or a zero side), or that is not a photo, just loses its focus; a media
/// that already has a crop keeps it.
fn focus_to_crop(value: &mut serde_json::Value) {
    let ratio = value
        .pointer("/settings/aspect")
        .and_then(|a| serde_json::from_value::<crate::settings::Aspect>(a.clone()).ok())
        .unwrap_or_default()
        .ratio();
    let Some(media) = value.get_mut("media").and_then(|m| m.as_object_mut()) else {
        return;
    };
    for m in media.values_mut() {
        let Some(obj) = m.as_object_mut() else {
            continue;
        };
        let Some(focus) = obj.remove("focus") else {
            continue;
        };
        // Only photos have a crop area; a focus on anything else is dropped.
        if obj.contains_key("crop") || obj.get("kind").and_then(|k| k.as_str()) != Some("photo") {
            continue;
        }
        let field = |v: &serde_json::Value, k: &str| {
            v.get(k)
                .and_then(serde_json::Value::as_u64)
                .map(|n| n.min(u64::from(u16::MAX)) as u16)
        };
        let size = obj.get("pixel_size").and_then(|s| {
            let w = s.get(0)?.as_f64()?;
            let h = s.get(1)?.as_f64()?;
            (w > 0.0 && h > 0.0).then_some((w, h))
        });
        let (Some((w, h)), Some(x), Some(y), Some(rx), Some(ry)) = (
            size,
            field(&focus, "x"),
            field(&focus, "y"),
            field(&focus, "rx"),
            field(&focus, "ry"),
        ) else {
            continue;
        };
        let turned = matches!(
            obj.get("rotate").and_then(|r| r.as_str()),
            Some("cw90" | "cw270")
        );
        let aspect = if turned { 1.0 / ratio } else { ratio };
        let area = crate::crop::CropArea::around_ellipse(x, y, rx, ry, w, h, aspect);
        if let Ok(v) = serde_json::to_value(area) {
            obj.insert("crop".to_owned(), v);
        }
    }
}

/// A build of 2026-09-29 stored a positive `gap` before a clip; it is an
/// `offset` now (the clip otherwise stays attached).
fn gaps_to_offsets(value: &mut serde_json::Value) {
    let Some(clips) = value.get_mut("clips").and_then(|c| c.as_array_mut()) else {
        return;
    };
    for clip in clips {
        let Some(obj) = clip.as_object_mut() else {
            continue;
        };
        let Some(gap) = obj.remove("gap") else {
            continue;
        };
        if gap.as_i64().is_some_and(|g| g > 0) && !obj.contains_key("offset") {
            obj.insert("offset".to_owned(), gap);
        }
    }
}

/// Turns old per-clip captions into text items over the same span, with a
/// look close to the old preset.
fn captions_to_texts(project: &mut Project, captions: Vec<LegacyCaption>) {
    use crate::text::{TextAlign, TextItem};
    let places = crate::timeline::placements(&project.clips);
    for c in captions {
        let Some(place) = places.get(c.clip) else {
            continue;
        };
        let mut t = TextItem::new(c.text, place.start, place.duration());
        match c.style.as_str() {
            "headline" => {
                t.style.points = 108;
                t.style.bold = true;
            }
            "banner" => {
                t.y = 8_600;
                t.width = 9_000;
                t.style.points = 48;
                t.style.shadow = false;
                t.style.background = Some([0, 0, 0, 150]);
            }
            "corner" => {
                t.x = 2_800;
                t.y = 9_000;
                t.width = 5_000;
                t.style.points = 37;
                t.style.align = TextAlign::Left;
            }
            _ => {
                t.y = 8_500;
                t.style.points = 56;
                t.style.bold = true;
            }
        }
        if t.validate().is_ok() {
            project.texts.push(t);
        }
    }
}

/// Upgrades older documents in place. Nothing to do for version 1.
fn cap_volumes(project: &mut Project) {
    let max = crate::project::MAX_VOLUME_PERCENT;
    for c in &mut project.clips {
        c.volume_percent = c.volume_percent.min(max);
    }
    project.music.volume_percent = project.music.volume_percent.min(max);
}

fn migrate(mut project: Project) -> Project {
    project.version = PROJECT_FORMAT_VERSION;
    project
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_from_before_placement_open_back_to_back() {
        let mut p = Project::new();
        for secs in [7, 5, 6] {
            let m = crate::project::MediaRef {
                duration: Some(Ticks::from_seconds(secs)),
                ..crate::project::MediaRef::new(crate::MediaId::new(), crate::RefKind::Audio, "/a")
            };
            p.music.songs.push(crate::Song::new(m.id));
            p.media.insert(m.id, m);
        }
        // An older file: no `start` on any song (all at zero would be three
        // songs at once).
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        for s in v["music"]["songs"].as_array_mut().unwrap() {
            s.as_object_mut().unwrap().remove("start");
        }
        let back = Project::from_json(&v.to_string()).unwrap();
        let starts: Vec<Ticks> = back.music.songs.iter().map(|s| s.start).collect();
        assert_eq!(starts, [0, 7, 12].map(Ticks::from_seconds));
        let again = Project::from_json(&back.to_json().unwrap()).unwrap();
        assert_eq!(again, back, "placed songs load unchanged");
    }

    #[test]
    fn trims_past_a_shorter_file_end_with_it() {
        let mut p = Project::new();
        let mut m =
            crate::project::MediaRef::new(crate::MediaId::new(), crate::RefKind::Audio, "/a");
        m.duration = Some(Ticks::from_seconds(10));
        let mut song = crate::Song::new(m.id);
        song.source_in = Ticks::from_seconds(2);
        song.source_out = Some(Ticks::from_seconds(9));
        p.music.songs.push(song);
        p.media.insert(m.id, m.clone());
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        v["media"][m.id.to_string()]["duration"] =
            serde_json::to_value(Ticks::from_seconds(5)).unwrap();
        let back = Project::from_json(&v.to_string()).unwrap();
        assert_eq!(back.music.songs[0].source_out, Some(Ticks::from_seconds(5)));
    }

    #[test]
    fn a_longer_file_that_stacks_three_songs_opens_with_one_moved_to_the_end() {
        let mut p = Project::new();
        let mut first = None;
        for start in [0, 6, 9] {
            let m = crate::project::MediaRef {
                duration: Some(Ticks::from_seconds(6)),
                ..crate::project::MediaRef::new(crate::MediaId::new(), crate::RefKind::Audio, "/a")
            };
            first.get_or_insert(m.id);
            p.music
                .songs
                .push(crate::Song::at(m.id, Ticks::from_seconds(start)));
            p.media.insert(m.id, m);
        }
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        let first = first.unwrap();
        v["media"][first.to_string()]["duration"] =
            serde_json::to_value(Ticks::from_seconds(20)).unwrap();
        let back = Project::from_json(&v.to_string()).unwrap();
        let starts: Vec<Ticks> = back.music.songs.iter().map(|s| s.start).collect();
        assert_eq!(starts, [0, 6, 20].map(Ticks::from_seconds));
    }

    #[test]
    fn lane_gaps_are_closed_on_load() {
        let mut p = Project::new();
        for (i, lane) in [0u8, 3].into_iter().enumerate() {
            let mut t = crate::TextItem::new("x", Ticks::from_seconds(i as i64), Ticks::SECOND);
            t.lane = lane;
            p.texts.push(t);
        }
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(
            back.texts.iter().map(|t| t.lane).collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(back.texts[1].id, p.texts[1].id);
        let again = Project::from_json(&back.to_json().unwrap()).unwrap();
        assert_eq!(again, back, "compact lanes load unchanged");
    }

    #[test]
    fn texts_from_before_anchors_follow_the_clip_under_them() {
        let mut p = Project::new();
        let m = crate::project::MediaRef::new(crate::MediaId::new(), crate::RefKind::Photo, "/p");
        p.media.insert(m.id, m.clone());
        p.clips
            .push(crate::Clip::photo(m.id, Ticks::from_seconds(3)));
        p.clips
            .push(crate::Clip::photo(m.id, Ticks::from_seconds(3)));
        p.texts.push(crate::TextItem::new(
            "x",
            Ticks::from_seconds(4),
            Ticks::SECOND,
        ));
        // An older file: no `anchor` key at all.
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        v["texts"][0].as_object_mut().unwrap().remove("anchor");
        let back = Project::from_json(&v.to_string()).unwrap();
        let a = back.texts[0].anchor.unwrap();
        assert_eq!((a.clip, a.offset), (p.clips[1].id, Ticks::SECOND));
        // A free text written by this version stays free.
        let free = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(free.texts[0].anchor, None);
    }

    #[test]
    fn texts_without_lanes_get_the_rows_they_showed() {
        let mut p = Project::new();
        for (start, len) in [(0, 4), (2, 4), (5, 2)] {
            p.texts.push(crate::TextItem::new(
                "t",
                Ticks::from_seconds(start),
                Ticks::from_seconds(len),
            ));
        }
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        for t in v["texts"].as_array_mut().unwrap() {
            t.as_object_mut().unwrap().remove("lane");
        }
        let back = Project::from_json(&v.to_string()).unwrap();
        assert_eq!(
            back.texts.iter().map(|t| t.lane).collect::<Vec<_>>(),
            [0, 1, 0]
        );
        // Stored lanes are kept, apart from closing gaps (lane 3 -> 2).
        let mut q = back;
        q.texts[2].lane = 3;
        let again = Project::from_json(&q.to_json().unwrap()).unwrap();
        assert_eq!(again.texts[2].lane, 2);
    }

    #[test]
    fn volumes_above_100_percent_load_as_100() {
        let mut p = Project::new();
        let id = crate::ids::MediaId::new();
        p.media.insert(
            id,
            crate::project::MediaRef {
                duration: Some(Ticks::SECOND),
                name: "v".into(),
                ..MediaRef::new(id, crate::project::RefKind::Video, "/v.mov")
            },
        );
        let mut clip = crate::Clip::video(id, Ticks::SECOND);
        clip.volume_percent = 180;
        p.clips.push(clip);
        p.music.volume_percent = 150;
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(back.clips[0].volume_percent, 100);
        assert_eq!(back.music.volume_percent, 100);
        assert!((back.clips[0].gain() - 1.0).abs() < f32::EPSILON);
    }

    /// Found by fuzzing: a duration of `i64::MAX` overflowed the timeline
    /// sums; a zero frame-rate denominator would divide by zero.
    #[test]
    fn out_of_range_times_and_frame_rates_are_rejected() {
        let mut p = Project::new();
        p.clips.push(crate::Clip::title(
            crate::project::TitleBackground::Blue,
            Ticks::SECOND,
        ));
        let good = p.to_json().unwrap();
        let huge = good.replacen("705600000", &i64::MAX.to_string(), 1);
        assert_ne!(huge, good, "the fixture has a duration to replace");
        assert!(Project::from_json(&huge).is_err());
        let mut v: serde_json::Value = serde_json::from_str(&good).unwrap();
        v["settings"]["frame_rate"] = serde_json::json!({"num": 30, "den": 0});
        assert!(Project::from_json(&v.to_string()).is_err());
        v["settings"]["frame_rate"] = serde_json::json!({"num": 100000, "den": 1});
        assert!(
            Project::from_json(&v.to_string()).is_err(),
            "absurd rates too"
        );
        assert!(Project::from_json(&good).is_ok());
    }
    use crate::command::Command;
    use crate::ids::MediaId;
    use crate::project::{Clip, MediaRef, RefKind};
    use crate::time::Ticks;

    fn sample() -> Project {
        let mut p = Project::new();
        p.name = "Holiday".into();
        let m = MediaRef {
            fingerprint_hash: 42,
            size: 1234,
            pixel_size: Some((4032, 3024)),
            captured_at_ms: Some(1_700_000_000_000),
            ..MediaRef::new(MediaId::new(), RefKind::Photo, "/photos/a.jpg")
        };
        let unused = MediaRef {
            id: MediaId::new(),
            ..m.clone()
        };
        Command::InsertClips {
            entries: vec![(0, Clip::photo(m.id, Ticks::from_seconds(3)))],
            media: vec![m, unused],
        }
        .apply(&mut p)
        .unwrap();
        p
    }

    #[test]
    fn round_trips_and_prunes_unused_media() {
        let p = sample();
        assert_eq!(p.media.len(), 2);
        let json = p.to_json().unwrap();
        let back = Project::from_json(&json).unwrap();
        assert_eq!(back.media.len(), 1);
        assert_eq!(back.clips, p.clips);
        assert_eq!(back.name, "Holiday");
        assert!(json.contains("\"version\": 1"));
    }

    #[test]
    fn unknown_fields_are_ignored_and_missing_fields_defaulted() {
        let json = r#"{"version":1,"settings":{"aspect":"landscape16x9","frame_rate":{"num":30,"den":1},"default_photo_duration":2822400000},"future":true}"#;
        let p = Project::from_json(json).unwrap();
        assert!(p.clips.is_empty());
        assert_eq!(p.settings.default_photo_duration, Ticks::from_seconds(4));
    }

    #[test]
    fn rejects_newer_and_invalid_files() {
        let mut p = sample();
        p.version = 99;
        let json = serde_json::to_string(&p).unwrap();
        assert!(matches!(
            Project::from_json(&json),
            Err(PersistError::TooNew { found: 99, .. })
        ));

        let mut p = sample();
        p.clips[0].media = MediaId::new();
        let json = serde_json::to_string(&p).unwrap();
        assert!(matches!(
            Project::from_json(&json),
            Err(PersistError::Invalid(_))
        ));

        assert!(matches!(
            Project::from_json("{not json"),
            Err(PersistError::Parse(_))
        ));
    }

    #[test]
    fn old_captions_become_texts_on_load() {
        let mut p = sample();
        let m = p.media.values().next().unwrap().id;
        Command::InsertClips {
            entries: vec![(1, Clip::photo(m, Ticks::from_seconds(4)))],
            media: vec![],
        }
        .apply(&mut p)
        .unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        value["clips"][1]["caption"] = serde_json::json!({"text": "Rome", "style": "banner"});
        value["clips"][0]["caption"] = serde_json::json!({"text": "  ", "style": "classic"});
        let back = Project::from_json(&value.to_string()).unwrap();
        assert_eq!(back.texts.len(), 1, "empty captions are dropped");
        let t = &back.texts[0];
        assert_eq!(t.text, "Rome");
        assert_eq!(
            (t.start, t.duration),
            (Ticks::from_seconds(3), Ticks::from_seconds(4))
        );
        assert!(t.style.background.is_some());
        assert_eq!(back.clips, p.clips);
    }

    #[test]
    fn first_text_format_sizes_become_points() {
        let mut p = sample();
        Command::InsertTexts {
            entries: vec![(
                0,
                crate::text::TextItem::new("Hi", Ticks::ZERO, Ticks::SECOND),
            )],
        }
        .apply(&mut p)
        .unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        let style = value["texts"][0]["style"].as_object_mut().unwrap();
        style.remove("points");
        style.insert("size".into(), serde_json::json!(600));
        style.insert("font".into(), serde_json::json!("caveat"));
        let back = Project::from_json(&value.to_string()).unwrap();
        assert_eq!(back.texts[0].style.points, 65);
        assert_eq!(back.texts[0].style.font, "Caveat");
    }

    #[test]
    fn a_gap_from_the_first_gap_build_becomes_an_offset() {
        let mut p = sample();
        let m = p.clips[0].media;
        p.clips.truncate(1);
        p.clips.push(Clip::photo(m, Ticks::SECOND));
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        v["clips"][0]["gap"] = serde_json::Value::from(0);
        v["clips"][1]["gap"] = serde_json::Value::from(Ticks::SECOND.flicks());
        let back = Project::from_json(&v.to_string()).unwrap();
        assert_eq!(back.clips[0].offset, None);
        assert_eq!(back.clips[1].offset, Some(Ticks::SECOND));
    }

    fn project_with_focus(aspect: &str, rotate: Option<&str>, pixel: bool) -> serde_json::Value {
        let mut p = sample();
        let id = p.clips[0].media;
        let m = p.media.get_mut(&id).unwrap();
        m.kind = crate::project::RefKind::Photo;
        m.pixel_size = Some((4000, 3000));
        let mut v: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
        v["settings"]["aspect"] = aspect.into();
        let media = &mut v["media"][id.to_string()];
        media["focus"] = serde_json::json!({"x": 5000, "y": 5000, "rx": 1500, "ry": 1500});
        if let Some(r) = rotate {
            media["rotate"] = r.into();
        }
        if !pixel {
            media.as_object_mut().unwrap().remove("pixel_size");
        }
        v
    }

    fn only_media(p: &Project) -> &crate::project::MediaRef {
        p.media.values().next().unwrap()
    }

    fn media_json(v: &mut serde_json::Value) -> &mut serde_json::Value {
        v["media"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap()
    }

    #[test]
    fn a_focus_becomes_a_crop_area_of_the_projects_aspect() {
        let v = project_with_focus("landscape16x9", None, true);
        let back = Project::from_json(&v.to_string()).unwrap();
        let m = only_media(&back);
        let c = m.crop.unwrap();
        assert!((c.pixel_aspect(4000.0, 3000.0) - 16.0 / 9.0).abs() < 0.02);
        assert!(!back.to_json().unwrap().contains("\"focus\""));
    }

    #[test]
    fn a_focus_in_a_portrait_project_becomes_a_portrait_area() {
        let v = project_with_focus("portrait9x16", None, true);
        let back = Project::from_json(&v.to_string()).unwrap();
        let c = only_media(&back).crop.unwrap();
        assert!((c.pixel_aspect(4000.0, 3000.0) - 9.0 / 16.0).abs() < 0.02);
    }

    #[test]
    fn a_turned_photo_gets_the_inverted_aspect() {
        let v = project_with_focus("landscape16x9", Some("cw90"), true);
        let back = Project::from_json(&v.to_string()).unwrap();
        let c = only_media(&back).crop.unwrap();
        assert!((c.pixel_aspect(4000.0, 3000.0) - 9.0 / 16.0).abs() < 0.02);
    }

    #[test]
    fn a_focus_without_a_known_size_is_just_dropped() {
        let v = project_with_focus("landscape16x9", None, false);
        let back = Project::from_json(&v.to_string()).unwrap();
        let m = only_media(&back);
        assert!(m.crop.is_none());
    }

    #[test]
    fn an_existing_crop_wins_over_a_focus() {
        let mut v = project_with_focus("landscape16x9", None, true);
        let whole = serde_json::to_value(crate::crop::CropArea::WHOLE).unwrap();
        let media = v["media"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap();
        media["crop"] = whole;
        let back = Project::from_json(&v.to_string()).unwrap();
        let m = only_media(&back);
        assert_eq!(m.crop, Some(crate::crop::CropArea::WHOLE));
    }

    #[test]
    fn the_converted_crop_contains_the_ellipse_and_is_centred() {
        let v = project_with_focus("landscape16x9", None, true);
        let back = Project::from_json(&v.to_string()).unwrap();
        let c = only_media(&back).crop.unwrap();
        let (x, y, w, h) = c.in_pixels(4000.0, 3000.0);
        // Ellipse: centre (2000, 1500), radius 15 % of 3000 = 450.
        assert!(x <= 1550.0 && x + w >= 2450.0 && y <= 1050.0 && y + h >= 1950.0);
        assert!((x + w / 2.0 - 2000.0).abs() < 2.0 && (y + h / 2.0 - 1500.0).abs() < 2.0);
    }

    #[test]
    fn portrait_projects_with_turned_photos_get_the_shown_aspect() {
        // 9:16 project, photo turned by 90 degrees: the area is 16:9 in the file.
        for (turn, want) in [
            ("cw90", 16.0 / 9.0),
            ("cw270", 16.0 / 9.0),
            ("cw180", 9.0 / 16.0),
        ] {
            let v = project_with_focus("portrait9x16", Some(turn), true);
            let back = Project::from_json(&v.to_string()).unwrap();
            let c = only_media(&back).crop.unwrap();
            assert!(
                (c.pixel_aspect(4000.0, 3000.0) - want).abs() < 0.02,
                "{turn}"
            );
        }
        let v = project_with_focus("landscape16x9", Some("cw270"), true);
        let back = Project::from_json(&v.to_string()).unwrap();
        let c = only_media(&back).crop.unwrap();
        assert!((c.pixel_aspect(4000.0, 3000.0) - 9.0 / 16.0).abs() < 0.02);
    }

    #[test]
    fn converting_twice_changes_nothing() {
        let v = project_with_focus("landscape16x9", None, true);
        let first = Project::from_json(&v.to_string()).unwrap();
        let json = first.to_json().unwrap();
        assert!(!json.contains("\"focus\""));
        let second = Project::from_json(&json).unwrap();
        assert_eq!(only_media(&second).crop, only_media(&first).crop);
        assert!(only_media(&first).crop.is_some());
    }

    #[test]
    fn a_focus_with_odd_fields_or_a_zero_size_is_dropped() {
        let mut v = project_with_focus("landscape16x9", None, true);
        media_json(&mut v)["focus"]["x"] = "left".into();
        let m = Project::from_json(&v.to_string()).unwrap();
        assert!(only_media(&m).crop.is_none());
        for size in [
            serde_json::json!([0, 0]),
            serde_json::json!([4000, 0]),
            serde_json::json!([-5, 10]),
        ] {
            let mut v = project_with_focus("landscape16x9", None, true);
            media_json(&mut v)["pixel_size"] = size;
            if let Ok(m) = Project::from_json(&v.to_string()) {
                assert!(only_media(&m).crop.is_none());
            }
        }
    }

    #[test]
    fn a_focus_on_a_video_is_dropped_and_the_project_loads() {
        let mut v = project_with_focus("landscape16x9", None, true);
        media_json(&mut v)["kind"] = "video".into();
        let back = Project::from_json(&v.to_string()).unwrap();
        assert!(only_media(&back).crop.is_none());
    }

    #[test]
    fn a_literal_v0_4_file_loads() {
        let json = r#"{
            "version": 1,
            "settings": {"aspect": "portrait9x16", "frame_rate": {"num": 30, "den": 1},
                         "default_photo_duration": 2822400000},
            "media": {
                "00000000-0000-0000-0000-000000000001": {
                    "id": "00000000-0000-0000-0000-000000000001",
                    "kind": "photo", "path": "/p/a.jpg",
                    "fingerprint_hash": 1, "size": 1,
                    "pixel_size": [4000, 3000],
                    "focus": {"x": 5000, "y": 5000, "rx": 1500, "ry": 1500}
                }
            },
            "clips": []
        }"#;
        let p = Project::from_json(json).unwrap();
        let m = only_media(&p);
        assert!(m.cleaned.is_none());
        assert!((m.crop.unwrap().pixel_aspect(4000.0, 3000.0) - 9.0 / 16.0).abs() < 0.02);
        assert_eq!(p.export_resolution, None);
    }
}
