use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::player::extract_mp4_thumbnail_jpg;
use crate::remuxer::probe_mp4_metadata;
use crate::win_ffi::unix_now_secs;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClipRecord {
    pub id: i64,
    pub file_path: String,
    pub thumb_path: String,
    pub title: String,
    pub game: String,
    pub duration_secs: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub size_bytes: u64,
    pub created_at_unix: i64,
    pub favorite: bool,
    pub collection: Option<String>,
}

impl ClipRecord {
    pub fn resolution_badge(&self) -> String {
        if self.height >= 2160 || self.width >= 3840 {
            "4K".to_owned()
        } else if self.height >= 1440 {
            "1440p".to_owned()
        } else if self.height >= 1080 {
            "1080p".to_owned()
        } else if self.height > 0 {
            format!("{}p", self.height)
        } else {
            "unknown".to_owned()
        }
    }

    pub fn duration_str(&self) -> String {
        let total = self.duration_secs.round().max(0.0) as u32;
        format!("{}:{:02}", total / 60, total % 60)
    }

    pub fn relative_time(&self, now_unix: i64) -> String {
        let delta = (now_unix - self.created_at_unix).max(0);
        if delta < 60 {
            "Just now".to_owned()
        } else if delta < 3600 {
            format!("{}m ago", delta / 60)
        } else if delta < 86_400 {
            format!("{}h ago", delta / 3600)
        } else {
            format!("{}d ago", delta / 86_400)
        }
    }
}

pub struct ClipLibrary {
    conn: Connection,
}

impl ClipLibrary {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create db dir: {e}"))?;
        }
        let conn = Connection::open(db_path).map_err(|e| format!("open sqlite: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            CREATE TABLE IF NOT EXISTS clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_path TEXT NOT NULL UNIQUE,
                thumb_path TEXT NOT NULL DEFAULT '',
                title TEXT NOT NULL,
                game TEXT NOT NULL,
                duration_secs REAL NOT NULL,
                width INTEGER NOT NULL,
                height INTEGER NOT NULL,
                fps INTEGER NOT NULL,
                codec TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                created_at_unix INTEGER NOT NULL,
                favorite INTEGER NOT NULL DEFAULT 0,
                collection TEXT,
                deleted_at_unix INTEGER
            );
            CREATE INDEX IF NOT EXISTS idx_clips_active_created
                ON clips(deleted_at_unix, created_at_unix DESC, id DESC);
            CREATE INDEX IF NOT EXISTS idx_clips_prune
                ON clips(deleted_at_unix, favorite, created_at_unix ASC, id ASC);",
        )
        .map_err(|e| format!("init schema: {e}"))?;
        Ok(Self { conn })
    }

