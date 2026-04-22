use std::cmp::Reverse;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::Result;
use crate::paths::AppPaths;

const IMPORT_MARKER_FILENAME: &str = ".legacy-import-v1.done";

#[derive(Debug, Clone)]
pub(crate) struct Database {
    paths: AppPaths,
}

impl Database {
    pub(crate) fn open(paths: AppPaths) -> Result<Self> {
        fs::create_dir_all(&paths.app_support_dir)?;
        fs::create_dir_all(&paths.clipboard_images_dir)?;

        let db = Self { paths };
        let connection = db.connection()?;
        db.bootstrap_minimal_schema(&connection)?;
        db.import_legacy_state_if_needed(&connection)?;
        Ok(db)
    }

    pub(crate) fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub(crate) fn connection(&self) -> Result<Connection> {
        let connection = Connection::open(&self.paths.db_path)?;
        connection.busy_timeout(std::time::Duration::from_secs(3))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        Ok(connection)
    }

    fn bootstrap_minimal_schema(&self, connection: &Connection) -> Result<()> {
        connection.execute_batch(
            "
      CREATE TABLE IF NOT EXISTS settings (
          name TEXT PRIMARY KEY NOT NULL UNIQUE,
          value_text TEXT,
          value_bool BOOLEAN,
          value_int INTEGER
      );

      CREATE TABLE IF NOT EXISTS clipboard_history (
          history_id TEXT PRIMARY KEY NOT NULL,
          title TEXT,
          value TEXT,
          value_preview TEXT,
          value_more_preview_lines INTEGER DEFAULT 0,
          value_more_preview_chars INTEGER DEFAULT 0,
          value_hash TEXT,
          is_image BOOLEAN DEFAULT FALSE,
          image_path_full_res TEXT,
          image_data_low_res BLOB,
          image_preview_height INTEGER DEFAULT 0,
          image_height INTEGER DEFAULT 0,
          image_width INTEGER DEFAULT 0,
          image_data_url TEXT,
          image_hash TEXT,
          is_image_data BOOLEAN DEFAULT FALSE,
          is_masked BOOLEAN DEFAULT FALSE,
          is_text BOOLEAN DEFAULT FALSE,
          is_code BOOLEAN DEFAULT FALSE,
          is_link BOOLEAN DEFAULT FALSE,
          is_video BOOLEAN DEFAULT FALSE,
          has_emoji BOOLEAN DEFAULT FALSE,
          has_masked_words BOOLEAN DEFAULT FALSE,
          is_pinned BOOLEAN DEFAULT FALSE,
          is_favorite BOOLEAN DEFAULT FALSE,
          links TEXT,
          detected_language TEXT,
          pinned_order_number INTEGER DEFAULT 0,
          created_at BIGINT NOT NULL DEFAULT 0,
          updated_at BIGINT NOT NULL DEFAULT 0,
          created_date TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
          updated_date TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
          history_options TEXT,
          copied_from_app TEXT
      );

      CREATE INDEX IF NOT EXISTS idx_clipboard_history_updated
      ON clipboard_history(updated_at DESC, created_at DESC, history_id DESC);

      CREATE INDEX IF NOT EXISTS idx_clipboard_history_value_hash
      ON clipboard_history(value_hash);

      CREATE INDEX IF NOT EXISTS idx_clipboard_history_image_hash
      ON clipboard_history(image_hash);
      ",
        )?;

        Ok(())
    }

    fn import_legacy_state_if_needed(&self, connection: &Connection) -> Result<()> {
        let Some(legacy_paths) = LegacyPaths::discover(&self.paths.app_support_dir) else {
            return Ok(());
        };

        if !legacy_paths.db_path.exists() || legacy_paths.import_marker_path.exists() {
            return Ok(());
        }

        let legacy_history_count = count_history_rows_at_path(&legacy_paths.db_path)?;
        if legacy_history_count == 0 {
            return Ok(());
        }

        copy_directory_contents(
            &legacy_paths.clipboard_images_dir,
            &self.paths.clipboard_images_dir,
        )?;
        import_legacy_settings_if_current_empty(connection, &legacy_paths.db_path)?;
        import_legacy_history(connection, &legacy_paths.db_path)?;
        fs::write(
            &legacy_paths.import_marker_path,
            format!(
                "Imported into {} from {}\n",
                self.paths.app_support_dir.display(),
                legacy_paths.app_support_dir.display()
            ),
        )?;

        Ok(())
    }
}

#[derive(Debug, Clone)]
struct LegacyPaths {
    app_support_dir: PathBuf,
    db_path: PathBuf,
    clipboard_images_dir: PathBuf,
    import_marker_path: PathBuf,
}

