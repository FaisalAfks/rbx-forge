//! Sourcemap generation, `luau-lsp`/`selene` execution and parsing, and Script Analysis publishing.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use forge_core::protocol::Message;
use forge_core::{Cx, client, say};
use forge_sync::sourcemap::{Entry, build_place};
use forge_sync::trees::{self, Kind};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "Error",
            Severity::Warning => "Warning",
            Severity::Information => "Information",
            Severity::Hint => "Hint",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub file: String,
    pub studio_path: Option<String>,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub severity: Severity,
    pub tool: String,
    pub code: String,
    pub message: String,
}

pub struct LintOptions<'a> {
    pub place: Option<&'a str>,
    pub studio: bool,
    pub json: bool,
    pub luau_only: bool,
    pub selene_only: bool,
    pub definitions: Option<&'a Path>,
    pub sourcemap: Option<&'a Path>,
    pub allow_warnings: bool,
}

/// Builds a fresh sourcemap, collects synced Luau folders, runs luau-lsp + selene, and optionally pushes diagnostics
/// to the linked Studio.
pub async fn run_lint(cx: &Cx, settings: &Settings, opts: &LintOptions<'_>) -> Result<()> {
    if opts.luau_only && opts.selene_only {
        bail!("can't pass both --luau-only and --selene-only");
    }

    let core_game = cx.game("forge lint")?;
    let sync_game = trees::read(&core_game)?;
    let (place_name, place_id) = sync_game.resolve_place(opts.place)?;

    let sm_entry = build_place(&sync_game, opts.place, false)?;
    let sm_path = match opts.sourcemap {
        Some(p) => p.to_path_buf(),
        None => sync_game.root.join(".forge").join("lint-sourcemap.json"),
    };
    if let Some(parent) = sm_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("can't create {}", parent.display()))?;
    }
    let sm_json = serde_json::to_string_pretty(&sm_entry)?;
    std::fs::write(&sm_path, sm_json)
        .with_context(|| format!("can't write {}", sm_path.display()))?;

    let mut path_map = BTreeMap::new();
    collect_studio_paths(&sm_entry, &[], &mut path_map);

    let targets: Vec<PathBuf> = sync_game
        .trees_for(place_name)
        .into_iter()
        .filter(|t| t.kind == Kind::Synced && sync_game.root.join(&t.disk).is_dir())
        .map(|t| t.disk)
        .collect();

    let mut diagnostics = Vec::new();
    let mut ran_any = false;

    if !targets.is_empty() {
        let defs = opts.definitions.map(Path::to_path_buf).or_else(|| {
            let s = settings.lint.definitions.trim();
            (!s.is_empty()).then(|| PathBuf::from(s))
        });

        if !opts.selene_only {
            match run_luau_lsp(
                &sync_game.root,
                &settings.lint.luau_lsp,
                &sm_path,
                defs.as_deref(),
                &targets,
                &path_map,
            )? {
                Some(diags) => {
                    ran_any = true;
                    diagnostics.extend(diags);
                }
                None if opts.luau_only => {
                    bail!(
                        "{} wasn't found on PATH (set [lint].luau_lsp or install it)",
                        settings.lint.luau_lsp
                    );
                }
                None => {}
            }
        }

        if !opts.luau_only {
            match run_selene(&sync_game.root, &settings.lint.selene, &targets, &path_map)? {
                Some(diags) => {
                    ran_any = true;
                    diagnostics.extend(diags);
                }
                None if opts.selene_only => {
                    bail!(
                        "{} wasn't found on PATH (set [lint].selene or install it)",
                        settings.lint.selene
                    );
                }
                None => {}
            }
        }
    }

    if !targets.is_empty() && !ran_any {
        bail!(
            "neither {} nor {} was found on PATH",
            settings.lint.luau_lsp,
            settings.lint.selene
        );
    }

    diagnostics.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then(a.line.cmp(&b.line))
            .then(a.col.cmp(&b.col))
            .then(a.tool.cmp(&b.tool))
            .then(a.code.cmp(&b.code))
    });

    if opts.studio || settings.lint.push_to_studio {
        push_to_studio(cx, settings, place_id, &diagnostics).await?;
    }

    if opts.json {
        say!("{}", serde_json::to_string_pretty(&diagnostics)?);
    } else if diagnostics.is_empty() {
        say!("no lint diagnostics");
    } else {
        for d in &diagnostics {
            say!(
                "{}:{}:{}: {} [{}] {}: {}",
                d.file,
                d.line,
                d.col,
                d.severity.as_str(),
                d.tool,
                d.code,
                d.message
            );
        }
    }

    let errors = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warnings = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    if errors > 0 || (!opts.allow_warnings && warnings > 0) {
        bail!("{errors} error(s), {warnings} warning(s)");
    }
    Ok(())
}

