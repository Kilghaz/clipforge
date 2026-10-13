//! Pure view logic for the "Generate music" window (#18, ADR-0019): the
//! track plan for the show, which state the window is in, what the buttons
//! may do, and which message an error shows. No Slint here; the wording
//! lives in `generate_music_window.slint` and `settings.slint`.

use clipforge_core::Ticks;
use clipforge_online::{GenerateError, Model, MusicError, track_lengths};

/// What the window shows. The numbers are the `GenerateState.status`
/// values in Slint.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// Describe the music and start.
    Compose = 0,
    /// Tracks are being generated.
    Running = 1,
    /// Finished: listen, then Add or Discard.
    Result = 2,
    /// Generation failed; the form is usable again.
    Failed = 3,
    /// Add was chosen; waiting for the library to read the tracks.
    Adding = 4,
}

impl Status {
    #[must_use]
    pub(crate) fn code(self) -> i32 {
        self as i32
    }

    /// The form (description, vocals, model) can be edited.
    #[must_use]
    pub(crate) fn form_enabled(self) -> bool {
        matches!(self, Status::Compose | Status::Failed)
    }
}

/// The tracks a show of length `show` needs: their lengths in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub lengths_ms: Vec<u64>,
}

impl Plan {
    #[must_use]
    pub(crate) fn for_show(show: Ticks) -> Plan {
        Plan {
            lengths_ms: track_lengths(ticks_to_ms(show)),
        }
    }

    #[must_use]
    pub(crate) fn count(&self) -> usize {
        self.lengths_ms.len()
    }

    /// Length of each track (the longest, they differ by 1 ms at most).
    #[must_use]
    pub(crate) fn each(&self) -> Ticks {
        ms_to_ticks(self.lengths_ms.iter().copied().max().unwrap_or(0))
    }

    #[must_use]
    pub(crate) fn total(&self) -> Ticks {
        ms_to_ticks(self.lengths_ms.iter().sum())
    }
}

/// Milliseconds, rounded up so the music never ends before the show.
#[must_use]
pub(crate) fn ticks_to_ms(t: Ticks) -> u64 {
    const FLICKS_PER_MS: u64 = clipforge_core::time::FLICKS_PER_SECOND.unsigned_abs() / 1000;
    u64::try_from(t.flicks().max(0))
        .unwrap_or(0)
        .div_ceil(FLICKS_PER_MS)
}

#[must_use]
pub(crate) fn ms_to_ticks(ms: u64) -> Ticks {
    Ticks::from_millis(i64::try_from(ms).unwrap_or(i64::MAX / 1_000_000))
}

/// Whether "Generate" may start.
#[must_use]
pub(crate) fn can_generate(description: &str, has_key: bool, plan: &Plan, status: Status) -> bool {
    status.form_enabled() && has_key && plan.count() > 0 && !description.trim().is_empty()
}

/// A pasted key without surrounding blanks; `None` if nothing is left.
#[must_use]
pub(crate) fn normalize_key(input: &str) -> Option<String> {
    let key = input.trim();
    (!key.is_empty()).then(|| key.to_owned())
}

