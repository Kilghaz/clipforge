//! The Windows installer's own pages (reinstall page, "app is running",
//! desktop shortcut, uninstaller options) have German text.
//!
//! cargo-packager ships translations for these strings in a few languages,
//! but not in German, so they showed up empty. We provide our own file and
//! point `custom-language-file` at it. These tests keep that file complete.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::Path;

/// Every string of cargo-packager 0.11.8's NSIS strings file, with the
/// placeholders its English text contains (from its `English.nsh`).
/// Copied by hand: when upgrading cargo-packager, compare this list with the
/// new `src/package/nsis/languages/English.nsh` and extend `German.nsh`.
const EXPECTED: &[(&str, &[&str])] = &[
    ("addOrReinstall", &[]),
    ("alreadyInstalled", &[]),
    ("alreadyInstalledLong", &["${PRODUCTNAME}", "${VERSION}"]),
    ("appRunning", &["${PRODUCTNAME}"]),
    ("appRunningOkKill", &["${PRODUCTNAME}", "$\\n"]),
    ("chooseMaintenanceOption", &[]),
    ("choowHowToInstall", &["${PRODUCTNAME}"]),
    ("createDesktop", &[]),
    ("dontUninstall", &[]),
    ("dontUninstallDowngrade", &[]),
    ("failedToKillApp", &["${PRODUCTNAME}"]),
    ("installingWebview2", &[]),
    ("newerVersionInstalled", &["${PRODUCTNAME}"]),
    ("older", &[]),
    ("olderOrUnknownVersionInstalled", &["$R4", "${PRODUCTNAME}"]),
    ("silentDowngrades", &["$\\n"]),
    ("unableToUninstall", &[]),
    ("uninstallApp", &["${PRODUCTNAME}"]),
    ("uninstallBeforeInstalling", &[]),
    ("unknown", &[]),
    ("deleteAppData", &[]),
];

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

fn manifest_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn german_file() -> Vec<u8> {
    std::fs::read(manifest_dir().join("installer/German.nsh")).expect("installer/German.nsh exists")
}

/// Parses `LangString <key> ${LANG_GERMAN} "<text>"` lines into key -> text.
fn german_strings() -> BTreeMap<String, String> {
    let bytes = german_file();
    let body = bytes
        .strip_prefix(BOM)
        .expect("German.nsh starts with a UTF-8 BOM");
    let text = std::str::from_utf8(body).expect("UTF-8 after the BOM");
    let mut strings = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.trim_start().starts_with(';') {
            continue;
        }
        let rest = line
            .strip_prefix("LangString ")
            .unwrap_or_else(|| panic!("line {}: not a LangString: {line}", n + 1));
        let (key, rest) = rest.split_once(' ').unwrap();
        let rest = rest
            .strip_prefix("${LANG_GERMAN} ")
            .unwrap_or_else(|| panic!("line {}: {key} is not ${{LANG_GERMAN}}", n + 1));
        let value = rest
            .strip_prefix('"')
            .and_then(|r| r.strip_suffix('"'))
            .unwrap_or_else(|| panic!("line {}: {key} text is not one quoted string", n + 1));
        assert!(
            !value.contains('"'),
            "line {}: {key} contains a straight quote, which ends the NSIS string",
            n + 1
        );
        let previous = strings.insert(key.to_owned(), value.to_owned());
        assert!(previous.is_none(), "{key} is defined twice");
    }
    strings
}

#[test]
fn the_german_file_starts_with_a_utf8_bom_so_nsis_reads_the_umlauts() {
    // cargo-packager hands custom files to makensis unchanged; without a BOM
    // makensis reads them in the system code page and garbles ä, ö, ü, ß.
    assert!(german_file().starts_with(BOM));
}

#[test]
fn every_installer_string_has_german_text() {
    let strings = german_strings();
    let expected: Vec<&str> = EXPECTED.iter().map(|(k, _)| *k).collect();
    let mut have: Vec<&str> = strings.keys().map(String::as_str).collect();
    let mut want = expected.clone();
    have.sort_unstable();
    want.sort_unstable();
    assert_eq!(
        have, want,
        "German.nsh must define exactly the template's strings"
    );
    for (key, value) in &strings {
        assert!(!value.trim().is_empty(), "{key} is empty");
    }
}

#[test]
fn the_german_text_keeps_the_placeholders() {
    let strings = german_strings();
    for (key, placeholders) in EXPECTED {
        let value = &strings[*key];
        for p in *placeholders {
            assert!(value.contains(p), "{key} lost {p}: {value}");
        }
    }
}

#[test]
fn the_packager_config_uses_the_german_file() {
    let manifest = std::fs::read_to_string(manifest_dir().join("Cargo.toml")).unwrap();
    let nsis = manifest
        .split("[package.metadata.packager.nsis]")
        .nth(1)
        .expect("an nsis section");
    let nsis = nsis.split("\n[").next().unwrap();
    assert!(
        nsis.contains("\"German\""),
        "German is an installer language"
    );
    assert!(
        nsis.contains("custom-language-file = { German = \"installer/German.nsh\" }"),
        "custom-language-file points at installer/German.nsh (cargo-packager 0.11 \
         rejects the plural kebab spelling)"
    );
}
