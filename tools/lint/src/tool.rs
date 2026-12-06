//! forge lint as a forge tool: its CLI command (`forge lint`, `forge lint clear`), settings, and MCP tools.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, FromArgMatches, Subcommand};
use forge_core::tool::{Kind, McpTool, Param, arg_flag, arg_text};
use forge_core::{Cx, Tool, block_on};

use crate::run::{self, LintOptions};
use crate::settings::{self, Settings};

pub static LINT: LintTool = LintTool;

pub struct LintTool;

#[derive(Args)]
struct LintArgs {
    #[command(subcommand)]
    subcommand: Option<LintSubcommand>,
    /// Which place in forge.toml (required when the repo has several places).
    #[arg(long)]
    place: Option<String>,
    /// Push results into the linked Studio's Script Analysis window.
    #[arg(long)]
    studio: bool,
    /// Print diagnostics as JSON.
    #[arg(long)]
    json: bool,
    /// Run only luau-lsp.
    #[arg(long)]
    luau_only: bool,
    /// Run only selene.
    #[arg(long)]
    selene_only: bool,
    /// Path to Roblox globalTypes definitions for luau-lsp.
    #[arg(long)]
    definitions: Option<PathBuf>,
    /// Where to write the generated sourcemap.json. Defaults to .forge/lint-sourcemap.json.
    #[arg(long)]
    sourcemap: Option<PathBuf>,
    /// Exit zero when only warnings are found.
    #[arg(long)]
    allow_warnings: bool,
}

#[derive(Subcommand)]
enum LintSubcommand {
    /// Remove forge lint diagnostics from the linked Studio's Script Analysis window.
    Clear {
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
    },
}

impl Tool for LintTool {
    fn name(&self) -> &'static str {
        "lint"
    }

    fn command(&self) -> clap::Command {
        let cmd = clap::Command::new("lint")
            .about("Lint and typecheck synced scripts with luau-lsp and selene, optionally pushing to Studio");
        LintArgs::augment_args(cmd)
    }

    fn run(&self, cx: &Cx, matches: &clap::ArgMatches) -> Result<()> {
        let args = LintArgs::from_arg_matches(matches)?;
        let s = Settings::from(cx.settings()?)?;
        block_on(async {
            if let Some(LintSubcommand::Clear { place }) = &args.subcommand {
                return run::clear_studio(cx, &s, place.as_deref()).await;
            }
            run::run_lint(
                cx,
                &s,
                &LintOptions {
                    place: args.place.as_deref(),
                    studio: args.studio,
                    json: args.json,
                    luau_only: args.luau_only,
                    selene_only: args.selene_only,
                    definitions: args.definitions.as_deref(),
                    sourcemap: args.sourcemap.as_deref(),
                    allow_warnings: args.allow_warnings,
                },
            )
            .await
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
        vec![
            McpTool {
                name: "lint",
                description: "Write a sourcemap for the repo's synced trees, run luau-lsp and selene, and optionally \
                              push the diagnostics into Studio's Script Analysis window.",
                params: vec![
                    Param {
                        name: "place",
                        description: "Which place in forge.toml (required when the repo has several places).",
                        kind: Kind::Text,
                        required: false,
                    },
                    Param {
                        name: "studio",
                        description: "Push diagnostics into the linked Studio's Script Analysis window.",
                        kind: Kind::Flag,
                        required: false,
                    },
                    Param {
                        name: "allow_warnings",
                        description: "Succeed when only warnings are present.",
                        kind: Kind::Flag,
                        required: false,
                    },
                ],
                commands: |args| {
                    let mut cmd = vec!["lint".to_string()];
                    if let Some(p) = arg_text(args, "place") {
                        cmd.push("--place".into());
                        cmd.push(p);
                    }
                    if arg_flag(args, "studio") {
                        cmd.push("--studio".into());
                    }
                    if arg_flag(args, "allow_warnings") {
                        cmd.push("--allow-warnings".into());
                    }
                    vec![cmd]
                },
            },
            McpTool {
                name: "lint_clear",
                description: "Clear previously pushed forge lint diagnostics from Studio's Script Analysis window.",
                params: vec![Param {
                    name: "place",
                    description: "Which place in forge.toml (required when the repo has several places).",
                    kind: Kind::Text,
                    required: false,
                }],
                commands: |args| {
                    let mut cmd = vec!["lint".to_string(), "clear".to_string()];
                    if let Some(p) = arg_text(args, "place") {
                        cmd.push("--place".into());
                        cmd.push(p);
                    }
                    vec![cmd]
                },
            },
        ]
    }
}
