mod autostart;
mod clipboard;
mod database;
mod error;
mod history;
mod hotkey;
mod paths;
mod settings;
mod state;

#[cfg(target_os = "macos")]
pub use autostart::LaunchAgentAutoStart;
pub use autostart::{AutoStartController, NoopAutoStartController};
#[cfg(target_os = "macos")]
pub use clipboard::MacPasteActionDispatcher;
pub use clipboard::{
    ClipboardPayloadKind, ClipboardReadImage, ClipboardService, ClipboardWriteResult,
    NoopPasteActionDispatcher, PasteActionDispatcher,
};
pub use error::{PasteLiteCoreError, Result};
pub use history::{
    ClearHistoryReport, HistoryCaptureResult, HistoryEntryViewModel, HistoryImageInfo,
    HistoryItemKind, HistoryQuery, TrimHistoryReport,
};
pub use hotkey::{HotkeyModifier, HotkeySpec, DEFAULT_QUICK_PASTE_HOTKEY};
pub use paths::{AppPaths, APP_BUNDLE_ID, BASE_FOLDER_PLACEHOLDER, DB_FILENAME};
pub use settings::{
    clamp_history_max_items, SettingsSnapshot, SettingsUpdate, DEFAULT_HISTORY_MAX_ITEMS,
    MAX_HISTORY_MAX_ITEMS, MIN_HISTORY_MAX_ITEMS,
};
pub use state::{AppState, FrontmostAppSnapshot};

use database::Database;

#[derive(Debug, Clone)]
pub struct PasteLiteCore {
    db: Database,
}

impl PasteLiteCore {
    pub fn open_default() -> Result<Self> {
        let paths = AppPaths::discover()?;
        Self::open_with_paths(paths)
    }

    pub fn open_with_paths(paths: AppPaths) -> Result<Self> {
        Ok(Self {
            db: Database::open(paths)?,
        })
    }

    pub fn paths(&self) -> &AppPaths {
        self.db.paths()
    }

    pub fn load_settings_snapshot(&self) -> Result<SettingsSnapshot> {
        settings::load_settings_snapshot(&self.db, None)
    }

    pub fn load_settings_snapshot_with_autostart(
        &self,
        autostart: &dyn AutoStartController,
    ) -> Result<SettingsSnapshot> {
        settings::load_settings_snapshot(&self.db, Some(autostart))
    }

    pub fn update_settings(&self, update: SettingsUpdate) -> Result<SettingsSnapshot> {
        settings::apply_settings_update(&self.db, update, None)
    }

    pub fn update_settings_with_autostart(
        &self,
        update: SettingsUpdate,
        autostart: &dyn AutoStartController,
    ) -> Result<SettingsSnapshot> {
        settings::apply_settings_update(&self.db, update, Some(autostart))
    }

    pub fn query_history(&self, query: HistoryQuery) -> Result<Vec<HistoryEntryViewModel>> {
        history::query_history(&self.db, query)
    }

    pub fn get_history_entry(&self, history_id: &str) -> Result<Option<HistoryEntryViewModel>> {
        history::get_history_entry_by_id(&self.db, history_id)
    }

    pub fn load_history_preview_png(&self, history_id: &str) -> Result<Option<Vec<u8>>> {
        history::load_history_preview_png(&self.db, history_id)
    }

    pub fn trim_history(&self, max_items: Option<i32>) -> Result<TrimHistoryReport> {
        history::trim_history(&self.db, max_items)
    }

    pub fn clear_history(&self) -> Result<ClearHistoryReport> {
        history::clear_history(&self.db)
    }

    pub fn load_app_state(&self, history_query: HistoryQuery) -> Result<AppState> {
        AppState::load(self, history_query)
    }

    pub fn load_app_state_with_autostart(
        &self,
        history_query: HistoryQuery,
        autostart: &dyn AutoStartController,
    ) -> Result<AppState> {
        AppState::load_with_autostart(self, history_query, autostart)
    }

    pub fn autostart_enabled(&self, autostart: &dyn AutoStartController) -> Result<bool> {
        autostart.is_enabled()
    }

    pub fn set_autostart(
        &self,
        autostart: &dyn AutoStartController,
        enabled: bool,
    ) -> Result<bool> {
        autostart.set_enabled(enabled)?;
        autostart.is_enabled()
    }

    pub fn clipboard_service(&self) -> ClipboardService {
        ClipboardService::new()
    }

    pub fn write_text_to_clipboard(&self, text: impl AsRef<str>) -> Result<ClipboardWriteResult> {
        self.clipboard_service().write_text(text)
    }

    pub fn write_png_to_clipboard(&self, png_bytes: &[u8]) -> Result<ClipboardWriteResult> {
        self.clipboard_service().write_png_bytes(png_bytes)
    }

    pub fn write_image_file_to_clipboard(
        &self,
        path: impl Into<std::path::PathBuf>,
    ) -> Result<ClipboardWriteResult> {
        self.clipboard_service().write_image_file(path)
    }

    pub fn paste_text(
        &self,
        dispatcher: &dyn PasteActionDispatcher,
        text: impl AsRef<str>,
    ) -> Result<ClipboardWriteResult> {
        self.clipboard_service().paste_text(dispatcher, text)
    }

    pub fn paste_png(
        &self,
        dispatcher: &dyn PasteActionDispatcher,
        png_bytes: &[u8],
    ) -> Result<ClipboardWriteResult> {
        self.clipboard_service()
            .paste_png_bytes(dispatcher, png_bytes)
    }

    pub fn paste_image_file(
        &self,
        dispatcher: &dyn PasteActionDispatcher,
        path: impl Into<std::path::PathBuf>,
    ) -> Result<ClipboardWriteResult> {
        self.clipboard_service().paste_image_file(dispatcher, path)
    }

    pub fn capture_current_clipboard(
        &self,
        copied_from_app: Option<String>,
    ) -> Result<HistoryCaptureResult> {
        let clipboard = self.clipboard_service();

        if let Some(text) = clipboard.read_text()? {
            return history::capture_text(&self.db, text, copied_from_app);
        }

        if let Some(image) = clipboard.read_png_image()? {
            return history::capture_image_png(&self.db, image.png_bytes, copied_from_app);
        }

        Ok(HistoryCaptureResult::Ignored)
    }
}
