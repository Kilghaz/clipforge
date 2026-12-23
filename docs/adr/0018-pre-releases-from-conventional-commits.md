# ADR-0018: Pre-releases from conventional commits

Date: 2026-10-08
Status: Accepted (no `.dmg` until 1.0, see ADR-0028)

## Context

ClipForge has conventional commit messages and CI that builds installers on
every push to `main`, but nobody can download a build. We want releases that
cost no manual work, without bot commits in `main` and without a changelog
file that conflicts between branches.

## Decision

- Every push to `main` with a green `check` runs the `release-plan` job. The
  xtask planner (`cargo xtask release-plan`) reads the commits since the
  latest `v*` tag: `fix` bumps the patch, `feat` the minor, a breaking change
  the minor below 1.0 and the major from 1.0. Other types, and pull requests,
  release nothing.
- The git tag is the only source of the version. `package` calls
  `cargo xtask set-version` before building, so binaries and installers
  carry it; the change is never committed. The first release takes the
  version in `Cargo.toml`.
- While the major version is 0 the release is a GitHub pre-release.
- `publish` creates the release `v<version>` with the `.dmg`, the NSIS
  `.exe`, `THIRD_PARTY_LICENSES.html` and `SHA256SUMS.txt`. The notes are
  generated from the commits and link the ffmpeg source (GPL).
- `publish` is never cancelled (`cancel-in-progress: false`; only pull
  request runs are cancelled) and refuses to tag if another release landed
  during its run, so versions stay ordered.
- No CHANGELOG file, no bot commits, no code signing or notarisation, macOS
  on Apple Silicon only.

## Consequences

- Releasing is a side effect of merging a `feat` or `fix`; commit types matter.
- A run that raced another release fails visibly; the next push plans again.
- The version in the source tree lags the latest tag; the installed app
  shows the right one.
- Unsigned builds trigger Gatekeeper and SmartScreen warnings until signing
  is added by a later ADR.
- The planner is our own code and needs tests, but no extra tool or
  dependency.

## Rejected

- **release-please:** opens release PRs and commits versions and a changelog
  to `main`; pull requests and bot commits we do not want.
- **git-cliff:** only generates notes; it does not decide versions or
  publish, and adds a tool for what a small planner does.
