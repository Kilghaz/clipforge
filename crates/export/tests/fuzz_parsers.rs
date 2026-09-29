//! Fuzzing what ffmpeg prints (M8): progress blocks and the encoder list
//! come from an external program and must never crash the export.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use clipforge_export::EncoderCatalog;
use clipforge_export::progress::ProgressParser;
use proptest::prelude::*;

fn line() -> impl Strategy<Value = String> {
    prop_oneof![
        "(frame|out_time_us|out_time_ms|total_size|speed|progress|fps|bitrate)=[-0-9a-zA-Z.:x]{0,24}",
        ".{0,80}",
        Just("progress=end".to_owned()),
        Just("frame=".to_owned()),
        Just("=".to_owned()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES").ok().and_then(|c| c.parse().ok()).unwrap_or(512),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn progress_output_of_any_shape_never_panics(lines in prop::collection::vec(line(), 0..40)) {
        let mut parser = ProgressParser::new();
        for l in &lines {
            let _ = parser.feed(l);
        }
    }

    #[test]
    fn encoder_listings_of_any_shape_never_panic(text in "(.{0,60}\n){0,20}") {
        let catalog = EncoderCatalog::parse(&text);
        let _ = catalog.pick(clipforge_export::Codec::H264, true);
    }
}
