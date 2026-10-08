//! The release pipeline lives in `.github/workflows/ci.yml` (ADR-0018). There
//! is no YAML crate in the tree, so these are plain string checks that keep
//! the load-bearing pieces from being edited away by accident.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

fn ci_yml() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows/ci.yml");
    std::fs::read_to_string(path).expect("ci.yml is readable")
}

#[test]
fn release_pipeline_pieces_are_present() {
    let yml = ci_yml();
    for needle in [
        "release-plan:",
        "publish:",
        "fetch-depth: 0",
        "contents: write",
        "cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
        "group: release-publish",
        "cancel-in-progress: false",
        "set-version",
        "SHA256SUMS.txt",
        "--prerelease",
    ] {
        assert!(yml.contains(needle), "ci.yml lacks `{needle}`");
    }
}

#[test]
fn ci_yml_has_no_tabs() {
    assert!(
        !ci_yml().contains('\t'),
        "YAML must not contain tab characters"
    );
}
