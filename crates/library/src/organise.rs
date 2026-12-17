//! Organising the catalogue (ADR-0013): virtual folders, tags, metadata
//! overrides, watched import roots and missing files. Nothing here touches
//! the files themselves.

use std::path::{Path, PathBuf};

use clipforge_core::MediaId;
use clipforge_media::Rotation;
use rusqlite::{OptionalExtension, params};

use crate::catalogue::{Catalogue, db_to_path, parse_id, path_to_db};
use crate::error::{LibraryError, Result};
use crate::fingerprint::Fingerprint;
use crate::record::{Folder, FolderId, TAG_COLORS, Tag, TagId};

/// A folder the user imported; rescanned and watched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchedRoot {
    pub path: PathBuf,
    /// The virtual folder new files from here go into.
    pub folder: Option<FolderId>,
}

/// What [`Catalogue::delete_folder`] removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeletedFolder {
    pub folders: Vec<FolderId>,
    pub media: Vec<MediaId>,
    /// Fingerprints of the removed items (their thumbnails to drop).
    pub fingerprints: Vec<Fingerprint>,
    /// Paths of the watched roots that were removed.
    pub watched_roots: Vec<PathBuf>,
}

/// Comma-separated integer ids for an SQL `IN (..)` list.
fn id_list(ids: &[FolderId]) -> String {
    ids.iter()
        .map(|f| f.0.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

impl Catalogue {
    // ----- folders --------------------------------------------------------

    /// All folders, by name within each parent.
    pub fn folders(&self) -> Result<Vec<Folder>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, parent_id, name FROM lib_folder ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Folder {
                id: FolderId(r.get(0)?),
                parent: r.get::<_, Option<i64>>(1)?.map(FolderId),
                name: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Creates a folder inside `parent` (`None`: top level).
    pub fn create_folder(
        &mut self,
        parent: Option<FolderId>,
        name: &str,
        now_ms: i64,
    ) -> Result<Folder> {
        self.conn.execute(
            "INSERT INTO lib_folder (parent_id, name, created_at_ms) VALUES (?1, ?2, ?3)",
            params![parent.map(|f| f.0), name.trim(), now_ms],
        )?;
        Ok(Folder {
            id: FolderId(self.conn.last_insert_rowid()),
            parent,
            name: name.trim().to_owned(),
        })
    }

    pub fn rename_folder(&mut self, id: FolderId, name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE lib_folder SET name = ?2 WHERE id = ?1",
            params![id.0, name.trim()],
        )?;
        Ok(())
    }

    /// Moves a folder into `parent`; refused (no change) if that would put
    /// it inside itself.
    pub fn move_folder(&mut self, id: FolderId, parent: Option<FolderId>) -> Result<bool> {
        if let Some(p) = parent
            && (p == id || self.folder_ancestors(p)?.contains(&id))
        {
            return Ok(false);
        }
        self.conn.execute(
            "UPDATE lib_folder SET parent_id = ?2 WHERE id = ?1",
            params![id.0, parent.map(|f| f.0)],
        )?;
        Ok(true)
    }

    /// `id` and every folder below it, `id` first (breadth first). An
    /// unknown id gives just `[id]`.
    pub fn folder_subtree(&self, id: FolderId) -> Result<Vec<FolderId>> {
        let mut out = vec![id];
        let mut seen: std::collections::HashSet<FolderId> = out.iter().copied().collect();
        let mut next = 0;
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id FROM lib_folder WHERE parent_id = ?1 ORDER BY id")?;
        while next < out.len() {
            let cur = out[next];
            next += 1;
            let kids = stmt
                .query_map(params![cur.0], |r| r.get::<_, i64>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for k in kids.into_iter().map(FolderId) {
                // A corrupt tree (cycle) is walked once per folder.
                if seen.insert(k) {
                    out.push(k);
                }
            }
        }
        Ok(out)
    }

    /// Whether a folder with this id exists.
    pub fn folder_exists(&self, id: FolderId) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM lib_folder WHERE id = ?1",
                params![id.0],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Items in `id` and every folder below it.
    pub fn folder_item_count(&self, id: FolderId) -> Result<usize> {
        let list = id_list(&self.folder_subtree(id)?);
        let n: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM media WHERE folder_id IN ({list})"),
            [],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// Deletes `id`, every folder below it, every item in them and every
    /// watched root whose target is one of them, in one transaction. Files
    /// on disk are never touched. Items and folders elsewhere stay. The
    /// caller drops the thumbnails of the returned fingerprints.
    #[must_use = "the result lists what to clean up (thumbnails, watcher)"]
    pub fn delete_folder(&mut self, id: FolderId) -> Result<DeletedFolder> {
        let tx = self.conn.unchecked_transaction()?;
        let folders = if self.folder_exists(id)? {
            self.folder_subtree(id)?
        } else {
            return Ok(DeletedFolder::default());
        };
        let list = id_list(&folders);
        let media_ids = {
            let mut stmt = tx.prepare(&format!(
                "SELECT id FROM media WHERE folder_id IN ({list}) ORDER BY seq"
            ))?;
            let raw = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            raw.iter()
                .map(|s| parse_id(s))
                .collect::<Result<Vec<MediaId>>>()?
        };
        let mut fingerprints = Vec::with_capacity(media_ids.len());
        for m in &media_ids {
            fingerprints.push(self.get(*m)?.fingerprint);
        }
        let watched_roots = {
            let mut stmt = tx.prepare(&format!(
                "SELECT path FROM watched_root WHERE folder_id IN ({list}) ORDER BY path"
            ))?;
            stmt.query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        // Thumbnail and tag rows go with the media row (ON DELETE CASCADE).
        for m in &media_ids {
            tx.execute("DELETE FROM media WHERE id = ?1", params![m.to_string()])?;
        }
        tx.execute(
            &format!("DELETE FROM watched_root WHERE folder_id IN ({list})"),
            [],
        )?;
        // Deepest first; a cascade may already have taken a folder along.
        for f in folders.iter().rev() {
            tx.execute("DELETE FROM lib_folder WHERE id = ?1", params![f.0])?;
        }
        tx.commit()?;
        Ok(DeletedFolder {
            folders,
            media: media_ids,
            fingerprints,
            watched_roots,
        })
    }

    /// The folders above `id`, nearest first.
    pub fn folder_ancestors(&self, id: FolderId) -> Result<Vec<FolderId>> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            let parent: Option<i64> = self
                .conn
                .query_row(
                    "SELECT parent_id FROM lib_folder WHERE id = ?1",
                    params![c.0],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            cur = parent.map(FolderId);
            if let Some(p) = cur {
                if out.contains(&p) {
                    return Err(LibraryError::Corrupt("folder cycle".into()));
                }
                out.push(p);
            }
        }
        Ok(out)
    }

    /// Puts items into `folder` (`None`: top level).
    pub fn set_folder(&mut self, ids: &[MediaId], folder: Option<FolderId>) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE media SET folder_id = ?2 WHERE id = ?1",
                params![id.to_string(), folder.map(|f| f.0)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ----- tags -----------------------------------------------------------

    /// All tags by label, with how many items carry each.
    pub fn tags(&self) -> Result<Vec<(Tag, u64)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT t.id, t.label, t.color, (SELECT COUNT(*) FROM media_tag mt WHERE mt.tag_id = t.id)
             FROM tag t ORDER BY t.label COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                Tag {
                    id: TagId(r.get(0)?),
                    label: r.get(1)?,
                    color: r.get(2)?,
                },
                r.get::<_, i64>(3)?.max(0) as u64,
            ))
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Creates a tag; a label that exists already (ignoring case) returns
    /// that tag instead.
    pub fn create_tag(&mut self, label: &str, color: u8, now_ms: i64) -> Result<Tag> {
        let label = label.trim();
        if let Some(t) = self.tag_by_label(label)? {
            return Ok(t);
        }
        let color = color % TAG_COLORS;
        self.conn.execute(
            "INSERT INTO tag (label, color, created_at_ms) VALUES (?1, ?2, ?3)",
            params![label, color, now_ms],
        )?;
        Ok(Tag {
            id: TagId(self.conn.last_insert_rowid()),
            label: label.to_owned(),
            color,
        })
    }

    fn tag_by_label(&self, label: &str) -> Result<Option<Tag>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, label, color FROM tag WHERE label = ?1 COLLATE NOCASE",
                params![label],
                |r| {
                    Ok(Tag {
                        id: TagId(r.get(0)?),
                        label: r.get(1)?,
                        color: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// Renames / recolours a tag. Returns false if another tag already has
    /// the label.
    pub fn update_tag(&mut self, id: TagId, label: &str, color: u8) -> Result<bool> {
        let label = label.trim();
        if self.tag_by_label(label)?.is_some_and(|t| t.id != id) {
            return Ok(false);
        }
        self.conn.execute(
            "UPDATE tag SET label = ?2, color = ?3 WHERE id = ?1",
            params![id.0, label, color % TAG_COLORS],
        )?;
        Ok(true)
    }

    pub fn delete_tag(&mut self, id: TagId) -> Result<()> {
        self.conn
            .execute("DELETE FROM tag WHERE id = ?1", params![id.0])?;
        Ok(())
    }

    /// Adds (`on`) or removes a tag on items.
    pub fn set_tag(&mut self, ids: &[MediaId], tag: TagId, on: bool) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            if on {
                tx.execute(
                    "INSERT OR IGNORE INTO media_tag (media_seq, tag_id)
                     SELECT seq, ?2 FROM media WHERE id = ?1",
                    params![id.to_string(), tag.0],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM media_tag WHERE tag_id = ?2
                     AND media_seq = (SELECT seq FROM media WHERE id = ?1)",
                    params![id.to_string(), tag.0],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ----- metadata fixes -------------------------------------------------

    /// Sets (or with `None` clears) the user's capture time for items.
    pub fn set_captured_override(&mut self, ids: &[MediaId], ms: Option<i64>) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE media SET captured_override_ms = ?2 WHERE id = ?1",
                params![id.to_string(), ms],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Sets (or clears) the extra rotation; drops the items' thumbnails so
    /// they are made again turned.
    pub fn set_rotation_override(
        &mut self,
        ids: &[MediaId],
        rotation: Option<Rotation>,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let value = rotation
            .filter(|r| *r != Rotation::None)
            .map(Rotation::degrees);
        for id in ids {
            tx.execute(
                "UPDATE media SET rotation_override = ?2 WHERE id = ?1",
                params![id.to_string(), value],
            )?;
            tx.execute(
                "DELETE FROM thumb WHERE media_seq = (SELECT seq FROM media WHERE id = ?1)",
                params![id.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Sets (or with `None` removes) the focus point of items.
    pub fn set_focus(
        &mut self,
        ids: &[MediaId],
        focus: Option<clipforge_core::Focus>,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let f = focus.map(clipforge_core::Focus::clamped);
        for id in ids {
            tx.execute(
                "UPDATE media SET focus_x = ?2, focus_y = ?3, focus_rx = ?4, focus_ry = ?5 WHERE id = ?1",
                params![
                    id.to_string(),
                    f.map(|f| f.x),
                    f.map(|f| f.y),
                    f.map(|f| f.rx),
                    f.map(|f| f.ry)
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Sets (or with `None` removes) the crop area of items.
    pub fn set_crop(
        &mut self,
        ids: &[MediaId],
        crop: Option<clipforge_core::CropArea>,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let c = crop.map(clipforge_core::CropArea::clamped);
        for id in ids {
            tx.execute(
                "UPDATE media SET crop_x = ?2, crop_y = ?3, crop_w = ?4, crop_h = ?5 WHERE id = ?1",
                params![
                    id.to_string(),
                    c.map(|c| c.x),
                    c.map(|c| c.y),
                    c.map(|c| c.width),
                    c.map(|c| c.height)
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Sets (or with `None` removes) the cleaned photo of items. The
    /// sharpness score belongs to the old picture, so it is cleared.
    pub fn set_cleaned(&mut self, ids: &[MediaId], path: Option<&Path>) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let p = path.map(path_to_db);
        for id in ids {
            tx.execute(
                "UPDATE media SET cleaned_path = ?2, sharpness = NULL WHERE id = ?1",
                params![id.to_string(), p],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Stores the sharpness score of an item (capped at 100); `None` clears it.
    pub fn set_sharpness(&mut self, id: MediaId, score: Option<u8>) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE media SET sharpness = ?2 WHERE id = ?1",
            params![id.to_string(), score.map(|s| i64::from(s.min(100)))],
        )?;
        if changed == 0 {
            Err(LibraryError::NotFound(id))
        } else {
            Ok(())
        }
    }

    /// Every cleaned photo file the catalogue refers to.
    pub fn cleaned_paths(&self) -> Result<Vec<PathBuf>> {
        let mut stmt = self.conn.prepare(
            "SELECT cleaned_path FROM media WHERE cleaned_path IS NOT NULL ORDER BY seq",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .map(db_to_path)
            .collect())
    }

    /// Photos whose metadata is read, that are on disk and have no score yet.
    pub fn photos_without_sharpness(&self) -> Result<Vec<MediaId>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM media WHERE kind = 'photo' AND probe_state = 'done'
             AND cloud_state <> 'placeholder' AND missing = 0 AND sharpness IS NULL ORDER BY seq",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| r.map_err(LibraryError::from).and_then(|s| parse_id(&s)))
            .collect()
    }

    // ----- watched roots and missing files --------------------------------

    /// Reads the item's metadata again (its file changed).
    pub fn mark_for_probe(&mut self, id: MediaId) -> Result<()> {
        self.conn.execute(
            "UPDATE media SET probe_state = 'pending', probe_error = NULL WHERE id = ?1",
            params![id.to_string()],
        )?;
        self.conn.execute(
            "DELETE FROM thumb WHERE media_seq = (SELECT seq FROM media WHERE id = ?1)",
            params![id.to_string()],
        )?;
        Ok(())
    }

    /// Remembers an imported folder (again: updates its virtual folder).
    pub fn add_watched_root(
        &mut self,
        path: &Path,
        folder: Option<FolderId>,
        now_ms: i64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO watched_root (path, folder_id, added_at_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET folder_id = excluded.folder_id",
            params![path.to_string_lossy(), folder.map(|f| f.0), now_ms],
        )?;
        Ok(())
    }

    pub fn watched_roots(&self) -> Result<Vec<WatchedRoot>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path, folder_id FROM watched_root ORDER BY path")?;
        let rows = stmt.query_map([], |r| {
            Ok(WatchedRoot {
                path: PathBuf::from(r.get::<_, String>(0)?),
                folder: r.get::<_, Option<i64>>(1)?.map(FolderId),
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Stops watching a folder; its items stay in the library.
    pub fn remove_watched_root(&mut self, path: &Path) -> Result<()> {
        self.conn.execute(
            "DELETE FROM watched_root WHERE path = ?1",
            params![path.to_string_lossy()],
        )?;
        Ok(())
    }

    pub fn set_missing(&mut self, ids: &[MediaId], missing: bool) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE media SET missing = ?2 WHERE id = ?1",
                params![id.to_string(), missing],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Ids and paths of every item whose path lies under `root` (either
    /// separator: Windows paths may mix `\\` and `/`).
    pub fn items_under(&self, root: &Path) -> Result<Vec<(MediaId, PathBuf)>> {
        let prefix = root.to_string_lossy();
        let prefix = prefix.trim_end_matches(['/', '\\']).to_owned();
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, path FROM media WHERE path = ?1
             OR substr(path, 1, length(?2)) = ?2 OR substr(path, 1, length(?3)) = ?3",
        )?;
        let rows = stmt.query_map(
            params![prefix, format!("{prefix}/"), format!("{prefix}\\")],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        let mut out = Vec::new();
        for row in rows {
            let (id, path) = row?;
            out.push((parse_id(&id)?, PathBuf::from(path)));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::Fingerprint;
    use crate::query::{FolderScope, Query};
    use crate::record::{CloudState, NewMedia};
    use clipforge_media::MediaKind;

    fn add(cat: &mut Catalogue, name: &str, hash: u64) -> MediaId {
        cat.add(
            &NewMedia {
                path: PathBuf::from(format!("/photos/{name}")),
                fingerprint: Fingerprint {
                    hash,
                    size: 100 + hash,
                },
                mtime_ms: 1_000 * hash as i64,
                kind: MediaKind::Photo,
                cloud_state: CloudState::Local,
            },
            1,
        )
        .unwrap()
        .record()
        .id
    }

    fn ids(cat: &Catalogue, q: &Query) -> Vec<MediaId> {
        let mut v = cat.query_ids(q).unwrap();
        v.sort();
        v
    }

    fn sorted(mut v: Vec<MediaId>) -> Vec<MediaId> {
        v.sort();
        v
    }

    #[test]
    fn deleting_a_folder_removes_its_items() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let (a1, a2) = (add(&mut cat, "a1", 1), add(&mut cat, "a2", 2));
        let keep = add(&mut cat, "k", 3);
        let folder = cat.create_folder(None, "A", 1).unwrap();
        cat.set_folder(&[a1, a2], Some(folder.id)).unwrap();
        let gone = cat.delete_folder(folder.id).unwrap();
        assert_eq!(gone.media, vec![a1, a2]);
        assert_eq!(gone.fingerprints.len(), 2);
        let left: Vec<_> = cat
            .query(&Query::all())
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(left, vec![keep]);
    }

    #[test]
    fn deleting_a_folder_removes_subfolders_and_their_items() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let fa = cat.create_folder(None, "A", 1).unwrap().id;
        let fb = cat.create_folder(Some(fa), "B", 1).unwrap().id;
        let fc = cat.create_folder(Some(fb), "C", 1).unwrap().id;
        let fd = cat.create_folder(None, "D", 1).unwrap().id;
        let (a, b, c, d) = (
            add(&mut cat, "a", 1),
            add(&mut cat, "b", 2),
            add(&mut cat, "c", 3),
            add(&mut cat, "d", 4),
        );
        let top = add(&mut cat, "top", 5);
        let c2 = add(&mut cat, "c2", 6);
        cat.set_folder(&[a], Some(fa)).unwrap();
        cat.set_folder(&[b], Some(fb)).unwrap();
        cat.set_folder(&[c, c2], Some(fc)).unwrap();
        cat.set_folder(&[d], Some(fd)).unwrap();
        let gone = cat.delete_folder(fa).unwrap();
        let mut folders = gone.folders.clone();
        folders.sort();
        assert_eq!(folders, vec![fa, fb, fc]);
        assert_eq!(sorted(gone.media), sorted(vec![a, b, c, c2]));
        assert_eq!(
            ids(&cat, &Query::all()),
            sorted(vec![d, top]),
            "D's item and the top-level item stay"
        );
        let left: Vec<_> = cat.folders().unwrap().into_iter().map(|f| f.id).collect();
        assert_eq!(left, vec![fd]);
    }

    #[test]
    fn deleting_a_folder_removes_watched_roots_into_it() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let fa = cat.create_folder(None, "A", 1).unwrap().id;
        let fc = cat.create_folder(Some(fa), "C", 1).unwrap().id;
        let fd = cat.create_folder(None, "D", 1).unwrap().id;
        for (p, f) in [
            ("/r/a", Some(fa)),
            ("/r/c", Some(fc)),
            ("/r/d", Some(fd)),
            ("/r/top", None),
        ] {
            cat.add_watched_root(Path::new(p), f, 1).unwrap();
        }
        let gone = cat.delete_folder(fa).unwrap();
        assert_eq!(
            gone.watched_roots,
            vec![PathBuf::from("/r/a"), PathBuf::from("/r/c")]
        );
        let left: Vec<_> = cat
            .watched_roots()
            .unwrap()
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(left, vec![PathBuf::from("/r/d"), PathBuf::from("/r/top")]);
    }

    #[test]
    fn folder_item_count_counts_the_subtree() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let fa = cat.create_folder(None, "A", 1).unwrap().id;
        let fb = cat.create_folder(Some(fa), "B", 1).unwrap().id;
        let (a, b) = (add(&mut cat, "a", 1), add(&mut cat, "b", 2));
        add(&mut cat, "c", 3);
        cat.set_folder(&[a], Some(fa)).unwrap();
        cat.set_folder(&[b], Some(fb)).unwrap();
        assert_eq!(cat.folder_item_count(fa).unwrap(), 2);
        assert_eq!(cat.folder_item_count(fb).unwrap(), 1);
    }

    #[test]
    fn folder_subtree_lists_children_breadth_first() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let fa = cat.create_folder(None, "A", 1).unwrap().id;
        let fb = cat.create_folder(Some(fa), "B", 1).unwrap().id;
        let fc = cat.create_folder(Some(fb), "C", 1).unwrap().id;
        let fd = cat.create_folder(Some(fa), "D", 1).unwrap().id;
        assert_eq!(cat.folder_subtree(fa).unwrap(), vec![fa, fb, fd, fc]);
        assert_eq!(cat.folder_subtree(fc).unwrap(), vec![fc]);
    }

    #[test]
    fn a_folder_cycle_is_walked_once_and_can_be_deleted() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let fa = cat.create_folder(None, "A", 1).unwrap().id;
        let fb = cat.create_folder(Some(fa), "B", 1).unwrap().id;
        cat.conn
            .execute(
                "UPDATE lib_folder SET parent_id = ?2 WHERE id = ?1",
                params![fa.0, fb.0],
            )
            .unwrap();
        let x = add(&mut cat, "x", 1);
        cat.set_folder(&[x], Some(fb)).unwrap();
        assert_eq!(cat.folder_subtree(fa).unwrap(), vec![fa, fb]);
        assert_eq!(cat.folder_item_count(fa).unwrap(), 1);
        let gone = cat.delete_folder(fa).unwrap();
        assert_eq!(sorted_folders(gone.folders), vec![fa, fb]);
        assert!(cat.is_empty().unwrap());
    }

    fn sorted_folders(mut v: Vec<FolderId>) -> Vec<FolderId> {
        v.sort();
        v
    }

    #[test]
    fn deleting_a_folder_cascades_thumb_and_tag_rows() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let fa = cat.create_folder(None, "A", 1).unwrap().id;
        let a = add(&mut cat, "a", 1);
        let keep = add(&mut cat, "k", 2);
        cat.set_folder(&[a], Some(fa)).unwrap();
        let tag = cat.create_tag("T", 1, 1).unwrap();
        cat.set_tag(&[a, keep], tag.id, true).unwrap();
        for m in [a, keep] {
            cat.set_thumb(&crate::record::ThumbRecord {
                media_id: m,
                level: crate::record::ThumbLevel::Small,
                path: PathBuf::from("/t.jpg"),
                width: 1,
                height: 1,
                generated_at_ms: 1,
            })
            .unwrap();
        }
        let count = |cat: &Catalogue, t: &str| -> i64 {
            cat.conn
                .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((count(&cat, "thumb"), count(&cat, "media_tag")), (2, 2));
        let _ = cat.delete_folder(fa).unwrap();
        assert_eq!((count(&cat, "thumb"), count(&cat, "media_tag")), (1, 1));
    }

    #[test]
    fn deleting_an_unknown_folder_changes_nothing() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        add(&mut cat, "a", 1);
        cat.create_folder(None, "A", 1).unwrap();
        let gone = cat.delete_folder(FolderId(9999)).unwrap();
        assert_eq!(gone, DeletedFolder::default());
        assert_eq!(cat.len().unwrap(), 1);
        assert_eq!(cat.folders().unwrap().len(), 1);
    }

    #[test]
    fn folders_nest_and_scope_queries() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let (a, b, c) = (
            add(&mut cat, "a", 1),
            add(&mut cat, "b", 2),
            add(&mut cat, "c", 3),
        );
        let trips = cat.create_folder(None, " Trips ", 1).unwrap();
        assert_eq!(trips.name, "Trips");
        let italy = cat.create_folder(Some(trips.id), "Italy", 1).unwrap();
        cat.set_folder(&[a], Some(trips.id)).unwrap();
        cat.set_folder(&[b], Some(italy.id)).unwrap();
        let q = |scope| Query {
            folder: scope,
            ..Query::all()
        };
        assert_eq!(ids(&cat, &q(FolderScope::In(None))), vec![c]);
        assert_eq!(ids(&cat, &q(FolderScope::In(Some(trips.id)))), vec![a]);
        assert_eq!(
            ids(&cat, &q(FolderScope::Within(Some(trips.id)))),
            sorted(vec![a, b])
        );
        assert_eq!(ids(&cat, &q(FolderScope::Everywhere)).len(), 3);
        assert_eq!(cat.get(b).unwrap().organise.folder, Some(italy.id));
        // No folder inside itself.
        assert!(!cat.move_folder(trips.id, Some(italy.id)).unwrap());
        assert_eq!(cat.folder_ancestors(italy.id).unwrap(), vec![trips.id]);
        // Deleting Trips removes Italy and both items; the top-level one stays.
        let _ = cat.delete_folder(trips.id).unwrap();
        assert!(cat.folders().unwrap().is_empty());
        assert_eq!(cat.len().unwrap(), 1);
    }

    #[test]
    fn tags_are_unique_by_label_and_filter_by_all_of_them() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let (a, b) = (add(&mut cat, "a", 1), add(&mut cat, "b", 2));
        let family = cat.create_tag("Family", 3, 1).unwrap();
        let same = cat.create_tag(" family ", 5, 1).unwrap();
        assert_eq!(same, family, "same label, same tag");
        let beach = cat.create_tag("Beach", 9, 1).unwrap();
        assert_eq!(beach.color, 1, "colour index wraps");
        cat.set_tag(&[a, b], family.id, true).unwrap();
        cat.set_tag(&[a], beach.id, true).unwrap();
        cat.set_tag(&[a], beach.id, true).unwrap();
        let q = |tags: Vec<TagId>| Query {
            tags_all: tags,
            ..Query::all()
        };
        assert_eq!(ids(&cat, &q(vec![family.id])), sorted(vec![a, b]));
        assert_eq!(ids(&cat, &q(vec![family.id, beach.id])), vec![a]);
        assert_eq!(cat.get(a).unwrap().organise.tags.len(), 2);
        let counts: Vec<u64> = cat.tags().unwrap().iter().map(|(_, n)| *n).collect();
        assert_eq!(counts, vec![1, 2], "Beach 1, Family 2 (by label)");
        assert!(!cat.update_tag(beach.id, "FAMILY", 0).unwrap());
        assert!(cat.update_tag(beach.id, "Sea", 0).unwrap());
        cat.set_tag(&[a], family.id, false).unwrap();
        assert_eq!(ids(&cat, &q(vec![family.id])), vec![b]);
        cat.delete_tag(family.id).unwrap();
        assert!(cat.get(b).unwrap().organise.tags.is_empty());
    }

    #[test]
    fn overrides_change_the_effective_values_and_the_order() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let (a, b) = (add(&mut cat, "a", 1), add(&mut cat, "b", 2));
        // By default b (mtime 2 s) sorts before a (1 s), newest first.
        assert_eq!(cat.query_ids(&Query::all()).unwrap(), vec![b, a]);
        cat.set_captured_override(&[a], Some(10_000)).unwrap();
        assert_eq!(cat.query_ids(&Query::all()).unwrap(), vec![a, b]);
        let rec = cat.get(a).unwrap();
        assert_eq!(rec.captured_at_ms(), Some(10_000));
        assert_eq!(rec.sort_time_ms(), 10_000);
        cat.set_captured_override(&[a], None).unwrap();
        assert_eq!(cat.get(a).unwrap().captured_at_ms(), None);

        cat.set_rotation_override(&[b], Some(Rotation::Cw90))
            .unwrap();
        assert_eq!(cat.get(b).unwrap().extra_rotation(), Rotation::Cw90);
        cat.set_rotation_override(&[b], Some(Rotation::None))
            .unwrap();
        assert_eq!(cat.get(b).unwrap().organise.rotation_override, None);
    }

    #[test]
    fn focus_points_are_stored_per_item_and_can_be_removed() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let (a, b) = (add(&mut cat, "a", 1), add(&mut cat, "b", 2));
        assert_eq!(cat.get(a).unwrap().organise.focus, None);
        let f = clipforge_core::Focus {
            x: 1_234,
            y: 9_000,
            rx: 700,
            ry: 3_000,
        };
        cat.set_focus(&[a], Some(f)).unwrap();
        assert_eq!(cat.get(a).unwrap().organise.focus, Some(f));
        assert_eq!(cat.get(b).unwrap().organise.focus, None, "only the item");
        cat.set_focus(&[a], None).unwrap();
        assert_eq!(cat.get(a).unwrap().organise.focus, None);
    }

    #[test]
    fn excluded_ids_are_left_out() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let (a, b, c) = (
            add(&mut cat, "a", 1),
            add(&mut cat, "b", 2),
            add(&mut cat, "c", 3),
        );
        let q = Query {
            exclude: vec![a, c],
            ..Query::all()
        };
        assert_eq!(cat.query_ids(&q).unwrap(), vec![b]);
        assert_eq!(cat.count(&q).unwrap(), 1);
    }

    #[test]
    fn watched_roots_and_missing_flags_are_stored() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let a = add(&mut cat, "a", 1);
        let f = cat.create_folder(None, "Import", 1).unwrap();
        cat.add_watched_root(Path::new("/photos"), Some(f.id), 1)
            .unwrap();
        cat.add_watched_root(Path::new("/photos"), None, 2).unwrap();
        assert_eq!(
            cat.watched_roots().unwrap(),
            vec![WatchedRoot {
                path: PathBuf::from("/photos"),
                folder: None
            }]
        );
        assert_eq!(cat.items_under(Path::new("/photos")).unwrap().len(), 1);
        assert!(cat.items_under(Path::new("/phot")).unwrap().is_empty());
        assert_eq!(cat.items_under(Path::new("/photos/")).unwrap().len(), 1);
        cat.set_missing(&[a], true).unwrap();
        assert!(cat.get(a).unwrap().organise.missing);
        cat.remove_watched_root(Path::new("/photos")).unwrap();
        assert!(cat.watched_roots().unwrap().is_empty());
    }

    #[test]
    fn a_version_1_catalogue_migrates_and_keeps_its_items() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        {
            let mut conn = rusqlite::Connection::open(&path).unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute_batch(crate::schema::MIGRATIONS[0]).unwrap();
            tx.execute_batch(
                "INSERT INTO media (id, path, file_name, folder, fp_hash, size, mtime_ms, kind, added_at_ms)
                 VALUES ('00000000-0000-4000-8000-000000000001', '/p/a.jpg', 'a.jpg', '/p', 1, 2, 3, 'photo', 4);
                 PRAGMA user_version = 1;",
            )
            .unwrap();
            tx.commit().unwrap();
        }
        let cat = Catalogue::open(&path).unwrap();
        assert_eq!(
            cat.schema_version().unwrap(),
            crate::schema::CURRENT_VERSION
        );
        let all = cat.query(&Query::all()).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].organise, crate::record::Organise::default());
    }

    /// name, kind, size, file rotation, rotation override, focus.
    type V3Row<'a> = (
        &'a str,
        &'a str,
        Option<(u32, u32)>,
        i32,
        Option<i32>,
        Option<(u16, u16, u16, u16)>,
    );

    fn v3_database(path: &Path, rows: &[V3Row<'_>]) {
        let mut conn = rusqlite::Connection::open(path).unwrap();
        let tx = conn.transaction().unwrap();
        for m in &crate::schema::MIGRATIONS[..3] {
            tx.execute_batch(m).unwrap();
        }
        for (i, (name, kind, size, rot, over, focus)) in rows.iter().enumerate() {
            let (fx, fy, frx, fry) = focus.map_or((None, None, None, None), |f| {
                (Some(f.0), Some(f.1), Some(f.2), Some(f.3))
            });
            tx.execute(
                "INSERT INTO media (id, path, file_name, folder, fp_hash, size, mtime_ms, kind, added_at_ms,
                    probe_state, width, height, rotation, rotation_override, focus_x, focus_y, focus_rx, focus_ry)
                 VALUES (?1, ?2, ?2, '/p', ?3, 2, 3, ?4, 4, 'done', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params![
                    format!("00000000-0000-4000-8000-00000000000{}", i + 1),
                    name,
                    i as i64 + 1,
                    kind,
                    size.map(|s| s.0),
                    size.map(|s| s.1),
                    rot,
                    over,
                    fx,
                    fy,
                    frx,
                    fry
                ],
            )
            .unwrap();
        }
        tx.execute_batch("PRAGMA user_version = 3").unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn a_version_3_catalogue_converts_focus_points_to_crop_areas() {
        use clipforge_core::CropArea;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v3.sqlite");
        let f = Some((5000, 5000, 2500, 2500));
        let s = Some((4000, 3000));
        v3_database(
            &path,
            &[
                ("a.jpg", "photo", s, 0, None, f),
                ("b.jpg", "photo", s, 0, Some(90), f),
                ("c.jpg", "photo", s, 0, None, None),
                ("d.jpg", "photo", s, 90, None, f),
                ("e.jpg", "photo", s, 90, Some(90), f),
                ("f.jpg", "photo", None, 0, None, f),
                ("g.mov", "video", s, 0, None, f),
                ("h.jpg", "photo", Some((0, 0)), 0, None, f),
            ],
        );
        let cat = Catalogue::open(&path).unwrap();
        assert_eq!(cat.schema_version().unwrap(), 4);
        let by_name = |n: &str| cat.find_by_path(Path::new(n)).unwrap().unwrap().organise;
        let around = |w: f64, h: f64, a: f64| {
            Some(CropArea::around_ellipse(5000, 5000, 2500, 2500, w, h, a))
        };
        let a = by_name("a.jpg");
        assert_eq!(a.crop, around(4000.0, 3000.0, 16.0 / 9.0));
        assert_eq!(a.focus, None);
        let b = by_name("b.jpg");
        assert_eq!(b.crop, around(4000.0, 3000.0, 9.0 / 16.0));
        assert_ne!(a.crop, b.crop);
        let c = by_name("c.jpg");
        assert_eq!((c.crop, c.focus, c.cleaned), (None, None, None));
        // File turned by 90 degrees: the picture is shown as 3000 x 4000.
        let d = by_name("d.jpg");
        assert_eq!(d.crop, around(3000.0, 4000.0, 16.0 / 9.0));
        assert_ne!(d.crop, a.crop);
        let e = by_name("e.jpg");
        assert_eq!(e.crop, around(3000.0, 4000.0, 9.0 / 16.0));
        // No size, a video or a zero size: no crop, and the focus is dropped.
        for n in ["f.jpg", "g.mov", "h.jpg"] {
            let o = by_name(n);
            assert_eq!((o.crop, o.focus), (None, None), "{n}");
        }
    }

    #[test]
    fn crop_areas_are_stored_per_item_and_can_be_removed() {
        use clipforge_core::CropArea;
        let mut cat = Catalogue::open_in_memory().unwrap();
        let a = add(&mut cat, "a", 1);
        let b = add(&mut cat, "b", 2);
        let area = CropArea {
            x: 1000,
            y: 2000,
            width: 4000,
            height: 3000,
        };
        cat.set_crop(&[a], Some(area)).unwrap();
        assert_eq!(cat.get(a).unwrap().organise.crop, Some(area));
        assert_eq!(cat.get(b).unwrap().organise.crop, None);
        cat.set_crop(&[a], None).unwrap();
        assert_eq!(cat.get(a).unwrap().organise.crop, None);
    }

    #[test]
    fn cleaned_photo_replaces_the_picture_path_and_resets_sharpness() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let a = add(&mut cat, "a", 1);
        let orig = cat.get(a).unwrap();
        assert_eq!(orig.picture_path(), orig.path.as_path());
        cat.set_sharpness(a, Some(70)).unwrap();
        assert_eq!(cat.get(a).unwrap().sharpness, Some(70));
        let cleaned = Path::new("/cache/cleaned/a.png");
        cat.set_cleaned(&[a], Some(cleaned)).unwrap();
        let rec = cat.get(a).unwrap();
        assert_eq!(rec.organise.cleaned.as_deref(), Some(cleaned));
        assert_eq!(rec.picture_path(), cleaned);
        assert_eq!(rec.sharpness, None);
        assert_eq!(cat.cleaned_paths().unwrap(), vec![cleaned.to_path_buf()]);
        cat.set_cleaned(&[a], None).unwrap();
        assert_eq!(cat.get(a).unwrap().organise.cleaned, None);
        assert!(cat.cleaned_paths().unwrap().is_empty());
    }

    #[test]
    fn sharpness_resets_when_the_file_changes() {
        let mut cat = Catalogue::open_in_memory().unwrap();
        let a = add(&mut cat, "a", 1);
        cat.set_sharpness(a, Some(50)).unwrap();
        cat.set_fingerprint(a, Fingerprint { hash: 9, size: 9 }, 5)
            .unwrap();
        assert_eq!(cat.get(a).unwrap().sharpness, None);
        cat.set_sharpness(a, Some(50)).unwrap();
        cat.relink(a, Path::new("/elsewhere/a"), 6).unwrap();
        assert_eq!(cat.get(a).unwrap().sharpness, None);
        cat.set_sharpness(a, Some(150)).unwrap();
        assert_eq!(cat.get(a).unwrap().sharpness, Some(100), "capped at 100");
    }

    #[test]
    fn photos_without_sharpness_lists_only_probed_local_unscored_photos() {
        use clipforge_media::{ColorTransfer, MediaInfo, Rotation};
        let mut cat = Catalogue::open_in_memory().unwrap();
        let mk = |cat: &mut Catalogue, name: &str, hash: u64, kind, cloud| {
            let mut nm = NewMedia {
                path: PathBuf::from(format!("/photos/{name}")),
                fingerprint: Fingerprint {
                    hash,
                    size: 100 + hash,
                },
                mtime_ms: 1,
                kind,
                cloud_state: CloudState::Local,
            };
            nm.cloud_state = cloud;
            cat.add(&nm, 1).unwrap().record().id
        };
        let info = |kind| MediaInfo {
            kind,
            width: Some(10),
            height: Some(10),
            rotation: Rotation::None,
            duration: None,
            frame_rate: None,
            has_audio: false,
            transfer: ColorTransfer::Sdr,
            captured_at_ms: None,
            codec: "x".into(),
        };
        let good = mk(&mut cat, "good", 1, MediaKind::Photo, CloudState::Local);
        let scored = mk(&mut cat, "scored", 2, MediaKind::Photo, CloudState::Local);
        let video = mk(&mut cat, "v", 3, MediaKind::Video, CloudState::Local);
        let placeholder = mk(&mut cat, "p", 4, MediaKind::Photo, CloudState::Placeholder);
        let failed = mk(&mut cat, "f", 5, MediaKind::Photo, CloudState::Local);
        let pending = mk(&mut cat, "pe", 6, MediaKind::Photo, CloudState::Local);
        for id in [good, scored, placeholder] {
            cat.set_info(id, &info(MediaKind::Photo)).unwrap();
        }
        cat.set_info(video, &info(MediaKind::Video)).unwrap();
        cat.set_probe_failed(failed, "bad").unwrap();
        let _ = pending;
        let gone = mk(&mut cat, "gone", 7, MediaKind::Photo, CloudState::Local);
        cat.set_info(gone, &info(MediaKind::Photo)).unwrap();
        cat.set_missing(&[gone], true).unwrap();
        cat.set_sharpness(scored, Some(10)).unwrap();
        assert_eq!(cat.photos_without_sharpness().unwrap(), vec![good]);
    }
}
