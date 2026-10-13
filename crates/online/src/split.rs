//! Splitting a slideshow's length into tracks ElevenLabs can generate.

/// Shortest track the music endpoint accepts.
pub const MIN_TRACK_MS: u64 = 3_000;
/// Longest track the music endpoint accepts (5 minutes).
pub const MAX_TRACK_MS: u64 = 300_000;

/// Lengths of the fewest equal consecutive tracks that cover `show_ms`, each
/// within [`MIN_TRACK_MS`]`..=`[`MAX_TRACK_MS`]. Lengths differ by at most
/// one millisecond and add up to `show_ms` exactly (a show shorter than the
/// minimum gets one minimum-length track). An empty show needs no music.
#[must_use]
pub fn track_lengths(show_ms: u64) -> Vec<u64> {
    if show_ms == 0 {
        return Vec::new();
    }
    if show_ms < MIN_TRACK_MS {
        return vec![MIN_TRACK_MS];
    }
    let count = show_ms.div_ceil(MAX_TRACK_MS);
    let base = show_ms / count;
    let longer = show_ms % count;
    (0..count).map(|i| base + u64::from(i < longer)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn short_show_gets_one_track_of_its_length() {
        assert_eq!(track_lengths(90_000), vec![90_000]);
        assert_eq!(track_lengths(MAX_TRACK_MS), vec![MAX_TRACK_MS]);
    }

    #[test]
    fn long_show_gets_equal_consecutive_tracks() {
        assert_eq!(track_lengths(MAX_TRACK_MS + 2), vec![150_001, 150_001]);
        assert_eq!(track_lengths(12 * 60_000), vec![240_000; 3]);
    }

    #[test]
    fn tiny_and_empty_shows() {
        assert_eq!(track_lengths(0), Vec::<u64>::new());
        assert_eq!(track_lengths(1_000), vec![MIN_TRACK_MS]);
    }

    proptest! {
        #[test]
        fn tracks_cover_the_show_within_limits_and_are_fewest(show_ms in 1u64..10 * 3_600_000) {
            let tracks = track_lengths(show_ms);
            let sum: u64 = tracks.iter().sum();
            prop_assert!(sum >= show_ms);
            if show_ms >= MIN_TRACK_MS {
                prop_assert_eq!(sum, show_ms);
            }
            for t in &tracks {
                prop_assert!((MIN_TRACK_MS..=MAX_TRACK_MS).contains(t));
            }
            // Fewest: one track less could not cover the show.
            let n = tracks.len() as u64;
            prop_assert!((n - 1) * MAX_TRACK_MS < show_ms);
            let (min, max) = (tracks.iter().min().unwrap(), tracks.iter().max().unwrap());
            prop_assert!(max - min <= 1);
        }
    }
}
