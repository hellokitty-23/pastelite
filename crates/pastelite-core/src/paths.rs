use std::env;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{PasteLiteCoreError, Result};

pub const APP_BUNDLE_ID: &str = "app.pastelite";
pub const DB_FILENAME: &str = "pastelite.db";
pub const BASE_FOLDER_PLACEHOLDER: &str = "{{base_folder}}";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPaths {
    pub app_support_dir: PathBuf,
    pub db_path: PathBuf,
    pub clipboard_images_dir: PathBuf,
}

impl AppPaths {
    pub fn discover() -> Result<Self> {
        if let Ok(explicit_db_path) = env::var("PASTELITE_DB_PATH") {
            let db_path = PathBuf::from(explicit_db_path);
            let app_support_dir = db_path
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| PasteLiteCoreError::HomeDirectoryUnavailable)?;
            return Ok(Self::from_app_support_dir_with_db(app_support_dir, db_path));
        }

        if let Ok(app_support_dir) = env::var("PASTELITE_APP_SUPPORT_DIR") {
            let app_support_dir = PathBuf::from(app_support_dir);
            return Ok(Self::from_app_support_dir(app_support_dir));
        }

        let home = dirs::home_dir().ok_or(PasteLiteCoreError::HomeDirectoryUnavailable)?;

        #[cfg(target_os = "macos")]
        let app_support_dir = home
            .join("Library")
            .join("Application Support")
            .join(APP_BUNDLE_ID);

        #[cfg(not(target_os = "macos"))]
        let app_support_dir = dirs::data_local_dir()
            .unwrap_or_else(|| home.join(".local").join("share"))
            .join(APP_BUNDLE_ID);

        Ok(Self::from_app_support_dir(app_support_dir))
    }

    pub fn from_app_support_dir(app_support_dir: PathBuf) -> Self {
        let db_path = app_support_dir.join(DB_FILENAME);
        Self::from_app_support_dir_with_db(app_support_dir, db_path)
    }

    pub fn resolve_image_path(&self, stored_path: &str) -> PathBuf {
        if stored_path.starts_with(BASE_FOLDER_PLACEHOLDER) {
            let suffix = stored_path
                .trim_start_matches(BASE_FOLDER_PLACEHOLDER)
                .trim_start_matches('/')
                .trim_start_matches('\\');
            self.app_support_dir.join(suffix)
        } else {
            PathBuf::from(stored_path)
        }
    }

    pub fn relativize_image_path<P: AsRef<Path>>(&self, path: P) -> String {
        let path = path.as_ref();
        if let Ok(relative) = path.strip_prefix(&self.app_support_dir) {
            format!("{BASE_FOLDER_PLACEHOLDER}/{}", relative.to_string_lossy())
        } else {
            path.to_string_lossy().into_owned()
        }
    }

    fn from_app_support_dir_with_db(app_support_dir: PathBuf, db_path: PathBuf) -> Self {
        Self {
            clipboard_images_dir: app_support_dir.join("clipboard-images"),
            app_support_dir,
            db_path,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{AppPaths, BASE_FOLDER_PLACEHOLDER};

    #[test]
    fn resolves_placeholder_path() {
        let paths = AppPaths::from_app_support_dir(PathBuf::from("/tmp/pastelite"));
        let resolved = paths.resolve_image_path("{{base_folder}}/clipboard-images/abc/test.png");
        assert_eq!(
            resolved,
            PathBuf::from("/tmp/pastelite/clipboard-images/abc/test.png")
        );
        assert_eq!(
            paths.relativize_image_path("/tmp/pastelite/clipboard-images/abc/test.png"),
            format!("{BASE_FOLDER_PLACEHOLDER}/clipboard-images/abc/test.png")
        );
    }
}