#[allow(clippy::too_many_arguments)]
    pub fn register_clip(
        &self,
        file_path: &Path,
        clips_root: &Path,
        title: &str,
        game: &str,
        duration_secs: f32,
        width: u32,
        height: u32,
        fps: u32,
        codec: &str,
        created_at_unix: i64,
    ) -> Result<ClipRecord, String> {
        let size_bytes = fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);
        let thumb_path = thumb_path_for(clips_root, file_path);
        if let Some(parent) = thumb_path.parent() {
            let _ = fs::create_dir_all(parent);
            crate::win_ffi::hide_path(parent);
        }
        if !thumb_path.exists() {
            let seek = (duration_secs * 0.15).min(0.5);
            let _ = extract_mp4_thumbnail_jpg(file_path, &thumb_path, seek);
        }
        let fp_str = file_path.to_string_lossy().into_owned();
        let tp_str = if thumb_path.exists() {
            thumb_path.to_string_lossy().into_owned()
        } else {
            String::new()
        };

        self.conn
            .execute(
                "INSERT INTO clips (
                    file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                    size_bytes, created_at_unix, favorite, collection, deleted_at_unix
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, NULL, NULL)
                ON CONFLICT(file_path) DO UPDATE SET
                    thumb_path = excluded.thumb_path,
                    title = excluded.title,
                    game = excluded.game,
                    duration_secs = excluded.duration_secs,
                    width = excluded.width,
                    height = excluded.height,
                    fps = excluded.fps,
                    codec = excluded.codec,
                    size_bytes = excluded.size_bytes,
                    created_at_unix = excluded.created_at_unix,
                    deleted_at_unix = NULL",
                params![
                    fp_str,
                    tp_str,
                    title,
                    game,
                    duration_secs,
                    width,
                    height,
                    fps,
                    codec,
                    size_bytes as i64,
                    created_at_unix,
                ],
            )
            .map_err(|e| format!("insert clip: {e}"))?;

        self.get_by_path(&fp_str)?
            .ok_or_else(|| "Failed to retrieve inserted clip".to_owned())
    }

    pub fn prune_missing_clips(&self, clips_root: &Path) -> Result<usize, String> {
        if !clips_root.is_dir() {
            return Ok(0);
        }
        let existing = self.list_all_including_deleted()?;
        let (deleted, _) = self.prune_missing_from(clips_root, existing, None)?;
        Ok(deleted)
    }

    pub fn prune_missing_clips_confirmed(
        &self,
        clips_root: &Path,
        prev_missing: &mut std::collections::HashSet<i64>,
    ) -> Result<usize, String> {
        if !clips_root.is_dir() {
            return Ok(0);
        }
        let existing = self.list_all_including_deleted()?;
        let (deleted, _) = self.prune_missing_from(clips_root, existing, Some(prev_missing))?;
        Ok(deleted)
    }

    fn prune_missing_from(
        &self,
        clips_root: &Path,
        existing: Vec<ClipRecord>,
        prev_missing: Option<&mut std::collections::HashSet<i64>>,
    ) -> Result<(usize, Vec<ClipRecord>), String> {
        let strip_verbatim = |s: &str| -> String {
            let norm = s.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
            if let Some(rest) = norm.strip_prefix(r"\\?\unc\") {
                format!(r"\\{rest}")
            } else if let Some(rest) = norm.strip_prefix(r"\\?\") {
                rest.to_owned()
            } else {
                norm
            }
        };
        let root_norm = strip_verbatim(&clips_root.to_string_lossy());
        let is_under_root = |p: &str| -> bool {
            let norm = strip_verbatim(p);
            norm == root_norm || norm.starts_with(&format!("{root_norm}\\"))
        };
        let soft_deleted_ids: std::collections::HashSet<i64> = self
            .conn
            .prepare("SELECT id FROM clips WHERE deleted_at_unix IS NOT NULL")
            .and_then(|mut s| {
                let rows = s.query_map([], |r| r.get::<_, i64>(0))?;
                Ok(rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default();
        let mut under_root_total = 0_usize;
        let mut immediate_delete: Vec<(i64, String)> = Vec::new();
        let mut missing_rows: Vec<(i64, String)> = Vec::new();
        let mut present_rows: Vec<ClipRecord> = Vec::new();
        for rec in existing {
            if !is_under_root(&rec.file_path) {
                continue;
            }
            if !Path::new(&rec.file_path).exists() {
                if soft_deleted_ids.contains(&rec.id) {
                    immediate_delete.push((rec.id, rec.thumb_path));
                } else {
                    under_root_total += 1;
                    missing_rows.push((rec.id, rec.thumb_path));
                }
            } else {
                under_root_total += 1;
                present_rows.push(rec);
            }
        }
        if under_root_total >= 5 && missing_rows.len() == under_root_total {
            return Err(format!(
                "Sync aborted: {} of {} clips missing under {} (drive unmounted or moved?)",
                missing_rows.len(),
                under_root_total,
                clips_root.display()
            ));
        }
        let mut to_delete: Vec<(i64, String)> = if let Some(prev) = prev_missing {
            let current_ids: std::collections::HashSet<i64> =
                missing_rows.iter().map(|(id, _)| *id).collect();
            let confirmed: Vec<(i64, String)> = missing_rows
                .into_iter()
                .filter(|(id, _)| prev.contains(id))
                .collect();
            *prev = current_ids;
            for (id, _) in &confirmed {
                prev.remove(id);
            }
            confirmed
        } else {
            missing_rows
        };
        to_delete.extend(immediate_delete);
        let deleted = to_delete.len();
        for (id, thumb_path) in to_delete {
            if !thumb_path.is_empty() {
                let _ = fs::remove_file(&thumb_path);
            }
            let _ = self
                .conn
                .execute("DELETE FROM clips WHERE id = ?1", params![id]);
        }
        Ok((deleted, present_rows))
    }

    pub fn sync_folder(&self, clips_root: &Path) -> Result<(), String> {
        if !clips_root.is_dir() {
            return Err(format!("Clips folder unavailable: {}", clips_root.display()));
        }
        let thumb_dir = clips_root.join(".thumbnails");
        if thumb_dir.exists() {
            crate::win_ffi::hide_path(&thumb_dir);
        }
        let existing = self.list_all_including_deleted()?;
        let mut prune_err: Option<String> = None;
        let present_rows = match self.prune_missing_from(clips_root, existing, None) {
            Ok((_, present)) => present,
            Err(e) => {
                crate::log::warn("library", &format!("prune skipped: {e}"));
                prune_err = Some(e);
                Vec::new()
            }
        };
        for rec in &present_rows {
            if rec.duration_secs <= 0.0
                || rec.width == 0
                || rec.codec.is_empty()
                || rec.codec == "UNKNOWN"
                || (rec.size_bytes > 2_000_000 && rec.duration_secs < 1.5)
            {
                let p = Path::new(&rec.file_path);
                if !p.is_file() {
                    continue;
                }
                let is_mp4 = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
                if !is_mp4 {
                    continue;
                }
                let size_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                match probe_mp4_metadata(p) {
                    Ok(m) => {
                        let _ = self.update_clip_after_edit(
                            rec.id,
                            m.duration_secs,
                            m.width,
                            m.height,
                            m.fps,
                            &m.codec,
                            size_bytes,
                            None,
                        );
                        if rec.thumb_path.is_empty() || !Path::new(&rec.thumb_path).exists() {
                            let tp = thumb_path_for(clips_root, p);
                            let seek = (m.duration_secs * 0.15).clamp(0.2, 0.5);
                            if extract_mp4_thumbnail_jpg(p, &tp, seek).is_ok() {
                                let _ = self.conn.execute(
                                    "UPDATE clips SET thumb_path = ?1 WHERE id = ?2",
                                    params![tp.to_string_lossy().into_owned(), rec.id],
                                );
                            }
                        }
                    }
                    Err(e) => warn_probe_once(&rec.file_path, size_bytes, &e),
                }
            }
        }
        for rec in &present_rows {
            if rec.thumb_path.is_empty() || !Path::new(&rec.thumb_path).exists() {
                let tp = thumb_path_for(clips_root, Path::new(&rec.file_path));
                if extract_mp4_thumbnail_jpg(Path::new(&rec.file_path), &tp, 0.2).is_ok() {
                    let _ = self.conn.execute(
                        "UPDATE clips SET thumb_path = ?1 WHERE id = ?2",
                        params![tp.to_string_lossy().into_owned(), rec.id],
                    );
                }
            }
        }

        let disk_files = scan_media_files(clips_root);
        let mut registered_new = 0_usize;
        for file in disk_files {
            let fp_str = file.to_string_lossy().into_owned();
            if self.get_by_path(&fp_str)?.is_some() {
                continue;
            }
            let meta_fs = fs::metadata(&file).ok();
            let size_bytes = meta_fs.as_ref().map(|m| m.len()).unwrap_or(0);
            let ext_upper = file
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "UNKNOWN".to_owned());
            let (dur, w, h, fps, codec) = if ext_upper == "MP4" {
                match probe_mp4_metadata(&file) {
                    Ok(m) => (m.duration_secs, m.width, m.height, m.fps, m.codec),
                    Err(e) => {
                        warn_probe_once(&fp_str, size_bytes, &e);
                        (0.0, 0, 0, 0, ext_upper)
                    }
                }
            } else {
                (0.0, 0, 0, 0, ext_upper)
            };
            let title = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Captured Clip")
                .to_owned();
            let game = infer_game_from_path(&file, clips_root);
            let created = meta_fs
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or_else(unix_now_secs);

            if self
                .register_clip(&file, clips_root, &title, &game, dur, w, h, fps, &codec, created)
                .is_ok()
            {
                registered_new += 1;
            }
        }
        self.prune_orphan_thumbnails(clips_root)?;
        if let Some(e) = prune_err {
            if registered_new == 0 {
                return Err(e);
            }
        }
        Ok(())
    }

    fn prune_orphan_thumbnails(&self, clips_root: &Path) -> Result<(), String> {
        let thumb_dir = clips_root.join(".thumbnails");
        if !thumb_dir.is_dir() {
            return Ok(());
        }
        let mut live_thumbs: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        for rec in self.list_all_including_deleted()? {
            if !rec.thumb_path.is_empty() {
                live_thumbs.insert(PathBuf::from(&rec.thumb_path));
            }
            live_thumbs.insert(thumb_path_for(clips_root, Path::new(&rec.file_path)));
        }
        if let Ok(entries) = fs::read_dir(&thumb_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() && !live_thumbs.contains(&p) {
                    let _ = fs::remove_file(p);
                }
            }
        }
        Ok(())
    }

    pub fn list_active_clips(&self) -> Result<Vec<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips
                 WHERE deleted_at_unix IS NULL
                 ORDER BY created_at_unix DESC, id DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_clip)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for rec in rows.flatten() {
            out.push(rec);
        }
        Ok(out)
    }

    fn list_all_including_deleted(&self) -> Result<Vec<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn get_by_id(&self, id: i64) -> Result<Option<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips WHERE id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query_map(params![id], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.next().and_then(Result::ok))
    }

    pub fn get_by_path(&self, fp: &str) -> Result<Option<ClipRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                        size_bytes, created_at_unix, favorite, collection
                 FROM clips WHERE file_path = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query_map(params![fp], row_to_clip).map_err(|e| e.to_string())?;
        Ok(rows.next().and_then(Result::ok))
    }

    pub fn toggle_favorite(&self, id: i64) -> Result<bool, String> {
        self.conn
            .execute(
                "UPDATE clips SET favorite = CASE WHEN favorite = 0 THEN 1 ELSE 0 END WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        let rec = self.get_by_id(id)?.ok_or_else(|| "Clip not found".to_owned())?;
        Ok(rec.favorite)
    }

    pub fn rename_clip(&self, id: i64, new_title: &str) -> Result<ClipRecord, String> {
        let clean_title = new_title.trim();
        if clean_title.is_empty() {
            return Err("Title cannot be empty".to_owned());
        }
        let rec = self.get_by_id(id)?.ok_or_else(|| "Clip not found".to_owned())?;
        let old_path = Path::new(&rec.file_path);
        if !old_path.exists() {
            return Err("Clip file is missing on disk".to_owned());
        }
        let ext = old_path.extension().and_then(|s| s.to_str()).unwrap_or("mp4");
        let safe_stem = sanitize_filename(clean_title);
        let mut new_path = old_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(format!("{safe_stem}.{ext}"));

        if new_path != old_path {
            let same_ci = old_path
                .to_string_lossy()
                .eq_ignore_ascii_case(&new_path.to_string_lossy());
            if !same_ci && new_path.exists() {
                new_path = old_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(format!("{safe_stem}_{id}.{ext}"));
            }
            fs::rename(old_path, &new_path).map_err(|e| format!("rename file: {e}"))?;
        }

        let mut new_thumb_str = rec.thumb_path.clone();
        let mut renamed_thumb_from_to: Option<(PathBuf, PathBuf)> = None;
        if new_path != old_path && !rec.thumb_path.is_empty() {
            let old_thumb = Path::new(&rec.thumb_path);
            if let Some(root) = old_thumb.parent().and_then(|p| p.parent()) {
                let candidate = thumb_path_for(root, &new_path);
                if old_thumb.exists()
                    && candidate != old_thumb
                    && fs::rename(old_thumb, &candidate).is_ok()
                {
                    renamed_thumb_from_to = Some((old_thumb.to_path_buf(), candidate.clone()));
                }
                new_thumb_str = candidate.to_string_lossy().into_owned();
            }
        }

        let new_fp_str = new_path.to_string_lossy().into_owned();
        if let Err(e) = self.conn.execute(
            "UPDATE clips SET title = ?1, file_path = ?2, thumb_path = ?3 WHERE id = ?4",
            params![clean_title, new_fp_str, new_thumb_str, id],
        ) {
            if new_path != old_path {
                let _ = fs::rename(&new_path, old_path);
            }
            if let Some((old_t, new_t)) = renamed_thumb_from_to {
                let _ = fs::rename(new_t, old_t);
            }
            return Err(e.to_string());
        }
        self.get_by_id(id)?.ok_or_else(|| "Clip missing after rename".to_owned())
    }

    pub fn set_collection(&self, id: i64, collection: Option<&str>) -> Result<(), String> {
        let col_val = collection.map(str::trim).filter(|s| !s.is_empty());
        self.conn
            .execute(
                "UPDATE clips SET collection = ?1 WHERE id = ?2",
                params![col_val, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn soft_delete_clip(&self, id: i64, now_unix: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET deleted_at_unix = ?1 WHERE id = ?2",
                params![now_unix, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn undo_delete_clip(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET deleted_at_unix = NULL WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

#[allow(clippy::too_many_arguments)]
    pub fn update_clip_after_edit(
        &self,
        id: i64,
        duration_secs: f32,
        width: u32,
        height: u32,
        fps: u32,
        codec: &str,
        size_bytes: u64,
        new_paths: Option<(&Path, &Path)>,
    ) -> Result<(), String> {
        match new_paths {
            Some((file_path, thumb_path)) => self.conn.execute(
                "UPDATE clips SET duration_secs = ?1, width = ?2, height = ?3, fps = ?4, codec = ?5, size_bytes = ?6, file_path = ?7, thumb_path = ?8 WHERE id = ?9",
                params![
                    duration_secs as f64,
                    width as i64,
                    height as i64,
                    fps as i64,
                    codec,
                    size_bytes as i64,
                    file_path.to_string_lossy(),
                    thumb_path.to_string_lossy(),
                    id
                ],
            ),
            None => self.conn.execute(
                "UPDATE clips SET duration_secs = ?1, width = ?2, height = ?3, fps = ?4, codec = ?5, size_bytes = ?6 WHERE id = ?7",
                params![duration_secs as f64, width as i64, height as i64, fps as i64, codec, size_bytes as i64, id],
            ),
        }
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn purge_expired_deletes(&self, now_unix: i64, grace_secs: i64) -> Result<usize, String> {
        let cutoff = now_unix - grace_secs;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path FROM clips WHERE deleted_at_unix IS NOT NULL AND deleted_at_unix <= ?1",
            )
            .map_err(|e| e.to_string())?;
        let targets: Vec<(i64, String, String)> = stmt
            .query_map(params![cutoff], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();

        let mut purged = 0_usize;
        for (id, fp, tp) in targets {
            if !remove_clip_and_thumb(&fp, &tp) {
                warn_purge_once(&fp);
                continue;
            }
            let _ = self.conn.execute("DELETE FROM clips WHERE id = ?1", params![id]);
            purged += 1;
        }
        Ok(purged)
    }

    pub fn enforce_quota(
        &self,
        clips_root: &Path,
        max_storage_bytes: u64,
        auto_delete_oldest: bool,
        exclude_id: Option<i64>,
    ) -> Result<usize, String> {
        if !auto_delete_oldest || max_storage_bytes == 0 {
            return Ok(0);
        }
        invalidate_disk_usage_cache();
        let mut used = total_disk_usage_bytes(clips_root);
        if used <= max_storage_bytes {
            return Ok(0);
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumb_path, size_bytes FROM clips
                 WHERE favorite = 0 AND deleted_at_unix IS NULL
                 ORDER BY created_at_unix ASC, id ASC",
            )
            .map_err(|e| e.to_string())?;
        let candidates: Vec<(i64, String, String, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        let strip_verbatim = |s: &str| -> String {
            let norm = s.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
            if let Some(rest) = norm.strip_prefix(r"\\?\unc\") {
                format!(r"\\{rest}")
            } else if let Some(rest) = norm.strip_prefix(r"\\?\") {
                rest.to_owned()
            } else {
                norm
            }
        };
        let root_norm = strip_verbatim(&clips_root.to_string_lossy());
        let mut removed = 0;
        for (id, fp, tp, _db_size) in candidates {
            if used <= max_storage_bytes {
                break;
            }
            if Some(id) == exclude_id {
                continue;
            }
            let fp_norm = strip_verbatim(&fp);
            if fp_norm != root_norm && !fp_norm.starts_with(&format!("{root_norm}\\")) {
                continue;
            }
            let disk_bytes = fs::metadata(&fp).map(|m| m.len()).ok();
            if !remove_clip_and_thumb(&fp, &tp) {
                continue;
            }
            let _ = self.conn.execute("DELETE FROM clips WHERE id = ?1", params![id]);
            if let Some(b) = disk_bytes {
                used = used.saturating_sub(b);
            }
            removed += 1;
        }
        if removed > 0 {
            invalidate_disk_usage_cache();
            let _ = total_disk_usage_bytes(clips_root);
        }
        Ok(removed)
    }
}

fn warn_probe_once(path: &str, bytes: u64, err: &str) {
    static WARNED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let key = format!("{path}|{bytes}");
    let lock = WARNED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if guard.insert(key) {
        crate::log::warn("library", &format!("probe failed: {path} ({bytes} bytes): {err}"));
    }
}

fn warn_purge_once(path: &str) {
    static WARNED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let lock = WARNED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if guard.insert(path.to_owned()) {
        crate::log::warn("library", &format!("purge skipped (file locked or undeletable): {path}"));
    }
}

fn remove_clip_and_thumb(file_path: &str, thumb_path: &str) -> bool {
    let fp = Path::new(file_path);
    if !fp.exists() {
        if !thumb_path.is_empty() {
            let _ = fs::remove_file(thumb_path);
        }
        return true;
    }
    let del_res = crate::win_ffi::move_to_recycle_bin(fp);
    if del_res.is_err() && fp.exists() {
        return false;
    }
    if !thumb_path.is_empty() {
        let _ = fs::remove_file(thumb_path);
    }
    true
}

fn row_to_clip(r: &rusqlite::Row<'_>) -> rusqlite::Result<ClipRecord> {
    Ok(ClipRecord {
        id: r.get(0)?,
        file_path: r.get(1)?,
        thumb_path: r.get(2)?,
        title: r.get(3)?,
        game: r.get(4)?,
        duration_secs: r.get::<_, f64>(5)? as f32,
        width: u32::try_from(r.get::<_, i64>(6)?)
            .ok()
            .filter(|&v| (16..=16384).contains(&v))
            .unwrap_or(0),
        height: u32::try_from(r.get::<_, i64>(7)?)
            .ok()
            .filter(|&v| (16..=16384).contains(&v))
            .unwrap_or(0),
        fps: u32::try_from(r.get::<_, i64>(8)?)
            .ok()
            .filter(|&v| (1..=480).contains(&v))
            .unwrap_or(0),
        codec: r.get(9)?,
        size_bytes: u64::try_from(r.get::<_, i64>(10)?).unwrap_or(0),
        created_at_unix: r.get(11)?,
        favorite: r.get::<_, i64>(12)? != 0,
        collection: r.get(13)?,
    })
}

pub fn free_disk_space_bytes(path: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide = crate::win_ffi::to_wide_null(&path.to_string_lossy());
    let mut avail = 0_u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut avail),
            None,
            None,
        )
        .is_ok()
    };
    if ok { Some(avail) } else { None }
}

fn total_disk_usage_bytes_uncached(root: &Path) -> u64 {
    let mut sum = 0_u64;
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if is_reparse_point(&p) {
                continue;
            }
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name != ".thumbnails" {
                    sum += total_disk_usage_bytes_uncached(&p);
                }
            } else if let Ok(meta) = entry.metadata() {
                sum += meta.len();
            }
        }
    }
    sum
}

static DISK_USAGE_CACHE: std::sync::OnceLock<
    std::sync::Mutex<Option<(PathBuf, std::time::Instant, u64)>>,
> = std::sync::OnceLock::new();

pub fn invalidate_disk_usage_cache() {
    if let Some(lock) = DISK_USAGE_CACHE.get() {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }
}

pub fn total_disk_usage_bytes(root: &Path) -> u64 {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    let lock = DISK_USAGE_CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_root, at, bytes)) = guard.as_ref() {
            if cached_root == root && at.elapsed() < Duration::from_secs(30) {
                return *bytes;
            }
        }
    }
    let sum = total_disk_usage_bytes_uncached(root);
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some((root.to_path_buf(), Instant::now(), sum));
    sum
}

