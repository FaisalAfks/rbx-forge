//! forge debug as a forge tool: its subcommands, settings, and MCP tools.

use anyhow::Result;
use clap::{FromArgMatches, Subcommand};
use forge_core::tool::{Kind, McpTool, Param, arg_text};
use forge_core::{Cx, Tool, block_on};

use crate::commands;
use crate::settings::{self, Settings};

pub static DEBUG: DebugTool = DebugTool;

pub struct DebugTool;

#[derive(Subcommand)]
enum DebugCommand {
    /// Set a breakpoint on a script by .luau file path or Studio path.
    Break {
        /// Script path on disk (server/Main.server.luau) or in Studio (ServerScriptService.Server.Main).
        target: String,
        /// 1-based line number.
        line: u32,
        /// Optional Luau condition expression.
        #[arg(long)]
        condition: Option<String>,
        /// Optional logpoint message instead of stopping execution.
        #[arg(long)]
        log: Option<String>,
        /// Which place in forge.toml (required when the repo has several places).
        #[arg(long)]
        place: Option<String>,
    },
    /// Remove a breakpoint at `line`.
    Unbreak {
        target: String,
        line: u32,
        #[arg(long)]
        place: Option<String>,
    },
    /// Clear all breakpoints in the linked Studio.
    Clear {
        #[arg(long)]
        place: Option<String>,
    },
    /// Configure when the debugger breaks on script errors: always, unhandled, or never.
    Exceptions {
        mode: String,
        #[arg(long)]
        place: Option<String>,
    },
    /// Wait for the debugger to stop on a breakpoint or pause, returning the stop event, threads, stack, and root vars.
    Wait {
        #[arg(long)]
        timeout_ms: Option<u64>,
        #[arg(long)]
        place: Option<String>,
    },
    /// List active script threads from Studio's debugger.
    Threads {
        #[arg(long)]
        place: Option<String>,
    },
    /// Read the call stack for `thread_id`.
    Stack {
        thread_id: i64,
        #[arg(long)]
        start: Option<u32>,
        #[arg(long)]
        place: Option<String>,
    },
    /// Inspect variables for a stack frame or nested `variablesReference`.
    Vars {
        frame_id: Option<i64>,
        #[arg(long = "ref")]
        var_ref: Option<i64>,
        #[arg(long)]
        place: Option<String>,
    },
    /// Evaluate a Luau expression in the stopped debugger context.
    Eval {
        expression: String,
        #[arg(long)]
        frame: Option<i64>,
        #[arg(long)]
        place: Option<String>,
    },
    /// Request Studio's debugger to pause execution.
    Pause {
        #[arg(long)]
        place: Option<String>,
    },
    /// Continue execution or step (`--step over|into|out`) when stopped.
    Resume {
        #[arg(long)]
        step: Option<String>,
        #[arg(long)]
        place: Option<String>,
    },
}

