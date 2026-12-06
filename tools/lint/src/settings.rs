//! forge lint's `[lint]` section of the settings file, with defaults in `defaults.toml`.

use std::ops::Deref;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const DEFAULTS: &str = include_str!("../defaults.toml");

pub const SECTIONS: &[&str] = &["lint"];

pub struct Settings {
    pub core: forge_core::settings::Settings,
    pub lint: Lint,
}

impl Deref for Settings {
    type Target = forge_core::settings::Settings;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lint {
    pub luau_lsp: String,
    pub selene: String,
    pub definitions: String,
    pub push_to_studio: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sections {
    pub lint: Lint,
}

impl Settings {
    pub fn from(core: forge_core::settings::Settings) -> Result<Settings> {
        let s: Sections = core.sections(SECTIONS)?;
        Ok(Settings { core, lint: s.lint })
    }
}
