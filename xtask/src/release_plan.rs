//! `cargo xtask release-plan` and `set-version`: next version and release
//! notes from conventional commits since the last `v*` tag.

use std::cmp::Ordering;
use std::fmt;
use std::path::Path;
use std::process::Command as Process;

use anyhow::{Context, Result, bail};

use crate::{ffmpeg_bundle, fixtures};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    pub(crate) fn parse(s: &str) -> Option<Version> {
        let mut parts = s.split('.');
        let mut next = || {
            let p = parts.next()?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            p.parse::<u64>().ok()
        };
        let v = Version {
            major: next()?,
            minor: next()?,
            patch: next()?,
        };
        if parts.next().is_some() {
            return None;
        }
        Some(v)
    }

    pub(crate) fn parse_tag(tag: &str) -> Option<Version> {
        Version::parse(tag.strip_prefix('v')?)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Commit {
    pub hash: String,
    pub subject: String,
    pub body: String,
    pub merge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Conventional {
    pub kind: String,
    pub scope: Option<String>,
    pub breaking: bool,
    pub description: String,
}

/// Parses `type(scope)!: description`; the type is lowercase ASCII letters.
pub(crate) fn parse_commit(c: &Commit) -> Option<Conventional> {
    let s = c.subject.as_str();
    let kind_end = s.find(|ch: char| !ch.is_ascii_lowercase())?;
    if kind_end == 0 {
        return None;
    }
    let kind = &s[..kind_end];
    let mut rest = &s[kind_end..];
    let mut scope = None;
    if let Some(after) = rest.strip_prefix('(') {
        let close = after.find(')')?;
        scope = Some(after[..close].to_string());
        rest = &after[close + 1..];
    }
    let mut bang = false;
    if let Some(after) = rest.strip_prefix('!') {
        bang = true;
        rest = after;
    }
    let description = rest.strip_prefix(": ")?.trim();
    if description.is_empty() {
        return None;
    }
    let footer = c.body.lines().any(|l| {
        let l = l.trim_start();
        l.starts_with("BREAKING CHANGE:") || l.starts_with("BREAKING-CHANGE:")
    });
    Some(Conventional {
        kind: kind.to_string(),
        scope,
        breaking: bang || footer,
        description: description.to_string(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Bump {
    None,
    Patch,
    Minor,
    Major,
}

pub(crate) fn bump_for(commits: &[Commit], current_major: u64) -> Bump {
    commits
        .iter()
        .filter(|c| !c.merge)
        .filter_map(parse_commit)
        .map(|c| {
            if c.breaking {
                if current_major >= 1 {
                    Bump::Major
                } else {
                    Bump::Minor
                }
            } else {
                match c.kind.as_str() {
                    "feat" => Bump::Minor,
                    "fix" => Bump::Patch,
                    _ => Bump::None,
                }
            }
        })
        .max()
        .unwrap_or(Bump::None)
}

pub(crate) fn next_version(
    previous: Option<Version>,
    workspace: Version,
    bump: Bump,
) -> Option<Version> {
    if bump == Bump::None {
        return None;
    }
    let Some(p) = previous else {
        return Some(workspace);
    };
    Some(match bump {
        Bump::None => return None,
        Bump::Patch => Version {
            patch: p.patch + 1,
            ..p
        },
        Bump::Minor => Version {
            minor: p.minor + 1,
            patch: 0,
            ..p
        },
        Bump::Major => Version {
            major: p.major + 1,
            minor: 0,
            patch: 0,
        },
    })
}

pub(crate) fn release_notes(commits: &[Commit], ffmpeg_version: &str) -> String {
    let mut features = Vec::new();
    let mut fixes = Vec::new();
    let mut other = Vec::new();
    for c in commits.iter().filter(|c| !c.merge) {
        let short: String = c.hash.chars().take(7).collect();
        let parsed = parse_commit(c);
        let breaking = if parsed.as_ref().is_some_and(|p| p.breaking) {
            "**Breaking:** "
        } else {
            ""
        };
        let line = |text: String| format!("- {breaking}{text} ({short})");
        match parsed {
            Some(p) if p.kind == "feat" || p.kind == "fix" => {
                let text = match &p.scope {
                    Some(s) => format!("**{s}:** {}", p.description),
                    None => p.description.clone(),
                };
                if p.kind == "feat" {
                    features.push(line(text));
                } else {
                    fixes.push(line(text));
                }
            }
            _ => other.push(line(c.subject.clone())),
        }
    }
    let mut out = String::new();
    for (title, lines) in [("Features", features), ("Fixes", fixes), ("Other", other)] {
        if lines.is_empty() {
            continue;
        }
        out.push_str(&format!("## {title}\n\n{}\n\n", lines.join("\n")));
    }
    out.push_str(&format!(
        "## Bundled ffmpeg\n\nThe Windows installer bundles ffmpeg {ffmpeg_version} (GPL-3.0, gyan.dev essentials build). Source code: https://ffmpeg.org/releases/ffmpeg-{ffmpeg_version}.tar.xz\n"
    ));
    out
}

pub(crate) fn plan_output(previous_tag: Option<&str>, next: Option<Version>) -> String {
    let previous_tag = previous_tag.unwrap_or_default();
    match next {
        Some(v) => format!(
            "release=true\nversion={v}\ntag=v{v}\nprevious_tag={previous_tag}\nprerelease={}\n",
            v.major == 0
        ),
        None => format!(
            "release=false\nversion=\ntag=\nprevious_tag={previous_tag}\nprerelease=false\n"
        ),
    }
}

/// The highest semver tag, with the tag name exactly as git lists it.
pub(crate) fn latest_tag(tags: &[String]) -> Option<(Version, String)> {
    tags.iter()
        .filter_map(|t| Some((Version::parse_tag(t.trim())?, t.trim().to_string())))
        .max_by_key(|(v, _)| *v)
}

pub(crate) fn set_workspace_version(cargo_toml: &str, version: &Version) -> Result<String> {
    let mut in_section = false;
    let mut done = false;
    let mut out = String::with_capacity(cargo_toml.len());
    for line in cargo_toml.split_inclusive('\n') {
        let t = line.trim();
        if t.starts_with('[') {
            in_section = t == "[workspace.package]";
        }
        let is_version = in_section
            && !done
            && t.strip_prefix("version")
                .is_some_and(|r| r.trim_start().starts_with('='));
        if is_version {
            done = true;
            let body = line.trim_end_matches(['\r', '\n']);
            let eol = &line[body.len()..];
            let rest = value_range(body).map_or("", |(_, end)| &body[end..]);
            out.push_str(&format!("version = \"{version}\"{rest}{eol}"));
        } else {
            out.push_str(line);
        }
    }
    if !done {
        bail!("no version line found in [workspace.package]");
    }
    Ok(out)
}

/// Byte range of a quoted value (first two quotes, quotes included at the end).
fn value_range(line: &str) -> Option<(usize, usize)> {
    let start = line.find('"')? + 1;
    let end = start + line[start..].find('"')?;
    Some((start, end + 1))
}

fn workspace_version(cargo_toml: &str) -> Result<Version> {
    let mut in_section = false;
    for line in cargo_toml.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_section = t == "[workspace.package]";
        } else if in_section
            && let Some(rest) = t.strip_prefix("version")
            && let Some(value) = rest.trim_start().strip_prefix('=')
        {
            let v = value_range(value).map_or("", |(s, e)| &value[s..e - 1]);
            return Version::parse(v).with_context(|| format!("malformed workspace version {v:?}"));
        }
    }
    bail!("no version in [workspace.package]")
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Process::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn parse_log(log: &str) -> Vec<Commit> {
    log.split('\x1e')
        .filter_map(|rec| {
            let rec = rec.trim_start_matches(['\n', '\r']);
            if rec.trim().is_empty() {
                return None;
            }
            let mut f = rec.splitn(4, '\x1f');
            let hash = f.next()?.to_string();
            let parents = f.next()?;
            let subject = f.next()?.to_string();
            let body = f.next().unwrap_or("").to_string();
            Some(Commit {
                hash,
                subject,
                body,
                merge: parents.split_whitespace().count() > 1,
            })
        })
        .collect()
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let mut notes_path = "target/release-notes.md";
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--notes" => notes_path = it.next().context("--notes needs a file")?,
            other => bail!("unknown argument {other:?}"),
        }
    }
    let root = fixtures::workspace_root()?;
    let tags: Vec<String> = git(&root, &["tag", "--list", "v*", "--merged", "HEAD"])?
        .lines()
        .map(str::to_string)
        .collect();
    let latest = latest_tag(&tags);
    let previous = latest.as_ref().map(|(v, _)| *v);
    let range = latest.as_ref().map(|(_, t)| format!("{t}..HEAD"));
    let mut log_args = vec!["log", "--reverse", "--format=%H%x1f%P%x1f%s%x1f%b%x1e"];
    if let Some(r) = &range {
        log_args.push(r);
    }
    let commits = parse_log(&git(&root, &log_args)?);
    let workspace = workspace_version(&std::fs::read_to_string(root.join("Cargo.toml"))?)?;
    let current_major = previous.unwrap_or(workspace).major;
    let next = next_version(previous, workspace, bump_for(&commits, current_major));
    if next.is_some() {
        let path = root.join(notes_path);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, release_notes(&commits, ffmpeg_bundle::VERSION))?;
    }
    print!(
        "{}",
        plan_output(latest.as_ref().map(|(_, t)| t.as_str()), next)
    );
    Ok(())
}

pub(crate) fn run_set_version(args: &[String]) -> Result<()> {
    let arg = args.first().context("usage: set-version X.Y.Z")?;
    let version = Version::parse(arg).with_context(|| format!("malformed version {arg:?}"))?;
    let path = fixtures::workspace_root()?.join("Cargo.toml");
    let updated = set_workspace_version(&std::fs::read_to_string(&path)?, &version)?;
    std::fs::write(&path, updated)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(subject: &str) -> Commit {
        Commit {
            hash: "0123456789abcdef".into(),
            subject: subject.into(),
            body: String::new(),
            merge: false,
        }
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn plan(prev: Option<&str>, ws: &str, commits: &[Commit]) -> String {
        let prev = prev.map(v);
        let major = prev.unwrap_or_else(|| v(ws)).major;
        let next = next_version(prev, v(ws), bump_for(commits, major));
        plan_output(prev.map(|v| format!("v{v}")).as_deref(), next)
    }

    #[test]
    fn fix_bumps_patch_feat_bumps_minor() {
        let out = plan(Some("0.2.0"), "0.2.0", &[c("fix: x")]);
        assert!(out.contains("version=0.2.1\n"));
        let out = plan(Some("0.2.0"), "0.2.0", &[c("feat(app): y"), c("fix: x")]);
        assert!(out.contains("version=0.3.0\n"));
        assert!(out.contains("tag=v0.3.0\n"));
    }

    #[test]
    fn breaking_bumps_minor_below_one_and_major_from_one() {
        let mut footer = c("fix: y");
        footer.body = "details\n\nBREAKING CHANGE: z".into();
        let mut hyphen = c("fix: y");
        hyphen.body = "BREAKING-CHANGE: z".into();
        for list in [
            vec![c("feat!: x")],
            vec![footer],
            vec![hyphen],
            vec![c("refactor!: x")],
        ] {
            assert!(plan(Some("0.2.0"), "0.2.0", &list).contains("version=0.3.0\n"));
            assert!(plan(Some("1.4.2"), "1.4.2", &list).contains("version=2.0.0\n"));
        }
    }

    #[test]
    fn only_docs_chore_test_ci_means_no_release() {
        let list = [c("docs: a"), c("chore: b"), c("test(x): c"), c("ci: d")];
        assert_eq!(
            plan(Some("0.2.0"), "0.2.0", &list),
            "release=false\nversion=\ntag=\nprevious_tag=v0.2.0\nprerelease=false\n"
        );
    }

    #[test]
    fn the_first_release_is_the_workspace_version() {
        assert_eq!(
            plan(None, "0.2.0", &[c("feat: a")]),
            "release=true\nversion=0.2.0\ntag=v0.2.0\nprevious_tag=\nprerelease=true\n"
        );
        assert!(plan(None, "0.2.0", &[c("chore: a")]).starts_with("release=false\n"));
    }

    #[test]
    fn merge_commits_and_unconventional_subjects_are_handled() {
        let mut merge = c("Merge pull request #6 from x/y");
        merge.merge = true;
        let list = [merge, c("Update README")];
        assert_eq!(bump_for(&list, 0), Bump::None);
        let notes = release_notes(&list, "9.0.2");
        assert!(!notes.contains("Merge pull"));
        assert!(notes.contains("## Other\n\n- Update README (0123456)\n"));
    }

    #[test]
    fn notes_group_features_fixes_and_other_with_scope_and_short_hash() {
        let mut a = c("fix(text lane): y");
        a.hash = "aaaaaaaa11".into();
        let mut b = c("feat(app)!: x");
        b.hash = "bbbbbbbb22".into();
        let mut d = c("feat: plain");
        d.hash = "dddddddd44".into();
        let mut e = c("docs: notes");
        e.hash = "eeeeeeee55".into();
        let mut f = c("refactor!: big");
        f.hash = "ffffffff66".into();
        let notes = release_notes(&[a, b, d, e, f], "9.0.2");
        let expected = "## Features\n\n- **Breaking:** **app:** x (bbbbbbb)\n- plain (ddddddd)\n\n## Fixes\n\n- **text lane:** y (aaaaaaa)\n\n## Other\n\n- docs: notes (eeeeeee)\n- **Breaking:** refactor!: big (fffffff)\n\n## Bundled ffmpeg\n\nThe Windows installer bundles ffmpeg 9.0.2 (GPL-3.0, gyan.dev essentials build). Source code: https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz\n";
        assert_eq!(notes, expected);
    }

    #[test]
    fn the_latest_tag_is_the_highest_semver() {
        let tags: Vec<String> = ["v0.2.0", "v0.10.0", "v0.9.1", "vfoo"]
            .map(String::from)
            .into();
        assert_eq!(
            latest_tag(&tags),
            Some((v("0.10.0"), "v0.10.0".to_string()))
        );
        assert_eq!(latest_tag(&[]), None);
    }

    #[test]
    fn set_version_rewrites_only_the_workspace_package_version() {
        let toml = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.2.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nfoo = { version = \"1\" }\nversion = \"1\"\n";
        let out = set_workspace_version(toml, &v("9.9.9")).unwrap();
        assert_eq!(out, toml.replace("\"0.2.0\"", "\"9.9.9\""));
        assert!(set_workspace_version("[package]\nversion = \"1\"\n", &v("1.0.0")).is_err());
        assert_eq!(Version::parse("1.2"), None);
        assert_eq!(Version::parse("1.x.3"), None);
        assert_eq!(Version::parse("1.2.3.4"), None);
        assert_eq!(workspace_version(toml).unwrap(), v("0.2.0"));
        let commented = "[workspace.package]\nversion = \"0.1.0\" # keep\n";
        assert_eq!(workspace_version(commented).unwrap(), v("0.1.0"));
        assert_eq!(
            set_workspace_version(commented, &v("0.2.0")).unwrap(),
            "[workspace.package]\nversion = \"0.2.0\" # keep\n"
        );
    }

    #[test]
    fn parser_edge_cases() {
        let p = parse_commit(&c("feat(app)!: x")).unwrap();
        assert!(p.breaking && p.scope.as_deref() == Some("app") && p.description == "x");
        let p = parse_commit(&c("fix(text lane): y")).unwrap();
        assert_eq!(p.scope.as_deref(), Some("text lane"));
        assert!(parse_commit(&c("feat:x")).is_none());
        assert!(parse_commit(&c("Feat: x")).is_none());
        assert!(parse_commit(&c(": x")).is_none());
        assert!(parse_commit(&c("feat: ")).is_none());
        assert!(parse_commit(&c("feat:  ")).is_none());
    }

    #[test]
    fn the_git_log_format_is_parsed() {
        let log = "h1\x1fp1\x1ffeat: a\x1fbody\x1e\nh2\x1fp1 p2\x1fMerge x\x1f\x1e\n";
        let commits = parse_log(log);
        assert_eq!(commits.len(), 2);
        assert!(!commits[0].merge && commits[0].body == "body");
        assert!(commits[1].merge && commits[1].hash == "h2");
    }
}
