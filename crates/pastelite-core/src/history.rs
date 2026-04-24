use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, RgbaImage};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::database::Database;
use crate::error::Result;
use crate::settings::{clamp_history_max_items, current_history_max_items};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryItemKind {
    Text,
    Code,
    Link,
    Image,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryImageInfo {
    pub full_res_path: PathBuf,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub preview_height: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntryViewModel {
    pub history_id: String,
    pub title: Option<String>,
    pub value: Option<String>,
    pub value_preview: String,
    pub kind: HistoryItemKind,
    pub is_pinned: bool,
    pub is_favorite: bool,
    pub copied_from_app: Option<String>,
    pub image: Option<HistoryImageInfo>,
    pub updated_at: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryQuery {
    pub search_text: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrimHistoryReport {
    pub requested_max_items: i32,
    pub deleted_count: usize,
    pub deleted_history_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearHistoryReport {
    pub deleted_count: usize,
    pub deleted_image_file_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryCaptureResult {
    Ignored,
    Inserted { history_id: String },
    Updated { history_id: String },
}

static HISTORY_ID_COUNTER: AtomicU64 = AtomicU64::new(1);

impl Default for HistoryQuery {
    fn default() -> Self {
        Self {
            search_text: None,
            limit: 100,
            offset: 0,
        }
    }
}

pub(crate) fn query_history(
    db: &Database,
    query: HistoryQuery,
) -> Result<Vec<HistoryEntryViewModel>> {
    let connection = db.connection()?;
    let search_term = query.search_text.unwrap_or_default().trim().to_string();
    let pattern = format!("%{}%", escape_like_pattern(&search_term));
    let mut statement = connection.prepare(
        "
    SELECT
      history_id,
      title,
      value,
      value_preview,
      is_image,
      is_code,
      is_link,
      is_pinned,
      is_favorite,
      image_path_full_res,
      image_preview_height,
      image_height,
      image_width,
      copied_from_app,
      updated_at,
      created_at
    FROM clipboard_history
    WHERE (?1 = '' OR
      COALESCE(title, '') LIKE ?2 ESCAPE '\\' OR
      COALESCE(value, '') LIKE ?2 ESCAPE '\\' OR
      COALESCE(value_preview, '') LIKE ?2 ESCAPE '\\' OR
      COALESCE(copied_from_app, '') LIKE ?2 ESCAPE '\\')
    ORDER BY updated_at DESC, created_at DESC, history_id DESC
    LIMIT ?3 OFFSET ?4
    ",
    )?;

    let rows = statement.query_map(
        params![
            search_term,
            pattern,
            query.limit as i64,
            query.offset as i64
        ],
        |row| {
            let image_path: Option<String> = row.get(9)?;
            let is_image = row.get::<_, Option<bool>>(4)?.unwrap_or(false);
            let is_code = row.get::<_, Option<bool>>(5)?.unwrap_or(false);
            let is_link = row.get::<_, Option<bool>>(6)?.unwrap_or(false);
            let title: Option<String> = row.get(1)?;
            let value: Option<String> = row.get(2)?;
            let raw_preview: Option<String> = row.get(3)?;
            let value_preview = raw_preview
                .filter(|preview| !preview.trim().is_empty())
                .or_else(|| title.clone())
                .or_else(|| value.clone())
                .unwrap_or_else(|| {
                    if is_image {
                        "Image".to_string()
                    } else {
                        String::new()
                    }
                });

            Ok(HistoryEntryViewModel {
                history_id: row.get(0)?,
                title,
                value,
                value_preview,
                kind: resolve_kind(is_image, is_code, is_link),
                is_pinned: row.get::<_, Option<bool>>(7)?.unwrap_or(false),
                is_favorite: row.get::<_, Option<bool>>(8)?.unwrap_or(false),
                copied_from_app: row.get(13)?,
                image: image_path.map(|stored_path| HistoryImageInfo {
                    full_res_path: db.paths().resolve_image_path(&stored_path),
                    preview_height: row.get(10).ok(),
                    height: row.get(11).ok(),
                    width: row.get(12).ok(),
                }),
                updated_at: row.get(14)?,
                created_at: row.get(15)?,
            })
        },
    )?;

    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

pub(crate) fn get_history_entry_by_id(
    db: &Database,
    history_id: &str,
) -> Result<Option<HistoryEntryViewModel>> {
    let connection = db.connection()?;
    let mut statement = connection.prepare(
        "
    SELECT
      history_id,
      title,
      value,
      value_preview,
      is_image,
      is_code,
      is_link,
      is_pinned,
      is_favorite,
      image_path_full_res,
      image_preview_height,
      image_height,
      image_width,
      copied_from_app,
      updated_at,
      created_at
    FROM clipboard_history
    WHERE history_id = ?1
    ",
    )?;

    statement
        .query_row(params![history_id], |row| {
            let image_path: Option<String> = row.get(9)?;
            let is_image = row.get::<_, Option<bool>>(4)?.unwrap_or(false);
            let is_code = row.get::<_, Option<bool>>(5)?.unwrap_or(false);
            let is_link = row.get::<_, Option<bool>>(6)?.unwrap_or(false);
            let title: Option<String> = row.get(1)?;
            let value: Option<String> = row.get(2)?;
            let raw_preview: Option<String> = row.get(3)?;
            let value_preview = raw_preview
                .filter(|preview| !preview.trim().is_empty())
                .or_else(|| title.clone())
                .or_else(|| value.clone())
                .unwrap_or_default();

            Ok(HistoryEntryViewModel {
                history_id: row.get(0)?,
                title,
                value,
                value_preview,
                kind: resolve_kind(is_image, is_code, is_link),
                is_pinned: row.get::<_, Option<bool>>(7)?.unwrap_or(false),
                is_favorite: row.get::<_, Option<bool>>(8)?.unwrap_or(false),
                copied_from_app: row.get(13)?,
                image: image_path.map(|stored_path| HistoryImageInfo {
                    full_res_path: db.paths().resolve_image_path(&stored_path),
                    preview_height: row.get(10).ok(),
                    height: row.get(11).ok(),
                    width: row.get(12).ok(),
                }),
                updated_at: row.get(14)?,
                created_at: row.get(15)?,
            })
        })
        .optional()
        .map_err(Into::into)
}

pub(crate) fn load_history_preview_png(db: &Database, history_id: &str) -> Result<Option<Vec<u8>>> {
    let connection = db.connection()?;
    connection
        .query_row(
            "
    SELECT image_data_low_res
    FROM clipboard_history
    WHERE history_id = ?1 AND COALESCE(is_image, 0) = 1
    ",
            params![history_id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()
        .map(|value| value.flatten())
        .map_err(Into::into)
}

pub(crate) fn trim_history(db: &Database, max_items: Option<i32>) -> Result<TrimHistoryReport> {
    let requested_max_items = clamp_history_max_items(max_items);
    let connection = db.connection()?;
    let mut statement = connection.prepare(
        "
    SELECT history_id, image_path_full_res
    FROM clipboard_history
    WHERE COALESCE(is_pinned, 0) = 0
    ORDER BY updated_at DESC, created_at DESC, history_id DESC
    LIMIT -1 OFFSET ?1
    ",
    )?;

    let rows = statement.query_map(params![requested_max_items], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })?;

    let candidates = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    if candidates.is_empty() {
        return Ok(TrimHistoryReport {
            requested_max_items,
            deleted_count: 0,
            deleted_history_ids: Vec::new(),
        });
    }

    let tx = connection.unchecked_transaction()?;
    let mut delete_statement = tx.prepare("DELETE FROM clipboard_history WHERE history_id = ?1")?;
    let mut deleted_history_ids = Vec::with_capacity(candidates.len());

    for (history_id, _) in &candidates {
        delete_statement.execute(params![history_id])?;
        deleted_history_ids.push(history_id.clone());
    }

    drop(delete_statement);
    tx.commit()?;

    for (_, image_path) in candidates {
        if let Some(stored_path) = image_path {
            let absolute_path = db.paths().resolve_image_path(&stored_path);
            if absolute_path.exists() {
                let _ = fs::remove_file(&absolute_path);
            }
        }
    }

    Ok(TrimHistoryReport {
        deleted_count: deleted_history_ids.len(),
        requested_max_items,
        deleted_history_ids,
    })
}

pub(crate) fn clear_history(db: &Database) -> Result<ClearHistoryReport> {
    let connection = db.connection()?;
    let deleted_count =
        connection.query_row("SELECT COUNT(*) FROM clipboard_history", [], |row| {
            row.get::<_, i64>(0)
        })? as usize;

    connection.execute("DELETE FROM clipboard_history", [])?;
    let deleted_image_file_count = clear_directory_contents(&db.paths().clipboard_images_dir)?;

    Ok(ClearHistoryReport {
        deleted_count,
        deleted_image_file_count,
    })
}

pub(crate) fn capture_text(
    db: &Database,
    text: String,
    copied_from_app: Option<String>,
) -> Result<HistoryCaptureResult> {
    let normalized_text = text.trim().to_string();
    if normalized_text.is_empty() {
        return Ok(HistoryCaptureResult::Ignored);
    }

    let value_hash = sha1_hex(normalized_text.as_bytes());
    let connection = db.connection()?;

    if let Some(history_id) = connection
        .query_row(
            "
      SELECT history_id
      FROM clipboard_history
      WHERE value_hash = ?1 AND COALESCE(is_image, 0) = 0
      ORDER BY updated_at DESC, created_at DESC, history_id DESC
      LIMIT 1
      ",
            params![value_hash],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        update_existing_entry(&connection, &history_id, copied_from_app)?;
        return Ok(HistoryCaptureResult::Updated { history_id });
    }

    let history_id = next_history_id();
    let value_preview = make_value_preview(&normalized_text);
    let is_link = looks_like_link(&normalized_text);
    let now = current_timestamp_millis();

    connection.execute(
        "
    INSERT INTO clipboard_history (
      history_id,
      title,
      value,
      value_preview,
      value_hash,
      is_image,
      is_text,
      is_code,
      is_link,
      is_video,
      is_pinned,
      is_favorite,
      created_at,
      updated_at,
      copied_from_app
    )
    VALUES (?1, NULL, ?2, ?3, ?4, 0, ?5, 0, ?6, 0, 0, 0, ?7, ?7, ?8)
    ",
        params![
            history_id,
            normalized_text,
            value_preview,
            value_hash,
            !is_link,
            is_link,
            now,
            copied_from_app
        ],
    )?;

    trim_history(db, Some(current_history_max_items(db)?))?;

    Ok(HistoryCaptureResult::Inserted { history_id })
}

pub(crate) fn capture_image_png(
    db: &Database,
    png_bytes: Vec<u8>,
    copied_from_app: Option<String>,
) -> Result<HistoryCaptureResult> {
    if png_bytes.is_empty() {
        return Ok(HistoryCaptureResult::Ignored);
    }

    let image_hash = sha1_hex(&png_bytes);
    let connection = db.connection()?;

    if let Some(history_id) = connection
        .query_row(
            "
      SELECT history_id
      FROM clipboard_history
      WHERE image_hash = ?1 AND COALESCE(is_image, 0) = 1
      ORDER BY updated_at DESC, created_at DESC, history_id DESC
      LIMIT 1
      ",
            params![image_hash],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        update_existing_entry(&connection, &history_id, copied_from_app)?;
        return Ok(HistoryCaptureResult::Updated { history_id });
    }

    let dynamic_image = image::load_from_memory(&png_bytes)?;
    let rgba = dynamic_image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let preview_image = resize_image_if_needed(rgba.clone());
    let (_, preview_height) = preview_image.dimensions();
    let preview_png = encode_rgba_to_png(preview_image)?;

    let history_id = next_history_id();
    let folder_name = &history_id[..3];
    let folder_path = db.paths().clipboard_images_dir.join(folder_name);
    fs::create_dir_all(&folder_path)?;

    let full_res_path = folder_path.join(format!("{history_id}.png"));
    fs::write(&full_res_path, png_bytes)?;
    let stored_path = db.paths().relativize_image_path(&full_res_path);
    let now = current_timestamp_millis();

    connection.execute(
        "
    INSERT INTO clipboard_history (
      history_id,
      title,
      value,
      value_preview,
      is_image,
      image_path_full_res,
      image_data_low_res,
      image_preview_height,
      image_height,
      image_width,
      image_hash,
      is_pinned,
      is_favorite,
      created_at,
      updated_at,
      copied_from_app
    )
    VALUES (?1, NULL, NULL, 'Image', 1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, ?8, ?8, ?9)
    ",
        params![
            history_id,
            stored_path,
            preview_png,
            preview_height as i64,
            height as i64,
            width as i64,
            image_hash,
            now,
            copied_from_app
        ],
    )?;

    trim_history(db, Some(current_history_max_items(db)?))?;

    Ok(HistoryCaptureResult::Inserted { history_id })
}

fn resolve_kind(is_image: bool, is_code: bool, is_link: bool) -> HistoryItemKind {
    if is_image {
        HistoryItemKind::Image
    } else if is_code {
        HistoryItemKind::Code
    } else if is_link {
        HistoryItemKind::Link
    } else {
        HistoryItemKind::Text
    }
}

fn escape_like_pattern(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn current_timestamp_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

fn next_history_id() -> String {
    let counter = HISTORY_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{:x}{:x}", current_timestamp_millis(), counter)
}

fn update_existing_entry(
    connection: &rusqlite::Connection,
    history_id: &str,
    copied_from_app: Option<String>,
) -> Result<()> {
    connection.execute(
        "
    UPDATE clipboard_history
    SET updated_at = ?2,
        updated_date = CURRENT_TIMESTAMP,
        copied_from_app = ?3
    WHERE history_id = ?1
    ",
        params![history_id, current_timestamp_millis(), copied_from_app],
    )?;
    Ok(())
}

fn sha1_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn make_value_preview(text: &str) -> String {
    let normalized = text
        .lines()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\t', " ");

    let mut preview = String::new();
    for character in normalized.chars().take(140) {
        preview.push(character);
    }
    preview
}

fn looks_like_link(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn resize_image_if_needed(image: RgbaImage) -> RgbaImage {
    let (width, _) = image.dimensions();
    if width <= 400 {
        return image;
    }

    DynamicImage::ImageRgba8(image)
        .resize(400, 400, image::imageops::FilterType::Triangle)
        .to_rgba8()
}

fn encode_rgba_to_png(image: RgbaImage) -> Result<Vec<u8>> {
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image).write_to(&mut buffer, image::ImageOutputFormat::Png)?;
    Ok(buffer.into_inner())
}

fn clear_directory_contents(path: &PathBuf) -> Result<usize> {
    if !path.exists() {
        return Ok(0);
    }

    let mut deleted_file_count = 0;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let entry_path = entry.path();
        let file_type = entry.file_type()?;

        if file_type.is_dir() {
            deleted_file_count += clear_directory_contents(&entry_path)?;
            fs::remove_dir_all(&entry_path)?;
        } else {
            fs::remove_file(&entry_path)?;
            deleted_file_count += 1;
        }
    }

    Ok(deleted_file_count)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use rusqlite::params;

    use super::clear_history;
    use crate::{database::Database, paths::AppPaths};

    fn make_temp_dir(label: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before unix epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pastelite-{label}-{unique}"));
        fs::create_dir_all(&dir).expect("failed to create temp dir");
        dir
    }

    #[test]
    fn clears_history_rows_and_cached_images() {
        let root_dir = make_temp_dir("clear-history");
        let paths = AppPaths::from_app_support_dir(root_dir.clone());
        let db = Database::open(paths.clone()).expect("failed to open db");
        let connection = db.connection().expect("failed to connect db");

        connection
            .execute(
                "
                INSERT INTO settings (name, value_text, value_bool, value_int)
                VALUES (?1, NULL, NULL, ?2)
                ",
                params!["historyMaxItems", 88_i32],
            )
            .expect("failed to insert setting");

        let image_dir = paths.clipboard_images_dir.join("abc");
        fs::create_dir_all(&image_dir).expect("failed to create image dir");
        let image_path = image_dir.join("item.png");
        fs::write(&image_path, b"png").expect("failed to write image");

        connection
            .execute(
                "
                INSERT INTO clipboard_history (
                    history_id, value_preview, value, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5)
                ",
                params!["text-item", "hello", "hello", 1_i64, 1_i64],
            )
            .expect("failed to insert text history");
        connection
            .execute(
                "
                INSERT INTO clipboard_history (
                    history_id, value_preview, is_image, image_path_full_res, created_at, updated_at
                ) VALUES (?1, ?2, 1, ?3, ?4, ?5)
                ",
                params![
                    "image-item",
                    "Image",
                    "{{base_folder}}/clipboard-images/abc/item.png",
                    2_i64,
                    2_i64
                ],
            )
            .expect("failed to insert image history");

        let report = clear_history(&db).expect("failed to clear history");
        let remaining_history_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM clipboard_history", [], |row| {
                row.get(0)
            })
            .expect("failed to count history");
        let remaining_settings_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))
            .expect("failed to count settings");

        assert_eq!(report.deleted_count, 2);
        assert_eq!(report.deleted_image_file_count, 1);
        assert_eq!(remaining_history_count, 0);
        assert_eq!(remaining_settings_count, 1);
        assert!(paths.clipboard_images_dir.exists());
        assert!(!image_path.exists());

        fs::remove_dir_all(root_dir).expect("failed to remove temp dir");
    }
}