fn is_reparse_point(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    match fs::symlink_metadata(p) {
        Ok(m) => m.file_type().is_symlink() || (m.file_attributes() & 0x0400) != 0,
        Err(_) => false,
    }
}

fn scan_media_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if is_reparse_point(root) {
        return out;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if is_reparse_point(&p) {
                continue;
            }
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if !name.starts_with('.') {
                    out.extend(scan_media_files(&p));
                }
            } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                let lower = ext.to_ascii_lowercase();
                if lower == "mp4" || lower == "mkv" {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn infer_game_from_path(file: &Path, root: &Path) -> String {
    if let Ok(rel) = file.strip_prefix(root) {
        let mut comps = rel.components();
        if let Some(first) = comps.next() {
            if comps.next().is_some() {
                return first.as_os_str().to_string_lossy().into_owned();
            }
        }
    }
    "Desktop".to_owned()
}

pub fn thumb_path_for(clips_root: &Path, video_path: &Path) -> PathBuf {
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("clip");
    let mut hash: u32 = 0x811c_9dc5;
    for b in video_path.to_string_lossy().to_ascii_lowercase().as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    clips_root
        .join(".thumbnails")
        .join(format!("{stem}_{hash:08x}_v2.jpg"))
}

pub fn sanitize_filename(name: &str) -> String {
    let out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = out.trim().trim_matches('.');
    if trimmed.is_empty() {
        return "Rewind_Clip".to_owned();
    }
    let stem_upper = trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem_upper.as_str()) {
        format!("{trimmed}_clip")
    } else {
        trimmed.to_owned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalClipPreview {
    pub file_name: String,
    pub target_game: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalClipSource {
    pub app_name: String,
    pub folder: PathBuf,
    pub clip_count: usize,
    pub total_bytes: u64,
    #[serde(default)]
    pub clips: Vec<ExternalClipPreview>,
}

fn is_generic_import_folder(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty()
        || matches!(
            lower.as_str(),
            "videos"
                | "clips"
                | "captures"
                | "recordings"
                | "nvidia"
                | "medal"
                | "outplayed"
                | "steelseries"
                | "obs"
                | "obs studio"
                | "rewind"
                | "rewindclips"
                | "games"
                | "temp"
                | "export"
                | "exports"
                | "imported"
        )
    {
        return true;
    }
    lower
        .chars()
        .all(|c| c.is_ascii_digit() || c == '-' || c == '_' || c == '.')
}

pub fn infer_import_game(file: &Path, src_root: &Path) -> String {
    if let Ok(rel) = file.strip_prefix(src_root) {
        let parents: Vec<String> = rel
            .parent()
            .into_iter()
            .flat_map(|p| p.components())
            .filter_map(|c| c.as_os_str().to_str())
            .map(|s| s.trim().to_owned())
            .collect();
        for folder in parents.into_iter().rev() {
            if !is_generic_import_folder(&folder) {
                return folder;
            }
        }
    }
    if let Some(root_name) = src_root.file_name().and_then(|s| s.to_str()) {
        if !is_generic_import_folder(root_name) {
            return root_name.trim().to_owned();
        }
    }
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    const KNOWN_GAMES: &[(&[&str], &str)] = &[
        (&["fortnite"], "Fortnite"),
        (&["valorant"], "Valorant"),
        (&["counter-strike 2", "counter strike 2", "cs2", "csgo"], "Counter-Strike 2"),
        (&["minecraft"], "Minecraft"),
        (&["roblox"], "Roblox"),
        (&["apex legends", "apex"], "Apex Legends"),
        (&["league of legends"], "League of Legends"),
        (&["overwatch"], "Overwatch 2"),
        (&["rocket league"], "Rocket League"),
        (&["warzone", "call of duty", "mw3", "bo6"], "Call of Duty"),
        (&["grand theft auto", "gtav", "gta v", "gta5"], "Grand Theft Auto V"),
        (&["rainbow six", "r6siege"], "Rainbow Six Siege"),
        (&["tarkov"], "Escape from Tarkov"),
        (&["marvel rivals"], "Marvel Rivals"),
        (&["deadlock"], "Deadlock"),
        (&["elden ring"], "Elden Ring"),
        (&["pubg"], "PUBG"),
        (&["rust"], "Rust"),
        (&["rob run"], "ROB RUN"),
    ];
    for (needles, canonical) in KNOWN_GAMES {
        if needles.iter().any(|n| stem.contains(n)) {
            return (*canonical).to_owned();
        }
    }
    "Imported".to_owned()
}

pub fn inspect_clip_folder(app_name: &str, folder: &Path) -> Option<ExternalClipSource> {
    if !folder.is_dir() {
        return None;
    }
    let files = scan_media_files(folder);
    if files.is_empty() {
        return None;
    }
    let mut total_bytes = 0_u64;
    let mut clips = Vec::with_capacity(files.len());
    for p in &files {
        let size_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        total_bytes = total_bytes.saturating_add(size_bytes);
        let file_name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("clip")
            .to_owned();
        let target_game = infer_import_game(p, folder);
        clips.push(ExternalClipPreview {
            file_name,
            target_game,
            size_bytes,
        });
    }
    Some(ExternalClipSource {
        app_name: app_name.to_owned(),
        folder: folder.to_path_buf(),
        clip_count: files.len(),
        total_bytes,
        clips,
    })
}

fn read_shadowplay_folder() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(crate::win_ffi::system_exe("reg.exe"))
        .args([
            "query",
            r"HKCU\Software\NVIDIA Corporation\Global\ShadowPlay\NVSPCAPS",
            "/v",
            "DefaultPathW",
        ])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        if let Some(idx) = line.find("REG_SZ") {
            let val = line[idx + 6..].trim();
            if !val.is_empty() {
                return Some(PathBuf::from(val));
            }
        }
    }
    None
}

fn read_obs_record_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(appdata) = std::env::var("APPDATA") else {
        return out;
    };
    let profiles_dir = PathBuf::from(appdata).join("obs-studio").join("basic").join("profiles");
    let Ok(entries) = fs::read_dir(profiles_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let ini = entry.path().join("basic.ini");
        if let Ok(text) = fs::read_to_string(&ini) {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("RecFilePath=") {
                    let trimmed = rest.trim();
                    if !trimmed.is_empty() {
                        out.push(PathBuf::from(trimmed));
                    }
                }
            }
        }
    }
    out
}