impl LegacyPaths {
    fn discover(current_app_support_dir: &Path) -> Option<Self> {
        if let Ok(app_support_dir) = env::var("PASTELITE_LEGACY_APP_SUPPORT_DIR") {
            let app_support_dir = PathBuf::from(app_support_dir.trim());
            if !app_support_dir.as_os_str().is_empty() {
                return Self::discover_in_dir(app_support_dir);
            }
        }

        #[cfg(target_os = "macos")]
        {
            let home = dirs::home_dir()?;
            return find_import_source_in_root(
                &home.join("Library").join("Application Support"),
                current_app_support_dir,
            );
        }

        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn discover_in_dir(app_support_dir: PathBuf) -> Option<Self> {
        let db_path = find_compatible_database_file(&app_support_dir)?;
        Some(Self::from_database_path(app_support_dir, db_path))
    }

    fn from_database_path(app_support_dir: PathBuf, db_path: PathBuf) -> Self {
        Self {
            db_path,
            clipboard_images_dir: app_support_dir.join("clipboard-images"),
            import_marker_path: app_support_dir.join(IMPORT_MARKER_FILENAME),
            app_support_dir,
        }
    }
}

fn find_import_source_in_root(
    root_dir: &Path,
    current_app_support_dir: &Path,
) -> Option<LegacyPaths> {
    let mut candidates = Vec::new();

    for entry in fs::read_dir(root_dir).ok()? {
        let entry = entry.ok()?;
        let file_type = entry.file_type().ok()?;
        if !file_type.is_dir() {
            continue;
        }

        let app_support_dir = entry.path();
        if app_support_dir == current_app_support_dir {
            continue;
        }

        if let Some(paths) = LegacyPaths::discover_in_dir(app_support_dir) {
            candidates.push(paths);
        }
    }

    candidates.sort_by_key(|paths| Reverse(modified_timestamp(&paths.db_path)));
    candidates.into_iter().next()
}

fn find_compatible_database_file(app_support_dir: &Path) -> Option<PathBuf> {
    let mut db_files = Vec::new();

    for entry in fs::read_dir(app_support_dir).ok()? {
        let entry = entry.ok()?;
        let file_type = entry.file_type().ok()?;
        if !file_type.is_file() {
            continue;
        }

        let db_path = entry.path();
        if !looks_like_database_file(&db_path) {
            continue;
        }

        if is_compatible_history_database(&db_path) {
            db_files.push(db_path);
        }
    }

    db_files.sort_by_key(|path| Reverse(modified_timestamp(path)));
    db_files.into_iter().next()
}

fn looks_like_database_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("db" | "data" | "sqlite" | "sqlite3")
    )
}

fn is_compatible_history_database(db_path: &Path) -> bool {
    let Ok(connection) = Connection::open(db_path) else {
        return false;
    };

    connection
        .query_row(
            "
            SELECT COUNT(*)
            FROM sqlite_master
            WHERE type = 'table'
              AND name IN ('settings', 'clipboard_history')
            ",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map(|count| count == 2)
        .unwrap_or(false)
}

fn modified_timestamp(path: &Path) -> u128 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis())
        .unwrap_or_default()
}

fn count_history_rows_at_path(db_path: &Path) -> Result<i64> {
    let connection = Connection::open(db_path)?;
    connection
        .query_row("SELECT COUNT(*) FROM clipboard_history", [], |row| {
            row.get(0)
        })
        .map_err(Into::into)
}

fn current_settings_count(connection: &Connection) -> Result<i64> {
    connection
        .query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))
        .map_err(Into::into)
}

fn import_legacy_settings_if_current_empty(
    connection: &Connection,
    legacy_db_path: &Path,
) -> Result<()> {
    if current_settings_count(connection)? > 0 {
        return Ok(());
    }

    let legacy_db_path = legacy_db_path.to_string_lossy();
    connection.execute("ATTACH DATABASE ?1 AS legacy", [&*legacy_db_path])?;
    let result = connection.execute_batch(
        "
        INSERT OR IGNORE INTO settings (name, value_text, value_bool, value_int)
        SELECT name, value_text, value_bool, value_int
        FROM legacy.settings;
        ",
    );
    let detach_result = connection.execute_batch("DETACH DATABASE legacy;");

    result?;
    detach_result?;
    Ok(())
}

fn import_legacy_history(connection: &Connection, legacy_db_path: &Path) -> Result<()> {
    const CLIPBOARD_HISTORY_COLUMNS: &str = "
        history_id,
        title,
        value,
        value_preview,
        value_more_preview_lines,
        value_more_preview_chars,
        value_hash,
        is_image,
        image_path_full_res,
        image_data_low_res,
        image_preview_height,
        image_height,
        image_width,
        image_data_url,
        image_hash,
        is_image_data,
        is_masked,
        is_text,
        is_code,
        is_link,
        is_video,
        has_emoji,
        has_masked_words,
        is_pinned,
        is_favorite,
        links,
        detected_language,
        pinned_order_number,
        created_at,
        updated_at,
        created_date,
        updated_date,
        history_options,
        copied_from_app
    ";

    let legacy_db_path = legacy_db_path.to_string_lossy();
    connection.execute("ATTACH DATABASE ?1 AS legacy", [&*legacy_db_path])?;
    let result = connection.execute_batch(&format!(
        "
        INSERT OR IGNORE INTO clipboard_history ({columns})
        SELECT {columns}
        FROM legacy.clipboard_history;
        ",
        columns = CLIPBOARD_HISTORY_COLUMNS
    ));
    let detach_result = connection.execute_batch("DETACH DATABASE legacy;");

    result?;
    detach_result?;
    Ok(())
}

