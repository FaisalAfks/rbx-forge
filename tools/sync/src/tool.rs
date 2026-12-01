//! forge sync as a forge tool (decision 0019): its command, its settings and `forge.toml` key, and its MCP tools.

use std::path::PathBuf;

use anyhow::Result;
use clap::{FromArgMatches, Subcommand};
use forge_core::game::Game;
use forge_core::tool::{Kind, McpTool, Param, arg_flag, arg_text};
use forge_core::{Cx, Tool, block_on};

use crate::settings::{self, Settings};
use crate::{commands, trees, watch};

/// The sync tool, as the binary, `forge mcp` and the plugin list it.
pub static SYNC: SyncTool = SyncTool;

pub struct SyncTool;

#[derive(Subcommand)]
enum SyncCommand {
    /// Write each tree in forge.toml from the Studio that has the place open to its folder.
    Pull {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
        /// Pull into a folder forge didn't make, leave files forge doesn't write, and write over uncommitted changes.
        #[arg(long)]
        force: bool,
    },
    /// Say whether the game's Studio is linked, and list scripts with an uncommitted draft.
    Status {
        /// Which place in forge.toml (for multi-place repos; leave out for all).
        #[arg(long)]
        place: Option<String>,
    },
    /// List what differs between Studio and the files: instances added, removed and moved, changed values, and
    /// scripts with the lines changed.
    Diff {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
    },
    /// Build a copy of each tree in Studio from its files, read it back, and compare it with the original value by
    /// value. The copy is gone afterwards and nothing else changes.
    Check {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
        /// Only this tree: its Studio path (StarterGui.Hud) or its folder.
        tree: Option<String>,
    },
    /// Keep Studio and the files in step both ways until Ctrl+C. A value both sides changed differently is held as a
    /// clash until a side is picked.
    Watch {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
    },
    /// Settle a clash a running watch holds: keep Studio's value or the files'.
    Pick {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
        /// The clash's number, as `forge sync status` lists them.
        number: usize,
        /// studio or disk: the side whose value wins.
        side: String,
    },
    /// Write a sourcemap.json of the trees for luau-lsp and selene, from the files alone (no Studio needed).
    Sourcemap {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
        /// Where to write it. By default sourcemap.json in the game's folder.
        #[arg(long)]
        output: Option<PathBuf>,
        /// Include instances that aren't scripts and lead to none (Rojo's --include-non-scripts).
        #[arg(long)]
        non_scripts: bool,
    },
    /// Make Studio match the files. The plan shows in Studio, and nothing changes until Apply is clicked there.
    Push {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
        /// Push the trees from this folder (laid out like the game's, such as a backup) instead of the game's own.
        #[arg(long)]
        from: Option<PathBuf>,
    },
}

