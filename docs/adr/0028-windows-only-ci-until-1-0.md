# ADR-0028: CI and releases are Windows-only until 1.0

Date: 2026-12-23
Status: Accepted (amends ADR-0018: a release has no `.dmg` for now)

## Context

The macOS job took 95 to 120 minutes against 35 on Windows, GitHub could not
always provide a macOS runner, and a release needs two of them. All test users
are on Windows.

## Decision

- `check`, `package` and the cache job run on `windows-latest` only. A release
  has the NSIS `.exe`, `THIRD_PARTY_LICENSES.html` and `SHA256SUMS.txt`.
- The macOS steps in `ci.yml` stay (they are skipped). To switch back: add
  `macos-latest` to the three matrices, and its artifact and the `.dmg` to
  `publish`.
- The app itself stays cross-platform. macOS is the development machine, so
  the full check list in `AGENTS.md` runs there before a merge.
- To be decided again for 1.0.0.

## Consequences

- A check or release takes roughly as long as the Windows job.
- Nobody but the local run notices when macOS breaks.
- macOS users build the app themselves or stay on v0.6.3.

## Rejected

- **macOS checks that do not block a release:** they still queue for runners,
  and nobody would read them.
- **Larger or self-hosted runners:** cost or upkeep for no current user.
