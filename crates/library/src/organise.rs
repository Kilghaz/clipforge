//! Organising the catalogue (ADR-0013): virtual folders, tags, metadata
//! overrides, watched import roots and missing files. Nothing here touches
//! the files themselves.

use std::path::{Path, PathBuf};

use clipforge_core::MediaId;
use clipforge_media::Rotation;
use rusqlite::{OptionalExtension, params};

use crate::catalogue::{Catalogue, parse_id};
use crate::error::{LibraryError, Result};
use crate::record::{Folder, FolderId, TAG_COLORS, Tag, TagId};

/// A folder the user imported; rescanned and watched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchedRoot {
    pub path: PathBuf,
    /// The virtual folder new files from here go into.
    pub folder: Option<FolderId>,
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

    /// Deletes a folder; its items and subfolders move to its parent, so
    /// nothing leaves the library.
    pub fn delete_folder(&mut self, id: FolderId) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let parent: Option<i64> = tx
            .query_row(
                "SELECT parent_id FROM lib_folder WHERE id = ?1",
                params![id.0],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        tx.execute(
            "UPDATE media SET folder_id = ?2 WHERE folder_id = ?1",
            params![id.0, parent],
        )?;
        tx.execute(
            "UPDATE lib_folder SET parent_id = ?2 WHERE parent_id = ?1",
            params![id.0, parent],
        )?;
        tx.execute(
            "UPDATE watched_root SET folder_id = ?2 WHERE folder_id = ?1",
            params![id.0, parent],
        )?;
        tx.execute("DELETE FROM lib_folder WHERE id = ?1", params![id.0])?;
        tx.commit()?;
        Ok(())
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
    fn folders_nest_scope_queries_and_delete_moves_contents_up() {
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
        // Deleting Trips: its item and Italy move to the top level.
        cat.delete_folder(trips.id).unwrap();
        assert_eq!(cat.get(a).unwrap().organise.folder, None);
        let folders = cat.folders().unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].parent, None);
        assert_eq!(cat.len().unwrap(), 3, "nothing left the library");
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
}
