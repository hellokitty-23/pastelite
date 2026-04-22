use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::autostart::AutoStartController;
use crate::database::Database;
use crate::error::Result;
use crate::hotkey::{HotkeySpec, DEFAULT_QUICK_PASTE_HOTKEY};

pub const DEFAULT_HISTORY_MAX_ITEMS: i32 = 100;
pub const MIN_HISTORY_MAX_ITEMS: i32 = 1;
pub const MAX_HISTORY_MAX_ITEMS: i32 = 300;

const HOTKEY_NAME: &str = "hotKeysShowHideQuickPasteWindow";
const HISTORY_MAX_ITEMS_NAME: &str = "historyMaxItems";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsSnapshot {
    pub quick_paste_hotkey: HotkeySpec,
    pub quick_paste_hotkey_raw: String,
    pub history_max_items: i32,
    pub launch_at_login: bool,
    pub quick_paste_auto_close: bool,
    pub quick_paste_copy_only: bool,
    pub single_click_paste: bool,
    pub hide_dock_icon: bool,
    pub history_enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsUpdate {
    pub quick_paste_hotkey: Option<HotkeySpec>,
    pub history_max_items: Option<i32>,
    pub launch_at_login: Option<bool>,
}

impl Default for SettingsSnapshot {
    fn default() -> Self {
        let hotkey = HotkeySpec::default();
        Self {
            quick_paste_hotkey_raw: hotkey.to_setting_value(),
            quick_paste_hotkey: hotkey,
            history_max_items: DEFAULT_HISTORY_MAX_ITEMS,
            launch_at_login: false,
            quick_paste_auto_close: true,
            quick_paste_copy_only: false,
            single_click_paste: true,
            hide_dock_icon: true,
            history_enabled: true,
        }
    }
}

pub(crate) fn load_settings_snapshot(
    db: &Database,
    autostart: Option<&dyn AutoStartController>,
) -> Result<SettingsSnapshot> {
    let connection = db.connection()?;

    let raw_hotkey = get_setting_text(&connection, HOTKEY_NAME)?
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_QUICK_PASTE_HOTKEY.to_string());
    let hotkey = HotkeySpec::parse(&raw_hotkey).unwrap_or_default();

    let history_max_items =
        clamp_history_max_items(get_setting_int(&connection, HISTORY_MAX_ITEMS_NAME)?);
    let launch_at_login = match autostart {
        Some(controller) => controller.is_enabled()?,
        None => false,
    };

    Ok(SettingsSnapshot {
        quick_paste_hotkey: hotkey,
        quick_paste_hotkey_raw: raw_hotkey,
        history_max_items,
        launch_at_login,
        ..SettingsSnapshot::default()
    })
}

pub(crate) fn apply_settings_update(
    db: &Database,
    update: SettingsUpdate,
    autostart: Option<&dyn AutoStartController>,
) -> Result<SettingsSnapshot> {
    let connection = db.connection()?;
    let transaction = connection.unchecked_transaction()?;

    if let Some(spec) = update.quick_paste_hotkey {
        upsert_setting_text(&transaction, HOTKEY_NAME, Some(spec.to_setting_value()))?;
    }

    if let Some(max_items) = update.history_max_items {
        upsert_setting_int(
            &transaction,
            HISTORY_MAX_ITEMS_NAME,
            Some(clamp_history_max_items(Some(max_items))),
        )?;
    }

    transaction.commit()?;

    if let (Some(enabled), Some(controller)) = (update.launch_at_login, autostart) {
        controller.set_enabled(enabled)?;
    }

    load_settings_snapshot(db, autostart)
}

pub fn clamp_history_max_items(max_items_value: Option<i32>) -> i32 {
    max_items_value
        .unwrap_or(DEFAULT_HISTORY_MAX_ITEMS)
        .clamp(MIN_HISTORY_MAX_ITEMS, MAX_HISTORY_MAX_ITEMS)
}

pub(crate) fn current_history_max_items(db: &Database) -> Result<i32> {
    let connection = db.connection()?;
    Ok(clamp_history_max_items(get_setting_int(
        &connection,
        HISTORY_MAX_ITEMS_NAME,
    )?))
}

fn get_setting_text(connection: &rusqlite::Connection, key: &str) -> Result<Option<String>> {
    connection
        .query_row(
            "SELECT value_text FROM settings WHERE name = ?1",
            params![key],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map(|value| value.flatten())
        .map_err(Into::into)
}

fn get_setting_int(connection: &rusqlite::Connection, key: &str) -> Result<Option<i32>> {
    connection
        .query_row(
            "SELECT value_int FROM settings WHERE name = ?1",
            params![key],
            |row| row.get::<_, Option<i32>>(0),
        )
        .optional()
        .map(|value| value.flatten())
        .map_err(Into::into)
}

fn upsert_setting_text(
    connection: &rusqlite::Connection,
    key: &str,
    value: Option<String>,
) -> Result<()> {
    connection.execute(
        "
    INSERT INTO settings (name, value_text, value_bool, value_int)
    VALUES (?1, ?2, NULL, NULL)
    ON CONFLICT(name) DO UPDATE SET
      value_text = excluded.value_text,
      value_bool = excluded.value_bool,
      value_int = excluded.value_int
    ",
        params![key, value],
    )?;
    Ok(())
}

fn upsert_setting_int(
    connection: &rusqlite::Connection,
    key: &str,
    value: Option<i32>,
) -> Result<()> {
    connection.execute(
        "
    INSERT INTO settings (name, value_text, value_bool, value_int)
    VALUES (?1, NULL, NULL, ?2)
    ON CONFLICT(name) DO UPDATE SET
      value_text = excluded.value_text,
      value_bool = excluded.value_bool,
      value_int = excluded.value_int
    ",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        clamp_history_max_items, DEFAULT_HISTORY_MAX_ITEMS, MAX_HISTORY_MAX_ITEMS,
        MIN_HISTORY_MAX_ITEMS,
    };

    #[test]
    fn clamps_history_max_items_to_supported_range() {
        assert_eq!(clamp_history_max_items(None), DEFAULT_HISTORY_MAX_ITEMS);
        assert_eq!(clamp_history_max_items(Some(0)), MIN_HISTORY_MAX_ITEMS);
        assert_eq!(clamp_history_max_items(Some(999)), MAX_HISTORY_MAX_ITEMS);
    }
}