impl Tool for SyncTool {
    fn name(&self) -> &'static str {
        "sync"
    }

    fn command(&self) -> clap::Command {
        let command = clap::Command::new("sync")
            .about("Sync a game's trees between Studio and its repo (forge.toml names them)")
            .subcommand_required(true)
            .arg_required_else_help(true);
        SyncCommand::augment_subcommands(command)
    }

    fn run(&self, cx: &Cx, matches: &clap::ArgMatches) -> Result<()> {
        let command = SyncCommand::from_arg_matches(matches)?;
        if let SyncCommand::Pick {
            place,
            number,
            side,
        } = &command
        {
            return watch::pick(*number, side, place.as_deref());
        }
        if let SyncCommand::Sourcemap {
            place,
            output,
            non_scripts,
        } = &command
        {
            return commands::sourcemap(cx, place.as_deref(), output.as_deref(), *non_scripts);
        }
        let s = Settings::from(cx.settings()?)?;
        block_on(async {
            match command {
                SyncCommand::Pull { place, force } => {
                    commands::pull(cx, &s, place.as_deref(), force).await
                }
                SyncCommand::Status { place } => commands::status(cx, &s, place.as_deref()).await,
                SyncCommand::Diff { place } => commands::diff(cx, &s, place.as_deref()).await,
                SyncCommand::Check { place, tree } => {
                    commands::check(cx, &s, place.as_deref(), tree.as_deref()).await
                }
                SyncCommand::Watch { place } => watch::watch(cx, &s, place.as_deref()).await,
                SyncCommand::Push { place, from } => {
                    commands::push(cx, &s, place.as_deref(), from.as_deref()).await
                }
                SyncCommand::Pick { .. } | SyncCommand::Sourcemap { .. } => {
                    unreachable!("handled above")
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

    fn game_keys(&self) -> &'static [&'static str] {
        &[trees::KEY]
    }

    fn game_lines(&self, game: &Game) -> Result<Vec<String>> {
        Ok(trees::read(game)?
            .trees
            .iter()
            .map(|t| {
                let places = match &t.places {
                    Some(names) => format!(" [{}]", names.join(", ")),
                    None if game.multi_place => " [all]".to_string(),
                    None => String::new(),
                };
                format!(
                    "{} -> {}{}{places}",
                    t.studio.join("."),
                    t.disk.display(),
                    t.kind.note()
                )
            })
            .collect())
    }

    fn mcp_tools(&self) -> Vec<McpTool> {
        mcp_tools()
    }
}

fn place_param(description: &'static str) -> Param {
    Param {
        name: "place",
        description,
        kind: Kind::Text,
        required: false,
    }
}

fn with_place(
    mut cmd: Vec<String>,
    args: &serde_json::Map<String, serde_json::Value>,
) -> Vec<String> {
    if let Some(p) = arg_text(args, "place") {
        cmd.push("--place".into());
        cmd.push(p);
    }
    cmd
}

fn mcp_tools() -> Vec<McpTool> {
    vec![
        McpTool {
            name: "status",
            description: "Whether forge serve runs, which Studios are linked and to which game repo, and for this \
                          repo: whether its Studio is linked, scripts with an uncommitted draft, and clashes a running \
                          watch holds.",
            params: vec![place_param(
                "Which place in forge.toml (for multi-place repos; leave out for all).",
            )],
            commands: |args| {
                vec![
                    line(&["status"]),
                    with_place(line(&["sync", "status"]), args),
                ]
            },
        },
        McpTool {
            name: "pull",
            description: "Write each tree in the game's forge.toml from Studio to its folder (layout C). Only changed \
                          files are written; it stops, writing nothing, on a folder forge didn't make or on \
                          uncommitted changes it would overwrite. Lists properties it can't sync and scripts with \
                          drafts.",
            params: vec![
                place_param(
                    "Which place in forge.toml (required when the repo has several places).",
                ),
                Param {
                    name: "force",
                    description: "Pull into a folder forge didn't make, leave files forge doesn't write, and write over \
                                  uncommitted changes. Leave off unless the person asked for it.",
                    kind: Kind::Flag,
                    required: false,
                },
            ],
            commands: |args| {
                let mut l = with_place(line(&["sync", "pull"]), args);
                if arg_flag(args, "force") {
                    l.push("--force".into());
                }
                vec![l]
            },
        },
        McpTool {
            name: "diff",
            description: "What differs between Studio and the game's files, one line per change, going from disk to \
                          Studio. Changes nothing.",
            params: vec![place_param(
                "Which place in forge.toml (required when the repo has several places).",
            )],
            commands: |args| vec![with_place(line(&["sync", "diff"]), args)],
        },
        McpTool {
            name: "push",
            description: "Propose making Studio match the files. Returns the plan and the result. Nothing changes until \
                          Apply is clicked in forge's window in Studio, unless the person in Studio set forge's Apply \
                          pushes setting not to ask; this tool can't apply on its own and can't change that setting. \
                          What a push replaces is backed up under .forge/backup first. Waits for the click (up to \
                          sync.confirm_timeout_ms).",
            params: vec![place_param(
                "Which place in forge.toml (required when the repo has several places).",
            )],
            commands: |args| vec![with_place(line(&["sync", "push"]), args)],
        },
        McpTool {
            name: "check",
            description: "Round-trip check: build a copy of each tree in Studio from its files, read it back and \
                          compare value by value. Lists each difference; the copy is gone afterwards and nothing else \
                          changes.",
            params: vec![
                place_param(
                    "Which place in forge.toml (required when the repo has several places).",
                ),
                Param {
                    name: "tree",
                    description: "Only this tree: its Studio path (StarterGui.Hud) or its folder. Leave out for all.",
                    kind: Kind::Text,
                    required: false,
                },
            ],
            commands: |args| {
                let mut l = with_place(line(&["sync", "check"]), args);
                l.extend(arg_text(args, "tree"));
                vec![l]
            },
        },
        McpTool {
            name: "clashes",
            description: "Clashes a running forge sync watch holds (both sides changed the same value), numbered, \
                          with both values. Same as the status tool's last lines.",
            params: vec![place_param(
                "Which place in forge.toml (for multi-place repos; leave out for all).",
            )],
            commands: |args| vec![with_place(line(&["sync", "status"]), args)],
        },
        McpTool {
            name: "pick",
            description: "Settle a clash a running watch holds: keep Studio's value (side studio) or the files' (side \
                          disk). Only when the person said which side should win.",
            params: vec![
                place_param(
                    "Which place in forge.toml (required when the repo has several places).",
                ),
                Param {
                    name: "number",
                    description: "The clash's number, as the clashes tool lists them.",
                    kind: Kind::Count,
                    required: true,
                },
                Param {
                    name: "side",
                    description: "studio or disk: the side whose value wins.",
                    kind: Kind::Text,
                    required: true,
                },
            ],
            commands: |args| {
                let mut l = with_place(line(&["sync", "pick"]), args);
                l.extend(arg_text(args, "number"));
                l.extend(arg_text(args, "side"));
                vec![l]
            },
        },
    ]
}

fn line(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}
