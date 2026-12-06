//! forge debug's `[debug]` section of the settings file, with defaults in `defaults.toml`.

use std::ops::Deref;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const DEFAULTS: &str = include_str!("../defaults.toml");

pub const SECTIONS: &[&str] = &["debug"];

pub struct Settings {
    pub core: forge_core::settings::Settings,
    pub debug: Debug,
}

impl Deref for Settings {
    type Target = forge_core::settings::Settings;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Debug {
    pub wait_timeout_ms: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sections {
    pub debug: Debug,
}

impl Settings {
    pub fn from(core: forge_core::settings::Settings) -> Result<Settings> {
        let s: Sections = core.sections(SECTIONS)?;
        Ok(Settings {
            core,
            debug: s.debug,
        })
    }
}