fn copy_directory_contents(source_dir: &Path, target_dir: &Path) -> Result<()> {
    if !source_dir.exists() {
        return Ok(());
    }

    for entry in fs::read_dir(source_dir)? {
        let entry = entry?;
        let source_path = entry.path();
        let target_path = target_dir.join(entry.file_name());
        let file_type = entry.file_type()?;

        if file_type.is_dir() {
            fs::create_dir_all(&target_path)?;
            copy_directory_contents(&source_path, &target_path)?;
        } else if file_type.is_file() {
            if !target_path.exists() {
                if let Some(parent) = target_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&source_path, &target_path)?;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Mutex, OnceLock};
    use std::time::{SystemTime, UNIX_EPOCH};

    use rusqlite::{params, Connection};

    use super::{Database, LegacyPaths};
    use crate::paths::{AppPaths, BASE_FOLDER_PLACEHOLDER};

    fn legacy_env_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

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
    fn imports_legacy_history_and_images_into_new_location() {
        let _guard = legacy_env_lock().lock().expect("failed to lock env");
        let root_dir = make_temp_dir("legacy-import");
        let legacy_dir = root_dir.join("legacy");
        let current_dir = root_dir.join("current");

        std::env::remove_var("PASTELITE_LEGACY_APP_SUPPORT_DIR");

        let legacy_paths = AppPaths {
            app_support_dir: legacy_dir.clone(),
            db_path: legacy_dir.join("clipboard-history.data"),
            clipboard_images_dir: legacy_dir.join("clipboard-images"),
        };
        fs::create_dir_all(&legacy_paths.app_support_dir).expect("failed to create legacy dir");
        fs::create_dir_all(&legacy_paths.clipboard_images_dir)
            .expect("failed to create legacy images dir");
        let legacy_connection =
            Connection::open(&legacy_paths.db_path).expect("failed to connect legacy db");
        let legacy_db = Database {
            paths: legacy_paths.clone(),
        };
        legacy_db
            .bootstrap_minimal_schema(&legacy_connection)
            .expect("failed to bootstrap legacy db");
        let legacy_image_path = legacy_paths
            .clipboard_images_dir
            .join("abc")
            .join("test.png");
        fs::create_dir_all(legacy_image_path.parent().expect("missing image parent"))
            .expect("failed to create image parent");
        fs::write(&legacy_image_path, b"png").expect("failed to write legacy image");

        legacy_connection
            .execute(
                "
                INSERT INTO clipboard_history (
                    history_id, value_preview, is_image, image_path_full_res, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ",
                params![
                    "legacy-history-1",
                    "Image",
                    true,
                    format!("{BASE_FOLDER_PLACEHOLDER}/clipboard-images/abc/test.png"),
                    1_i64,
                    2_i64
                ],
            )
            .expect("failed to seed legacy history");
        legacy_connection
            .execute(
                "
                INSERT OR REPLACE INTO settings (name, value_text, value_bool, value_int)
                VALUES (?1, ?2, NULL, NULL)
                ",
                params!["hotKeysShowHideQuickPasteWindow", "Command+Shift+V"],
            )
            .expect("failed to seed legacy settings");

        std::env::set_var("PASTELITE_LEGACY_APP_SUPPORT_DIR", &legacy_dir);
        let current_db = Database::open(AppPaths::from_app_support_dir(current_dir.clone()))
            .expect("failed to open current db");
        let current_connection = current_db
            .connection()
            .expect("failed to connect current db");

        let current_history_count: i64 = current_connection
            .query_row("SELECT COUNT(*) FROM clipboard_history", [], |row| {
                row.get(0)
            })
            .expect("failed to count current history");
        let imported_hotkey: String = current_connection
            .query_row(
                "SELECT value_text FROM settings WHERE name = 'hotKeysShowHideQuickPasteWindow'",
                [],
                |row| row.get(0),
            )
            .expect("failed to read imported setting");

        assert_eq!(current_history_count, 1);
        assert_eq!(imported_hotkey, "Command+Shift+V");
        assert!(current_dir.join("clipboard-images/abc/test.png").exists());
        assert!(
            LegacyPaths::from_database_path(legacy_dir.clone(), legacy_paths.db_path.clone())
                .import_marker_path
                .exists()
        );

        std::env::remove_var("PASTELITE_LEGACY_APP_SUPPORT_DIR");
        fs::remove_dir_all(root_dir).expect("failed to remove temp dir");
    }
}
