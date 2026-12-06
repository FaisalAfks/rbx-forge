//! forge ui's `[ui]` section of the settings file, with defaults in `defaults.toml`.

use std::collections::BTreeMap;
use std::ops::Deref;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const DEFAULTS: &str = include_str!("../defaults.toml");

pub const SECTIONS: &[&str] = &["ui"];

pub struct Settings {
    pub core: forge_core::settings::Settings,
    pub ui: Ui,
}

impl Deref for Settings {
    type Target = forge_core::settings::Settings;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ui {
    pub backdrop: String,
    pub capture_timeout_ms: u64,
    pub sizes: BTreeMap<String, [u32; 2]>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sections {
    pub ui: Ui,
}

impl Settings {
    pub fn from(core: forge_core::settings::Settings) -> Result<Settings> {
        let s: Sections = core.sections(SECTIONS)?;
        Ok(Settings { core, ui: s.ui })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UI;

    #[test]
    fn loads_default_ui_presets_and_allows_custom_override() {
        let dir = std::env::temp_dir().join(format!("forge ui settings {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.toml");
        std::fs::write(
            &file,
            "[ui]\nbackdrop = \"#101216\"\n[ui.sizes]\nwide = [2560, 1440]\n",
        )
        .unwrap();

        let core = forge_core::settings::load(Some(&file), &[&UI]).unwrap();
        let s = Settings::from(core).unwrap();
        assert_eq!(s.ui.backdrop, "#101216");
        assert_eq!(s.ui.sizes.get("phone"), Some(&[844, 390]));
        assert_eq!(s.ui.sizes.get("wide"), Some(&[2560, 1440]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