pub async fn clear_studio(cx: &Cx, settings: &Settings, place: Option<&str>) -> Result<()> {
    let game = cx.game("forge lint clear")?;
    let (_, place_id) = forge_core::game::resolve_place(&game.places, place)?;
    let mut link = client::connect(settings, cx.settings_file(), cx.this_repo()?, true)
        .await?
        .expect("connect starts the server when asked to");
    match link
        .request(&Message::ToStudio {
            place: place_id,
            request: json!({
                "tool": "lint",
                "action": "clear",
            }),
            timeout_ms: None,
        })
        .await?
    {
        Message::FromStudio { .. } => {
            say!("cleared forge lint diagnostics in Studio");
            Ok(())
        }
        Message::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply from Studio: {other:?}"),
    }
}

async fn push_to_studio(
    cx: &Cx,
    settings: &Settings,
    place_id: u64,
    diagnostics: &[Diagnostic],
) -> Result<()> {
    let mut by_script: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for d in diagnostics {
        let Some(studio) = &d.studio_path else {
            continue;
        };
        by_script.entry(studio.clone()).or_default().push(json!({
            "line": d.line,
            "col": d.col,
            "endLine": d.end_line,
            "endCol": d.end_col,
            "severity": d.severity.as_str(),
            "code": format!("{}:{}", d.tool, d.code),
            "message": d.message,
        }));
    }

    let mut link = client::connect(settings, cx.settings_file(), cx.this_repo()?, true)
        .await?
        .expect("connect starts the server when asked to");
    match link
        .request(&Message::ToStudio {
            place: place_id,
            request: json!({
                "tool": "lint",
                "action": "publish",
                "diagnostics": by_script,
            }),
            timeout_ms: None,
        })
        .await?
    {
        Message::FromStudio { .. } => Ok(()),
        Message::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply from Studio: {other:?}"),
    }
}

fn collect_studio_paths(entry: &Entry, parent: &[String], out: &mut BTreeMap<String, String>) {
    let mut path = parent.to_vec();
    if entry.class != "DataModel" {
        path.push(entry.name.clone());
    }
    if !path.is_empty() {
        let studio = path.join(".");
        for f in &entry.files {
            if f.ends_with(".luau") || f.ends_with(".lua") {
                out.insert(normalize_rel(f), studio.clone());
            }
        }
    }
    for child in &entry.children {
        collect_studio_paths(child, &path, out);
    }
}

pub fn normalize_rel(path: &str) -> String {
    let s = path.replace('\\', "/");
    s.strip_prefix("./").unwrap_or(&s).to_string()
}

fn resolve_file(
    root: &Path,
    raw: &str,
    path_map: &BTreeMap<String, String>,
) -> (String, Option<String>) {
    let p = Path::new(raw);
    let rel = if p.is_absolute() {
        p.strip_prefix(root)
            .map(|r| normalize_rel(&r.to_string_lossy()))
            .unwrap_or_else(|_| normalize_rel(raw))
    } else {
        normalize_rel(raw)
    };
    let studio = path_map.get(&rel).cloned();
    (rel, studio)
}

fn run_luau_lsp(
    root: &Path,
    bin: &str,
    sourcemap: &Path,
    defs: Option<&Path>,
    targets: &[PathBuf],
    path_map: &BTreeMap<String, String>,
) -> Result<Option<Vec<Diagnostic>>> {
    let mut cmd = Command::new(bin);
    cmd.current_dir(root)
        .arg("analyze")
        .arg("--formatter=gnu")
        .arg("--sourcemap")
        .arg(sourcemap);
    if let Some(d) = defs {
        cmd.arg("--platform=roblox").arg("--definitions").arg(d);
    } else {
        cmd.arg("--platform=standard");
    }
    for t in targets {
        cmd.arg(t);
    }
    let out = match cmd.output() {
        Ok(o) => o,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow!("can't run {bin}: {e}")),
    };
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(Some(parse_luau_lsp_gnu(root, &combined, path_map)))
}

fn run_selene(
    root: &Path,
    bin: &str,
    targets: &[PathBuf],
    path_map: &BTreeMap<String, String>,
) -> Result<Option<Vec<Diagnostic>>> {
    let mut cmd = Command::new(bin);
    cmd.current_dir(root)
        .args(["--display-style=Json2", "--no-summary"]);
    for t in targets {
        cmd.arg(t);
    }
    let out = match cmd.output() {
        Ok(o) => o,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow!("can't run {bin}: {e}")),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(Some(parse_selene_json2(root, &text, path_map)))
}

