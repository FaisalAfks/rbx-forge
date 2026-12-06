//! forge assets as a forge tool: `forge assets list` and the `assets_list` MCP tool (read-only).

use anyhow::Result;
use clap::{FromArgMatches, Subcommand};
use forge_core::tool::{Kind, McpTool, Param, arg_flag, arg_text};
use forge_core::{Cx, Tool, block_on};

use crate::scan::{self, ListOptions};

pub static ASSETS: AssetsTool = AssetsTool;

pub struct AssetsTool;

#[derive(Subcommand)]
enum AssetsCommand {
    /// List every unique asset id referenced by the place (in Studio, or from synced files with --from-disk).
    List {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
        /// Scan synced trees on disk instead of connecting to Studio.
        #[arg(long)]
        from_disk: bool,
        /// Also scan .luau script sources for asset URIs (only with --from-disk).
        #[arg(long)]
        scripts: bool,
        /// Include built-in `rbxasset://` URIs alongside external `rbxassetid://` ids.
        #[arg(long)]
        builtin: bool,
        /// Print structured JSON.
        #[arg(long)]
        json: bool,
    },
}

impl Tool for AssetsTool {
    fn name(&self) -> &'static str {
        "assets"
    }

    fn command(&self) -> clap::Command {
        let cmd = clap::Command::new("assets")
            .about("List every asset reference a place uses (read-only)")
            .subcommand_required(true)
            .arg_required_else_help(true);
        AssetsCommand::augment_subcommands(cmd)
    }

    fn run(&self, cx: &Cx, matches: &clap::ArgMatches) -> Result<()> {
        let cmd = AssetsCommand::from_arg_matches(matches)?;
        block_on(async {
            match cmd {
                AssetsCommand::List {
                    place,
                    from_disk,
                    scripts,
                    builtin,
                    json,
                } => {
                    scan::run_list(
                        cx,
                        &ListOptions {
                            place: place.as_deref(),
                            from_disk,
                            scripts,
                            builtin,
                            json,
                        },
                    )
                    .await
                }
            }
        })
    }

    fn mcp_tools(&self) -> Vec<McpTool> {
        vec![McpTool {
            name: "assets_list",
            description: "List every Roblox asset id referenced in the linked Studio place (or in synced files on disk \
                          when `from_disk` is true), grouped by asset id with inferred type and locations. Read-only.",
            params: vec![
                Param {
                    name: "place",
                    description: "Which place in forge.toml (required when the repo has several places).",
                    kind: Kind::Text,
                    required: false,
                },
                Param {
                    name: "from_disk",
                    description: "Scan synced files on disk without needing Studio.",
                    kind: Kind::Flag,
                    required: false,
                },
                Param {
                    name: "scripts",
                    description: "Also scan .luau scripts on disk (with `from_disk`).",
                    kind: Kind::Flag,
                    required: false,
                },
                Param {
                    name: "builtin",
                    description: "Include built-in rbxasset:// URIs.",
                    kind: Kind::Flag,
                    required: false,
                },
            ],
            commands: |args| {
                let mut cmd = vec!["assets".into(), "list".into(), "--json".into()];
                if let Some(p) = arg_text(args, "place") {
                    cmd.push("--place".into());
                    cmd.push(p);
                }
                for (param, flag) in [
                    ("from_disk", "--from-disk"),
                    ("scripts", "--scripts"),
                    ("builtin", "--builtin"),
                ] {
                    if arg_flag(args, param) {
                        cmd.push(flag.into());
                    }
                }
                vec![cmd]
            },
        }]
    }
}
