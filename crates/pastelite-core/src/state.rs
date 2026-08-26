use serde::{Deserialize, Serialize};

use crate::{
    AutoStartController, HistoryEntryViewModel, HistoryQuery, HotkeySpec, PasteLiteCore, Result,
    SettingsSnapshot,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontmostAppSnapshot {
    pub app_name: Option<String>,
    pub bundle_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppState {
    pub settings: SettingsSnapshot,
    pub resolved_hotkey: HotkeySpec,
    pub history_query: HistoryQuery,
    pub history_items: Vec<HistoryEntryViewModel>,
    pub frontmost_app: Option<FrontmostAppSnapshot>,
}

impl AppState {
    pub fn load(core: &PasteLiteCore, history_query: HistoryQuery) -> Result<Self> {
        let settings = core.load_settings_snapshot()?;
        Self::from_core(core, settings, history_query)
    }

    pub fn load_with_autostart(
        core: &PasteLiteCore,
        history_query: HistoryQuery,
        autostart: &dyn AutoStartController,
    ) -> Result<Self> {
        let settings = core.load_settings_snapshot_with_autostart(autostart)?;
        Self::from_core(core, settings, history_query)
    }

    pub fn refresh_history(&mut self, core: &PasteLiteCore) -> Result<()> {
        self.history_items = core.query_history(self.history_query.clone())?;
        Ok(())
    }

    pub fn apply_settings(&mut self, settings: SettingsSnapshot) {
        self.resolved_hotkey = settings.quick_paste_hotkey.clone();
        self.settings = settings;
        self.history_query.limit = self.settings.history_max_items.max(1) as usize;
    }

    pub fn set_frontmost_app(&mut self, frontmost_app: Option<FrontmostAppSnapshot>) {
        self.frontmost_app = frontmost_app;
    }

    fn from_core(
        core: &PasteLiteCore,
        settings: SettingsSnapshot,
        mut history_query: HistoryQuery,
    ) -> Result<Self> {
        history_query.limit = settings.history_max_items.max(1) as usize;
        let resolved_hotkey = settings.quick_paste_hotkey.clone();
        let history_items = core.query_history(history_query.clone())?;

        Ok(Self {
            settings,
            resolved_hotkey,
            history_query,
            history_items,
            frontmost_app: None,
        })
    }
}
