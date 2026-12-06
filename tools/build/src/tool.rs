//! forge build as a forge tool: its CLI commands (`forge build`, `forge build api`) and its MCP tool.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args, FromArgMatches, Subcommand};
use forge_core::tool::{Kind, McpTool, Param, arg_text};
use forge_core::{Cx, Tool, block_on, client, say};
use serde_json::json;

use crate::dom::{BuildOptions, OutputFormat, build_bytes};
use crate::reflection::DEFAULT_API_FILE;

pub static BUILD: BuildTool = BuildTool;

pub struct BuildTool;

#[derive(Args)]
struct BuildArgs {
    #[command(subcommand)]
    subcommand: Option<BuildSubcommand>,
    /// File to write (.rbxl, .rbxlx, .rbxm, or .rbxmx). Defaults to game.rbxl (or <place>.rbxl).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Which place in forge.toml to build (required when the repo has several places).
    #[arg(long)]
    place: Option<String>,
    /// Build only this synced tree (by Studio path or folder name; required for .rbxm/.rbxmx when several trees exist).
    #[arg(long)]
    tree: Option<String>,
    /// Reflection snapshot exported by `forge build api` (defaults to .forge-api.json when present).
    #[arg(long)]
    api: Option<PathBuf>,
}

#[derive(Subcommand)]
enum BuildSubcommand {
    /// Read ReflectionService classes and enums from the linked Studio into an API snapshot for offline builds.
    Api {
        /// Which place in forge.toml (for multi-place repos; leave out to pick any linked Studio for the repo).
        #[arg(long)]
        place: Option<String>,
        /// File to write. Defaults to .forge-api.json in the game's root.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

impl Tool for BuildTool {
    fn name(&self) -> &'static str {
        "build"
    }

    fn command(&self) -> clap::Command {
        let cmd = clap::Command::new("build")
            .about("Build a .rbxl/.rbxm place or model file from disk without Studio");
        BuildArgs::augment_args(cmd)
    }

    fn run(&self, cx: &Cx, matches: &clap::ArgMatches) -> Result<()> {
        let args = BuildArgs::from_arg_matches(matches)?;
        if let Some(BuildSubcommand::Api { place, out }) = args.subcommand {
            return block_on(export_api(cx, place.as_deref(), out.as_deref()));
        }

        let game = cx.game("forge build")?;
        let out_path = match args.out {
            Some(p) => p,
            None => default_out(&game, args.place.as_deref())?,
        };
        let format = OutputFormat::from_path(&out_path)?;
        let (bytes, built) = build_bytes(
            &game,
            &BuildOptions {
                place: args.place.as_deref(),
                tree: args.tree.as_deref(),
                api: args.api.as_deref(),
                format,
            },
        )?;
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("can't create {}", parent.display()))?;
        }
        std::fs::write(&out_path, &bytes)
            .with_context(|| format!("can't write {}", out_path.display()))?;
        say!(
            "wrote {} ({} trees, {} instances, {} bytes)",
            out_path.display(),
            built.tree_count,
            built.instance_count,
            bytes.len()
        );
        Ok(())
    }

    fn mcp_tools(&self) -> Vec<McpTool> {
        vec![McpTool {
            name: "build",
            description: "Build a Roblox place (.rbxl/.rbxlx) or model (.rbxm/.rbxmx) file from the synced files on \
                          disk without needing Studio open.",
            params: vec![
                Param {
                    name: "out",
                    description: "Output file path (.rbxl, .rbxlx, .rbxm, or .rbxmx). Leave out for game.rbxl or \
                                  <place>.rbxl.",
                    kind: Kind::Text,
                    required: false,
                },
                Param {
                    name: "place",
                    description: "Which place in forge.toml to build (required when the repo has several places).",
                    kind: Kind::Text,
                    required: false,
                },
                Param {
                    name: "tree",
                    description: "Build only one tree (by Studio path or folder name). Required for .rbxm/.rbxmx when \
                                  there are several trees.",
                    kind: Kind::Text,
                    required: false,
                },
                Param {
                    name: "api",
                    description: "Path to a reflection API JSON snapshot exported by `forge build api`.",
                    kind: Kind::Text,
                    required: false,
                },
            ],
            commands: |args| {
                let mut cmd = vec!["build".to_string()];
                for key in ["out", "place", "tree", "api"] {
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

fn default_out(game: &forge_core::game::Game, place: Option<&str>) -> Result<PathBuf> {
    let (place_name, _) = forge_core::game::resolve_place(&game.places, place)?;
    let name = if game.multi_place {
        format!("{place_name}.rbxl")
    } else {
        "game.rbxl".to_string()
    };
    Ok(game.root.join(name))
}

async fn export_api(cx: &Cx, place: Option<&str>, out: Option<&std::path::Path>) -> Result<()> {
    let game = cx.game("forge build api")?;
    let (_, place_id) = forge_core::game::resolve_place(&game.places, place)?;
    let settings = cx.settings()?;
    let mut link = client::connect(&settings, cx.settings_file(), cx.this_repo()?, true)
        .await?
        .expect("connect starts the server when asked to");
    let reply = match link
        .request(&forge_core::protocol::Message::ToStudio {
            place: place_id,
            request: json!({
                "tool": "build",
                "action": "api",
            }),
            timeout_ms: None,
        })
        .await?
    {
        forge_core::protocol::Message::FromStudio { reply } => reply,
        forge_core::protocol::Message::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply from Studio: {other:?}"),
    };
    let dest = match out {
        Some(p) => p.to_path_buf(),
        None => game.root.join(DEFAULT_API_FILE),
    };
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("can't create {}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&reply)?;
    std::fs::write(&dest, text).with_context(|| format!("can't write {}", dest.display()))?;
    let classes = reply["classes"].as_object().map_or(0, |m| m.len());
    let enums = reply["enums"].as_object().map_or(0, |m| m.len());
    say!(
        "wrote {} ({classes} classes, {enums} enums)",
        dest.display()
    );
    Ok(())
}