/// The last four characters of a key, so the user recognises which key is
/// stored without the window showing it.
#[must_use]
pub(crate) fn key_hint(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 8 {
        return "••••".to_owned();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••{tail}")
}

/// Position of the model in the dropdown (newest first); unknown ids fall
/// back to the default model.
#[must_use]
pub(crate) fn model_index(id: &str) -> usize {
    let model = Model::from_id(id).unwrap_or_default();
    Model::ALL.iter().position(|m| *m == model).unwrap_or(0)
}

#[must_use]
pub(crate) fn model_at(index: i32) -> Model {
    usize::try_from(index)
        .ok()
        .and_then(|i| Model::ALL.get(i).copied())
        .unwrap_or_default()
}

/// Which message the window shows for an error (`GenerateState.error`):
/// 1 invalid key, 2 no network, 3 quota used up, 4 plan or key without music,
/// 5 busy, 6 description rejected, 7 request not accepted, 8 service error,
/// 9 could not save, 10 the slideshow is empty, 11 no key stored (the window
/// shows its "API key needed" state), 12 the generated music could not be
/// read (nothing added). 0 is no error (cancelled).
#[must_use]
pub(crate) fn error_code(error: &GenerateError) -> i32 {
    match error {
        GenerateError::Cancelled => 0,
        GenerateError::Music(e) => match e {
            MusicError::InvalidKey => 1,
            MusicError::Network(_) => 2,
            MusicError::Quota => 3,
            MusicError::NotInPlan => 4,
            MusicError::Busy => 5,
            MusicError::RejectedPrompt { .. } => 6,
            MusicError::Invalid(_) => 7,
            MusicError::Service { .. } => 8,
        },
        GenerateError::Write(_) => 9,
        GenerateError::Empty => 10,
        GenerateError::NoKey => 11,
    }
}

/// The rewritten description ElevenLabs offers for a rejected one.
#[must_use]
pub(crate) fn suggestion(error: &GenerateError) -> Option<&str> {
    match error {
        GenerateError::Music(MusicError::RejectedPrompt { suggestion }) => suggestion.as_deref(),
        _ => None,
    }
}

/// `GenerateState.error` when no generated track could be read after Add.
pub(crate) const ERROR_UNREADABLE: i32 = 12;

/// How far the library got with one generated track after Add.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrackProbe {
    Ready,
    Failed,
    Waiting,
}

/// What to do with the generated tracks after Add, checked each tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AddDecision {
    /// Some are still being read: ask again later.
    Wait,
    /// Add these (indices, in order) as one command; remove and delete the
    /// others. `add` empty means nothing could be added.
    Finish { add: Vec<usize>, drop: Vec<usize> },
}

/// Waits until every track is read (or `timed_out`), so all readable
/// tracks go on the music track together, in one undo step.
#[must_use]
pub(crate) fn add_decision(probes: &[TrackProbe], timed_out: bool) -> AddDecision {
    if !timed_out && probes.contains(&TrackProbe::Waiting) {
        return AddDecision::Wait;
    }
    let (add, drop) = (0..probes.len()).partition(|&i| probes[i] == TrackProbe::Ready);
    AddDecision::Finish { add, drop }
}

/// Overall progress in `0..=1` from the job's progress.
#[must_use]
pub(crate) fn fraction(progress: &clipforge_jobs::Progress) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    progress.fraction().map_or(0.0, |f| f as f32)
}