pub fn scan_external_clip_sources(rewind_clips_root: &Path) -> Vec<ExternalClipSource> {
    let mut candidates: Vec<(&str, PathBuf)> = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let vids = PathBuf::from(profile).join("Videos");
        candidates.push(("Medal.tv", vids.join("Medal")));
        candidates.push(("NVIDIA ShadowPlay", vids.join("NVIDIA")));
        candidates.push(("SteelSeries Moments", vids.join("SteelSeries")));
        candidates.push(("Outplayed", vids.join("Overwolf").join("Outplayed")));
        candidates.push(("Xbox Game Bar", vids.join("Captures")));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(("Medal.tv", PathBuf::from(local).join("Medal").join("Clips")));
    }
    if let Some(sp) = read_shadowplay_folder() {
        candidates.push(("NVIDIA ShadowPlay", sp));
    }
    for obs_dir in read_obs_record_folders() {
        candidates.push(("OBS Studio", obs_dir));
    }

    let rewind_norm = fs::canonicalize(rewind_clips_root)
        .unwrap_or_else(|_| rewind_clips_root.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    for (app, path) in candidates {
        let norm = fs::canonicalize(&path)
            .unwrap_or_else(|_| path.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if norm == rewind_norm || !seen.insert(norm) {
            continue;
        }
        if let Some(src) = inspect_clip_folder(app, &path) {
            found.push(src);
        }
    }
    found
}

pub fn import_external_clips(
    sources: &[PathBuf],
    clips_root: &Path,
    move_files: bool,
) -> Result<(usize, usize), String> {
    fs::create_dir_all(clips_root).map_err(|e| format!("Failed to create clips folder: {e}"))?;
    let clips_norm = fs::canonicalize(clips_root)
        .unwrap_or_else(|_| clips_root.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut existing_keys: std::collections::HashSet<(String, u64)> = scan_media_files(clips_root)
        .into_iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?.to_ascii_lowercase();
            let len = fs::metadata(&p).ok()?.len();
            Some((name, len))
        })
        .collect();
    let mut imported = 0_usize;
    let mut skipped = 0_usize;
    let mut dup_skipped = 0_usize;

    for src_root in sources {
        if !src_root.is_dir() {
            continue;
        }
        let src_norm = fs::canonicalize(src_root)
            .unwrap_or_else(|_| src_root.to_path_buf())
            .to_string_lossy()
            .to_ascii_lowercase();
        if src_norm == clips_norm
            || src_norm.starts_with(&format!("{clips_norm}\\"))
            || src_norm.starts_with(&format!("{clips_norm}/"))
        {
            continue;
        }
        let files = scan_media_files(src_root);
        for file in files {
            let Some(file_name) = file.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let src_len = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
            if src_len == 0 {
                skipped += 1;
                continue;
            }
            let key = (file_name.to_ascii_lowercase(), src_len);
            if existing_keys.contains(&key) {
                skipped += 1;
                dup_skipped += 1;
                continue;
            }
            let game = infer_import_game(&file, src_root);
            let dest_dir = clips_root.join(sanitize_filename(&game));
            if fs::create_dir_all(&dest_dir).is_err() {
                skipped += 1;
                continue;
            }

            let mut dest = dest_dir.join(file_name);
            if dest.exists() {
                let dst_len = fs::metadata(&dest).map(|m| m.len()).unwrap_or(u64::MAX);
                if dst_len == src_len {
                    skipped += 1;
                    continue;
                }
                let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
                let ext = file.extension().and_then(|s| s.to_str()).unwrap_or("mp4");
                let mut n = 1_u32;
                loop {
                    let cand = dest_dir.join(format!("{stem}_imported_{n}.{ext}"));
                    if !cand.exists() {
                        dest = cand;
                        break;
                    }
                    n += 1;
                }
            }

            let ok = if move_files {
                if fs::rename(&file, &dest).is_ok() {
                    true
                } else if fs::copy(&file, &dest).is_ok() {
                    let _ = fs::remove_file(&file);
                    true
                } else {
                    false
                }
            } else {
                fs::copy(&file, &dest).is_ok()
            };
            if ok {
                existing_keys.insert(key);
                imported += 1;
            } else {
                skipped += 1;
            }
        }
    }
    if dup_skipped > 0 {
        crate::log::info(
            "library",
            &format!("import skipped {dup_skipped} already-present clip(s)"),
        );
    }
    Ok((imported, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VideoCodec;
    use crate::ring_buffer::{EncodedPacket, PacketTrack};

    #[test]
    fn corrupt_mp4_warns_once_mkv_not_unknown_and_import_dedups() {
        let base = std::env::temp_dir().join(format!(
            "rewind_lib_test_{}_{}",
            std::process::id(),
            unix_now_secs()
        ));
        let clips_root = base.join("clips");
        let src_dir = base.join("import_src");
        fs::create_dir_all(&clips_root).expect("mkdir clips");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        let lib = ClipLibrary::open(&base.join("clips.db")).expect("open db");

        let corrupt_mp4 = clips_root.join("corrupt.mp4");
        fs::write(&corrupt_mp4, b"not a valid mp4").expect("write corrupt");
        let mkv = clips_root.join("sample.mkv");
        fs::write(&mkv, b"dummy mkv").expect("write mkv");

        lib.sync_folder(&clips_root).expect("first sync");
        lib.sync_folder(&clips_root).expect("second sync");

        let mkv_rec = lib
            .get_by_path(&mkv.to_string_lossy())
            .expect("get mkv")
            .expect("mkv registered");
        assert_eq!(mkv_rec.codec, "MKV");

        let valid_mp4 = src_dir.join("valid.mp4");
        let pkt = EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 0,
            dts_100ns: 0,
            duration_100ns: 166_667,
            is_idr_keyframe: true,
            data: vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E, 0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80, 0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84].into(),
        };
        crate::remuxer::mux_packets_to_mp4(&valid_mp4, &[pkt], 1280, 720, 60, VideoCodec::H264, false)
            .expect("mux valid mp4");

        let (imp1, skip1) = import_external_clips(std::slice::from_ref(&src_dir), &clips_root, false).expect("import 1");
        assert_eq!(imp1, 1);
        assert_eq!(skip1, 0);
        let (imp2, skip2) = import_external_clips(&[src_dir], &clips_root, false).expect("import 2");
        assert_eq!(imp2, 0);
        assert_eq!(skip2, 1);

        lib.sync_folder(&clips_root).expect("sync after import");
        let imported_mp4 = clips_root.join("import_src").join("valid.mp4");
        let valid_rec = lib
            .get_by_path(&imported_mp4.to_string_lossy())
            .expect("get valid")
            .expect("valid registered");
        assert_eq!(valid_rec.width, 1280);
        assert_eq!(valid_rec.codec, "H.264");

        let heal_mp4 = clips_root.join("heal_me.mp4");
        fs::copy(&valid_mp4, &heal_mp4).expect("copy heal mp4");
        let broken = lib
            .register_clip(&heal_mp4, &clips_root, "Heal", "Test", 0.0, 0, 0, 0, "UNKNOWN", 100)
            .expect("register broken");
        assert_eq!(broken.codec, "UNKNOWN");
        lib.sync_folder(&clips_root).expect("sync heal");
        let healed = lib
            .get_by_id(broken.id)
            .expect("get healed")
            .expect("healed exists");
        assert_eq!(healed.width, 1280);
        assert_eq!(healed.codec, "H.264");
        assert!(healed.duration_secs > 0.0);

        let _ = fs::remove_dir_all(&base);
    }
}
