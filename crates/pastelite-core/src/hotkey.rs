use serde::{Deserialize, Serialize};

use crate::error::{PasteLiteCoreError, Result};

pub const DEFAULT_QUICK_PASTE_HOTKEY: &str = "Option+V";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
pub enum HotkeyModifier {
    Command,
    Option,
    Control,
    Shift,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySpec {
    pub modifiers: Vec<HotkeyModifier>,
    pub key: String,
}

impl HotkeySpec {
    pub fn parse(input: &str) -> Result<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(PasteLiteCoreError::InvalidHotkey(
                "shortcut string is empty".to_string(),
            ));
        }

        let mut modifiers = Vec::new();
        let mut key: Option<String> = None;

        for token in trimmed
            .split('+')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            if let Some(modifier) = parse_modifier(token) {
                if !modifiers.contains(&modifier) {
                    modifiers.push(modifier);
                }
                continue;
            }

            if key.is_some() {
                return Err(PasteLiteCoreError::InvalidHotkey(format!(
                    "multiple non-modifier segments found in `{trimmed}`"
                )));
            }

            key = Some(normalize_key(token)?);
        }

        let key = key.ok_or_else(|| {
            PasteLiteCoreError::InvalidHotkey(format!(
                "missing terminal key in shortcut `{trimmed}`"
            ))
        })?;

        modifiers.sort();

        Ok(Self { modifiers, key })
    }

    pub fn to_setting_value(&self) -> String {
        let mut parts: Vec<&str> = self
            .modifiers
            .iter()
            .map(|modifier| match modifier {
                HotkeyModifier::Command => "Command",
                HotkeyModifier::Option => "Option",
                HotkeyModifier::Control => "Ctrl",
                HotkeyModifier::Shift => "Shift",
            })
            .collect();
        parts.push(self.key.as_str());
        parts.join("+")
    }

    pub fn display_macos(&self) -> String {
        let mut output = String::new();
        for modifier in &self.modifiers {
            output.push_str(match modifier {
                HotkeyModifier::Command => "⌘",
                HotkeyModifier::Option => "⌥",
                HotkeyModifier::Control => "⌃",
                HotkeyModifier::Shift => "⇧",
            });
        }
        output.push_str(&self.key);
        output
    }
}

impl Default for HotkeySpec {
    fn default() -> Self {
        Self::parse(DEFAULT_QUICK_PASTE_HOTKEY).expect("default hotkey must be valid")
    }
}

fn parse_modifier(token: &str) -> Option<HotkeyModifier> {
    match token.to_ascii_lowercase().as_str() {
        "cmd" | "command" | "meta" | "super" | "⌘" | "cmdorctrl" => Some(HotkeyModifier::Command),
        "alt" | "option" | "opt" | "⌥" => Some(HotkeyModifier::Option),
        "ctrl" | "control" | "ctl" | "⌃" => Some(HotkeyModifier::Control),
        "shift" | "⇧" => Some(HotkeyModifier::Shift),
        _ => None,
    }
}

fn normalize_key(token: &str) -> Result<String> {
    if token.len() == 1 {
        return Ok(token.to_ascii_uppercase());
    }

    let lower = token.to_ascii_lowercase();
    let normalized = match lower.as_str() {
        "space" => "Space".to_string(),
        "tab" => "Tab".to_string(),
        "enter" | "return" => "Return".to_string(),
        "escape" | "esc" => "Escape".to_string(),
        _ if lower.starts_with('f') && lower[1..].chars().all(|ch| ch.is_ascii_digit()) => {
            lower.to_ascii_uppercase()
        }
        _ if token
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') =>
        {
            let mut chars = token.chars();
            let first = chars
                .next()
                .ok_or_else(|| PasteLiteCoreError::InvalidHotkey("missing key".to_string()))?;
            format!(
                "{}{}",
                first.to_ascii_uppercase(),
                chars.as_str().to_ascii_lowercase()
            )
        }
        _ => {
            return Err(PasteLiteCoreError::InvalidHotkey(format!(
                "unsupported key segment `{token}`"
            )))
        }
    };

    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::{HotkeyModifier, HotkeySpec};

    #[test]
    fn parses_canonical_option_hotkey() {
        let spec = HotkeySpec::parse("Option+V").unwrap();
        assert_eq!(spec.modifiers, vec![HotkeyModifier::Option]);
        assert_eq!(spec.key, "V");
        assert_eq!(spec.display_macos(), "⌥V");
        assert_eq!(spec.to_setting_value(), "Option+V");
    }

    #[test]
    fn parses_alt_alias() {
        let spec = HotkeySpec::parse("Alt+V").unwrap();
        assert_eq!(spec.modifiers, vec![HotkeyModifier::Option]);
        assert_eq!(spec.key, "V");
    }

    #[test]
    fn normalizes_multiple_modifiers() {
        let spec = HotkeySpec::parse("shift+cmd+p").unwrap();
        assert_eq!(
            spec.modifiers,
            vec![HotkeyModifier::Command, HotkeyModifier::Shift]
        );
        assert_eq!(spec.key, "P");
    }
}
