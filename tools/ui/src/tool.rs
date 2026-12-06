//! forge ui as a forge tool: its CLI command (`forge ui shot`), its settings, and its MCP tool.

use std::path::PathBuf;

use anyhow::Result;
use clap::{FromArgMatches, Subcommand};
use forge_core::tool::{Kind, McpTool, Param, arg_text};
use forge_core::{Cx, Tool, block_on};

use crate::settings::{self, Settings};
use crate::shot;

pub static UI: UiTool = UiTool;

pub struct UiTool;

#[derive(Subcommand)]
enum UiCommand {
    /// Capture a ScreenGui or GuiObject from the linked Studio as a cropped PNG at the chosen screen size.
    Shot {
        /// Studio path of the UI to capture (e.g. StarterGui.Hud or ServerStorage.LegacyHud).
        path: String,
        /// Target size: a preset from settings (phone, tablet, desktop) or WxH (e.g. 1280x720).
        #[arg(long)]
        size: Option<String>,
        /// Stage backdrop colour in hex (#RRGGBB). Defaults to [ui].backdrop.
        #[arg(long)]
        backdrop: Option<String>,
        /// Where to write the PNG. Defaults to .forge/shots/<path>-<size>.png.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
    },
}

impl Tool for UiTool {
    fn name(&self) -> &'static str {
        "ui"
    }

    fn command(&self) -> clap::Command {
        let cmd = clap::Command::new("ui")
            .about("Capture Studio UI screens at phone, tablet, or desktop sizes")
            .subcommand_required(true)
            .arg_required_else_help(true);
        UiCommand::augment_subcommands(cmd)
    }

    fn run(&self, cx: &Cx, matches: &clap::ArgMatches) -> Result<()> {
        let command = UiCommand::from_arg_matches(matches)?;
        let s = Settings::from(cx.settings()?)?;
        block_on(async {
            match command {
                UiCommand::Shot {
                    path,
                    size,
                    backdrop,
                    out,
                    place,
                } => {
                    shot::run_shot(
                        cx,
                        &s,
                        &path,
                        size.as_deref(),
                        backdrop.as_deref(),
                        out.as_deref(),
                        place.as_deref(),
                    )
                    .await
                }
            }
        })
    }

    fn settings_defaults(&self) -> &'static str {
        settings::DEFAULTS
    }

    fn settings_toml(&self, s: &forge_core::settings::Settings) -> Result<String> {
        let sections: settings::Sections = s.sections(settings::SECTIONS)?;
        Ok(toml::to_string(&sections)?)
    }

    fn mcp_tools(&self) -> Vec<McpTool> {
        vec![McpTool {
            name: "ui_shot",
            description: "Capture a ScreenGui or GuiObject from the linked Studio in edit mode as a cropped PNG at a \
                          chosen screen size (phone, tablet, desktop, or WxH), leaving the place and its undo history \
                          unchanged. Prints the PNG file path.",
            params: vec![
                Param {
                    name: "path",
                    description: "Studio path of the UI (for example StarterGui.Hud).",
                    kind: Kind::Text,
                    required: true,
                },
                Param {
                    name: "size",
                    description: "Screen size preset (phone, tablet, desktop) or WxH. Defaults to desktop.",
                    kind: Kind::Text,
                    required: false,
                },
                Param {
                    name: "backdrop",
                    description: "Hex colour behind the screen (#RRGGBB).",
                    kind: Kind::Text,
                    required: false,
                },
                Param {
                    name: "out",
                    description: "Output PNG path. Defaults to .forge/shots/<path>-<size>.png.",
                    kind: Kind::Text,
                    required: false,
                },
                Param {
                    name: "place",
                    description: "Which place in forge.toml (required when the repo has several places).",
                    kind: Kind::Text,
                    required: false,
                },
            ],
            commands: |args| {
                let path = arg_text(args, "path").unwrap_or_default();
                let mut cmd = vec!["ui".to_string(), "shot".to_string(), path];
                for key in ["size", "backdrop", "out", "place"] {
                    if let Some(val) = arg_text(args, key) {
                        cmd.push(format!("--{key}"));
                        cmd.push(val);
                    }
                }
                vec![cmd]
            },
        }]
    }
}
