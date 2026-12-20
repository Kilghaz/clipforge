# ADR-0013: Library organisation, metadata fixes and watched folders

Date: 2026-09-29
Status: Accepted; file paths in projects amended by ADR-0026

## Context

The library is one app-wide SQLite catalogue that links files in place
(ADR-0002). Users asked for tags, virtual folders, a way to fix wrong
capture dates and orientation, and a library that follows changes on disk.
Imported folders were not remembered and nothing watched the disk.

## Decision

- Organisation lives in the catalogue only (schema v2): `tag` (label,
  colour index), `media_tag`, `lib_folder` (nested, a parent id; every item
  sits in at most one folder via `media.folder_id`). Nothing is written to
  the file system; files never move.
- Metadata fixes are catalogue overrides next to the probed values
  (`captured_override_ms`, `rotation_override` as an extra quarter turn on
  top of what the decoder shows). Files are never modified. The effective
  values reach projects through `MediaRef` (`captured_at_ms`, new
  `rotate`), which the compositor adds to the clip's own rotation.
- Imported folders are remembered (`watched_root`, with the virtual folder
  they were imported into). At startup a background job rescans them; while
  the app runs, the `notify` crate (CC0 / MIT-or-Apache, native backends:
  FSEvents, ReadDirectoryChangesW, inotify) reports changes, debounced into
  rescans of the affected roots. New files are added, vanished files are
  marked `missing` (their tags and folder stay), files found again or moved
  within a root are relinked by fingerprint.

## Consequences

- Tags, folders and fixes survive only as long as the catalogue; a damaged
  catalogue that gets rebuilt loses them (same as today for the library).
- Projects stay self-contained: they carry the effective values in their
  `MediaRef`s and do not need the library to open.
- One more dependency (`notify`), justified by live updates on both target
  platforms without polling. Network shares may not deliver events; the
  startup rescan covers them.