/// Parses `luau-lsp analyze --formatter=gnu` lines: `<file>:<line>.<col>-<end_line>.<end_col>: <Code>: <Message>`.
pub fn parse_luau_lsp_gnu(
    root: &Path,
    output: &str,
    path_map: &BTreeMap<String, String>,
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("WARNING:")
            || trimmed.starts_with("[WARN]")
            || trimmed.starts_with("[INFO]")
        {
            continue;
        }
        let Some((file_part, rest)) = split_gnu_span(trimmed) else {
            continue;
        };
        let Some((span_part, msg_part)) = rest.split_once(": ") else {
            continue;
        };
        let Some((line_no, col_no, end_line, end_col)) = parse_gnu_span(span_part) else {
            continue;
        };
        let (code, message) = msg_part
            .split_once(": ")
            .map(|(c, m)| (c.trim(), m.trim()))
            .unwrap_or(("Analysis", msg_part.trim()));
        let severity = match code {
            "SyntaxError" | "TypeError" | "ParseError" => Severity::Error,
            _ => Severity::Warning,
        };
        let (file, studio_path) = resolve_file(root, file_part, path_map);
        let key = (
            file.clone(),
            line_no,
            col_no,
            code.to_string(),
            message.to_string(),
        );
        if !seen.insert(key) {
            continue;
        }
        out.push(Diagnostic {
            file,
            studio_path,
            line: line_no,
            col: col_no,
            end_line,
            end_col,
            severity,
            tool: "luau-lsp".into(),
            code: code.to_string(),
            message: message.to_string(),
        });
    }
    out
}

fn split_gnu_span(line: &str) -> Option<(&str, &str)> {
    // Windows drive letters start with `C:\`, so search after any single-letter prefix + colon.
    let bytes = line.as_bytes();
    let start_search = if bytes.len() >= 2 && bytes[1] == b':' {
        2
    } else {
        0
    };
    let idx = line[start_search..].find(':')? + start_search;
    Some((&line[..idx], &line[idx + 1..]))
}

fn parse_gnu_span(span: &str) -> Option<(u32, u32, u32, u32)> {
    let (start, end) = span.split_once('-')?;
    let (sl, sc) = start.split_once('.')?;
    let (el, ec) = end.split_once('.')?;
    Some((
        sl.parse().ok()?,
        sc.parse().ok()?,
        el.parse().ok()?,
        ec.parse().ok()?,
    ))
}

#[derive(Deserialize)]
struct SeleneRecord {
    #[serde(rename = "type")]
    kind: String,
    severity: String,
    code: String,
    message: String,
    primary_label: SeleneLabel,
}

#[derive(Deserialize)]
struct SeleneLabel {
    filename: String,
    span: SeleneSpan,
}

#[derive(Deserialize)]
struct SeleneSpan {
    start_line: u32,
    start_column: u32,
    end_line: u32,
    end_column: u32,
}

/// Parses `selene --display-style=Json2 --no-summary` lines, converting 0-based spans to 1-based line/column.
pub fn parse_selene_json2(
    root: &Path,
    output: &str,
    path_map: &BTreeMap<String, String>,
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in output.lines() {
        let Ok(rec) = serde_json::from_str::<SeleneRecord>(line.trim()) else {
            continue;
        };
        if rec.kind != "Diagnostic" {
            continue;
        }
        let severity = match rec.severity.as_str() {
            "Error" => Severity::Error,
            _ => Severity::Warning,
        };
        let (file, studio_path) = resolve_file(root, &rec.primary_label.filename, path_map);
        out.push(Diagnostic {
            file,
            studio_path,
            line: rec.primary_label.span.start_line + 1,
            col: rec.primary_label.span.start_column + 1,
            end_line: rec.primary_label.span.end_line + 1,
            end_col: rec.primary_label.span.end_column + 1,
            severity,
            tool: "selene".into(),
            code: rec.code,
            message: rec.message,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_luau_lsp_gnu_and_maps_to_studio_path() {
        let root = Path::new("/repo");
        let path_map = BTreeMap::from([(
            "server/Main.server.luau".to_string(),
            "ServerScriptService.Main".to_string(),
        )]);
        let raw = "\
WARNING: note\n\
server/Main.server.luau:2.1-2.22: TypeError: Expected number, got string\n\
server/Main.server.luau:3.7-3.7: LocalUnused: Variable 'y' is unused\n";
        let diags = parse_luau_lsp_gnu(root, raw, &path_map);
        assert_eq!(diags.len(), 2);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(
            diags[0].studio_path.as_deref(),
            Some("ServerScriptService.Main")
        );
        assert_eq!(diags[0].line, 2);
        assert_eq!(diags[0].end_col, 22);
        assert_eq!(diags[1].severity, Severity::Warning);
        assert_eq!(diags[1].code, "LocalUnused");
    }

    #[test]
    fn parses_selene_json2_to_one_based_spans() {
        let root = std::env::temp_dir().join("selene_repo");
        let file = root.join("src/Util.luau");
        let path_map = BTreeMap::from([(
            "src/Util.luau".to_string(),
            "ReplicatedStorage.Util".to_string(),
        )]);
        let raw = json!({
            "type": "Diagnostic",
            "severity": "Warning",
            "code": "unused_variable",
            "message": "x is unused",
            "primary_label": {
                "filename": file.to_string_lossy(),
                "span": { "start_line": 1, "start_column": 6, "end_line": 1, "end_column": 7 }
            }
        })
        .to_string();
        let diags = parse_selene_json2(&root, &raw, &path_map);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 2);
        assert_eq!(diags[0].col, 7);
        assert_eq!(
            diags[0].studio_path.as_deref(),
            Some("ReplicatedStorage.Util")
        );
    }
}