impl Tool for DebugTool {
    fn name(&self) -> &'static str {
        "debug"
    }

    fn command(&self) -> clap::Command {
        let cmd = clap::Command::new("debug")
            .about("Drive Studio's ScriptDebuggerService: breakpoints, wait, stack, variables, eval, and step")
            .subcommand_required(true)
            .arg_required_else_help(true);
        DebugCommand::augment_subcommands(cmd)
    }

    fn run(&self, cx: &Cx, matches: &clap::ArgMatches) -> Result<()> {
        let cmd = DebugCommand::from_arg_matches(matches)?;
        let s = Settings::from(cx.settings()?)?;
        block_on(async {
            match cmd {
                DebugCommand::Break {
                    target,
                    line,
                    condition,
                    log,
                    place,
                } => {
                    commands::set_breakpoint(
                        cx,
                        &s,
                        &target,
                        line,
                        condition.as_deref(),
                        log.as_deref(),
                        place.as_deref(),
                    )
                    .await
                }
                DebugCommand::Unbreak {
                    target,
                    line,
                    place,
                } => commands::remove_breakpoint(cx, &s, &target, line, place.as_deref()).await,
                DebugCommand::Clear { place } => {
                    commands::clear_breakpoints(cx, &s, place.as_deref()).await
                }
                DebugCommand::Exceptions { mode, place } => {
                    commands::set_exceptions(cx, &s, &mode, place.as_deref()).await
                }
                DebugCommand::Wait { timeout_ms, place } => {
                    commands::wait_for_stop(cx, &s, timeout_ms, place.as_deref()).await
                }
                DebugCommand::Threads { place } => {
                    commands::threads(cx, &s, place.as_deref()).await
                }
                DebugCommand::Stack {
                    thread_id,
                    start,
                    place,
                } => commands::stack(cx, &s, thread_id, start, place.as_deref()).await,
                DebugCommand::Vars {
                    frame_id,
                    var_ref,
                    place,
                } => commands::vars(cx, &s, frame_id, var_ref, place.as_deref()).await,
                DebugCommand::Eval {
                    expression,
                    frame,
                    place,
                } => commands::eval(cx, &s, &expression, frame, place.as_deref()).await,
                DebugCommand::Pause { place } => commands::pause(cx, &s, place.as_deref()).await,
                DebugCommand::Resume { step, place } => {
                    commands::resume(cx, &s, step.as_deref(), place.as_deref()).await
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
        vec![
            McpTool {
                name: "debug_break",
                description: "Set a breakpoint at `line` on a synced .luau file path or Studio script path.",
                params: vec![
                    Param {
                        name: "target",
                        description: "Synced .luau file path or Studio path.",
                        kind: Kind::Text,
                        required: true,
                    },
                    Param {
                        name: "line",
                        description: "1-based line number.",
                        kind: Kind::Text,
                        required: true,
                    },
                    Param {
                        name: "condition",
                        description: "Optional Luau condition expression.",
                        kind: Kind::Text,
                        required: false,
                    },
                    Param {
                        name: "log",
                        description: "Optional log message (logpoint).",
                        kind: Kind::Text,
                        required: false,
                    },
                    place_param(),
                ],
                commands: |args| {
                    let target = arg_text(args, "target").unwrap_or_default();
                    let line = arg_text(args, "line").unwrap_or_default();
                    let mut cmd = vec!["debug".into(), "break".into(), target, line];
                    push_opt(&mut cmd, args, "condition");
                    push_opt(&mut cmd, args, "log");
                    push_opt(&mut cmd, args, "place");
                    vec![cmd]
                },
            },
            McpTool {
                name: "debug_clear",
                description: "Clear all breakpoints in the linked Studio.",
                params: vec![place_param()],
                commands: |args| {
                    let mut cmd = vec!["debug".into(), "clear".into()];
                    push_opt(&mut cmd, args, "place");
                    vec![cmd]
                },
            },
            McpTool {
                name: "debug_wait",
                description: "Wait until Studio hits a breakpoint or pause and return the stop, threads, stack trace, \
                              and root variables.",
                params: vec![
                    Param {
                        name: "timeout_ms",
                        description: "Maximum wait time in milliseconds.",
                        kind: Kind::Text,
                        required: false,
                    },
                    place_param(),
                ],
                commands: |args| {
                    let mut cmd = vec!["debug".into(), "wait".into()];
                    push_opt(&mut cmd, args, "timeout_ms");
                    push_opt(&mut cmd, args, "place");
                    vec![cmd]
                },
            },
            McpTool {
                name: "debug_stack",
                description: "Read the call stack for `thread_id` while paused in Studio's debugger.",
                params: vec![
                    Param {
                        name: "thread_id",
                        description: "Thread id from `debug_wait` or threads output.",
                        kind: Kind::Text,
                        required: true,
                    },
                    Param {
                        name: "start",
                        description: "Optional starting frame index.",
                        kind: Kind::Text,
                        required: false,
                    },
                    place_param(),
                ],
                commands: |args| {
                    let tid = arg_text(args, "thread_id").unwrap_or_default();
                    let mut cmd = vec!["debug".into(), "stack".into(), tid];
                    push_opt(&mut cmd, args, "start");
                    push_opt(&mut cmd, args, "place");
                    vec![cmd]
                },
            },
            McpTool {
                name: "debug_vars",
                description: "Inspect root variables for a stack frame, or expand a nested `variablesReference`.",
                params: vec![
                    Param {
                        name: "frame_id",
                        description: "Stack frame id (optional if `ref` is given).",
                        kind: Kind::Text,
                        required: false,
                    },
                    Param {
                        name: "ref",
                        description: "Nested variablesReference id to expand.",
                        kind: Kind::Text,
                        required: false,
                    },
                    place_param(),
                ],
                commands: |args| {
                    let mut cmd = vec!["debug".into(), "vars".into()];
                    if let Some(fid) = arg_text(args, "frame_id") {
                        cmd.push(fid);
                    }
                    push_opt(&mut cmd, args, "ref");
                    push_opt(&mut cmd, args, "place");
                    vec![cmd]
                },
            },
            McpTool {
                name: "debug_eval",
                description: "Evaluate a Luau expression in the stopped Studio debugger context.",
                params: vec![
                    Param {
                        name: "expression",
                        description: "Luau expression to evaluate.",
                        kind: Kind::Text,
                        required: true,
                    },
                    Param {
                        name: "frame",
                        description: "Optional stack frame id.",
                        kind: Kind::Text,
                        required: false,
                    },
                    place_param(),
                ],
                commands: |args| {
                    let expr = arg_text(args, "expression").unwrap_or_default();
                    let mut cmd = vec!["debug".into(), "eval".into(), expr];
                    push_opt(&mut cmd, args, "frame");
                    push_opt(&mut cmd, args, "place");
                    vec![cmd]
                },
            },
            McpTool {
                name: "debug_resume",
                description: "Continue or step (`over`, `into`, `out`) from a debugger stop.",
                params: vec![
                    Param {
                        name: "step",
                        description: "Optional step mode: over, into, or out. Omit to resume running.",
                        kind: Kind::Text,
                        required: false,
                    },
                    place_param(),
                ],
                commands: |args| {
                    let mut cmd = vec!["debug".into(), "resume".into()];
                    push_opt(&mut cmd, args, "step");
                    push_opt(&mut cmd, args, "place");
                    vec![cmd]
                },
            },
        ]
    }
}

fn place_param() -> Param {
    Param {
        name: "place",
        description: "Which place in forge.toml (required when the repo has several places).",
        kind: Kind::Text,
        required: false,
    }
}

fn push_opt(cmd: &mut Vec<String>, args: &serde_json::Map<String, serde_json::Value>, key: &str) {
    if let Some(val) = arg_text(args, key) {
        let flag = key.replace('_', "-");
        cmd.push(format!("--{flag}"));
        cmd.push(val);
    }
}