/// Which track (1-based) is being generated at `fraction` of `count`.
#[must_use]
pub(crate) fn current_track(fraction: f32, count: usize) -> usize {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let i = (fraction.clamp(0.0, 1.0) * count as f32).floor() as usize;
    (i + 1).min(count.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_for_a_short_show_is_one_track_of_its_length() {
        let plan = Plan::for_show(Ticks::from_seconds(150));
        assert_eq!(plan.lengths_ms, vec![150_000]);
        assert_eq!(plan.count(), 1);
        assert_eq!(plan.each(), Ticks::from_seconds(150));
        assert_eq!(plan.total(), Ticks::from_seconds(150));
    }

    #[test]
    fn plan_for_a_long_show_counts_tracks_and_minutes() {
        let plan = Plan::for_show(Ticks::from_seconds(12 * 60));
        assert_eq!(plan.count(), 3);
        assert_eq!(plan.each(), Ticks::from_seconds(4 * 60));
        assert_eq!(plan.total(), Ticks::from_seconds(12 * 60));
        assert_eq!(Plan::for_show(Ticks::ZERO).count(), 0);
    }

    #[test]
    fn ticks_round_up_to_whole_milliseconds() {
        assert_eq!(ticks_to_ms(Ticks::from_millis(1500)), 1500);
        assert_eq!(ticks_to_ms(Ticks::from_flicks(1)), 1);
        assert_eq!(ticks_to_ms(Ticks::from_flicks(-5)), 0);
    }

    #[test]
    fn generate_needs_key_description_clips_and_an_idle_form() {
        let plan = Plan::for_show(Ticks::from_seconds(60));
        assert!(can_generate("calm piano", true, &plan, Status::Compose));
        assert!(can_generate("calm piano", true, &plan, Status::Failed));
        assert!(!can_generate("  ", true, &plan, Status::Compose));
        assert!(!can_generate("calm piano", false, &plan, Status::Compose));
        assert!(!can_generate(
            "calm piano",
            true,
            &Plan::for_show(Ticks::ZERO),
            Status::Compose
        ));
        for busy in [Status::Running, Status::Result, Status::Adding] {
            assert!(!can_generate("calm piano", true, &plan, busy));
        }
    }

    #[test]
    fn keys_are_trimmed_and_only_hinted() {
        assert_eq!(normalize_key("  sk_abc \n").as_deref(), Some("sk_abc"));
        assert_eq!(normalize_key(" \t"), None);
        assert_eq!(key_hint("sk_0123456789abcd"), "••••abcd");
        assert_eq!(key_hint("short"), "••••");
    }

    #[test]
    fn models_map_to_dropdown_positions() {
        assert_eq!(model_index("music_v2_5"), 0);
        assert_eq!(model_index("music_v1"), 2);
        assert_eq!(model_index("unknown"), 0);
        assert_eq!(model_at(1), Model::V2);
        assert_eq!(model_at(-1), Model::V2_5);
        assert_eq!(model_at(9), Model::V2_5);
    }

    #[test]
    fn every_error_has_its_own_message() {
        let errors = [
            GenerateError::Music(MusicError::InvalidKey),
            GenerateError::Music(MusicError::Network(String::new())),
            GenerateError::Music(MusicError::Quota),
            GenerateError::Music(MusicError::NotInPlan),
            GenerateError::Music(MusicError::Busy),
            GenerateError::Music(MusicError::RejectedPrompt { suggestion: None }),
            GenerateError::Music(MusicError::Invalid(String::new())),
            GenerateError::Music(MusicError::Service {
                status: 500,
                message: String::new(),
            }),
            GenerateError::Write(String::new()),
            GenerateError::Empty,
            GenerateError::NoKey,
        ];
        let codes: Vec<i32> = errors.iter().map(error_code).collect();
        assert_eq!(codes, (1..=11).collect::<Vec<_>>());
        assert_eq!(error_code(&GenerateError::Cancelled), 0);
    }

    #[test]
    fn suggestion_only_for_rejected_descriptions() {
        let rejected = GenerateError::Music(MusicError::RejectedPrompt {
            suggestion: Some("bright pop".into()),
        });
        assert_eq!(suggestion(&rejected), Some("bright pop"));
        assert_eq!(suggestion(&GenerateError::Empty), None);
    }

    #[test]
    fn tracks_read_in_different_ticks_are_added_together() {
        use TrackProbe::{Failed, Ready, Waiting};
        // Tick 1: one read, two waiting. Tick 2: two read. Tick 3: all.
        assert_eq!(
            add_decision(&[Ready, Waiting, Waiting], false),
            AddDecision::Wait
        );
        assert_eq!(
            add_decision(&[Ready, Ready, Waiting], false),
            AddDecision::Wait
        );
        assert_eq!(
            add_decision(&[Ready, Ready, Ready], false),
            AddDecision::Finish {
                add: vec![0, 1, 2],
                drop: vec![]
            }
        );
        // A failed probe does not hold the others back once all are done.
        assert_eq!(add_decision(&[Failed, Waiting], false), AddDecision::Wait);
        assert_eq!(
            add_decision(&[Ready, Failed, Ready], false),
            AddDecision::Finish {
                add: vec![0, 2],
                drop: vec![1]
            }
        );
    }

    #[test]
    fn timeout_adds_only_the_readable_tracks() {
        use TrackProbe::{Ready, Waiting};
        assert_eq!(
            add_decision(&[Waiting, Ready, Waiting], true),
            AddDecision::Finish {
                add: vec![1],
                drop: vec![0, 2]
            }
        );
    }

    #[test]
    fn nothing_readable_adds_nothing() {
        use TrackProbe::{Failed, Waiting};
        assert_eq!(
            add_decision(&[Failed, Failed], false),
            AddDecision::Finish {
                add: vec![],
                drop: vec![0, 1]
            }
        );
        assert_eq!(
            add_decision(&[Waiting], true),
            AddDecision::Finish {
                add: vec![],
                drop: vec![0]
            }
        );
    }

    #[test]
    fn current_track_follows_the_fraction() {
        assert_eq!(current_track(0.0, 3), 1);
        assert_eq!(current_track(0.34, 3), 2);
        assert_eq!(current_track(1.0, 3), 3);
        assert_eq!(current_track(0.5, 0), 1);
    }
}
