//! Target script resolution (disk file via sourcemap or Studio path) and `forge debug` commands.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use forge_core::protocol::Message;
use forge_core::{Cx, client, say};
use forge_sync::sourcemap::{Entry, build_place};
use forge_sync::trees;
use serde_json::{Value as Json, json};

use crate::settings::Settings;

/// Resolves either a disk `.luau`/`.lua` path (via the place's sourcemap) or a Studio path (`Service.Folder.Script`)
/// into Studio path segments.
pub fn resolve_target(game_root: &Path, entry: &Entry, raw: &str) -> Result<Vec<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("empty debug target: pass a .luau file path or a Studio path");
    }
    let normalized = normalize(trimmed);
    let mut files = BTreeMap::new();
    collect_files(entry, &[], &mut files);

    if let Some(studio) = files.get(&normalized) {
        return Ok(studio.clone());
    }
    let p = Path::new(trimmed);
    if p.is_absolute()
        && let Ok(rel) = p.strip_prefix(game_root)
    {
        let rel_norm = normalize(&rel.to_string_lossy());
        if let Some(studio) = files.get(&rel_norm) {
            return Ok(studio.clone());
        }
    }
    if normalized.ends_with(".luau") || normalized.ends_with(".lua") {
        bail!("{trimmed} doesn't match any script in the place's sourcemap");
    }
    let segments: Vec<String> = trimmed
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if segments.is_empty() {
        bail!("empty Studio path {raw:?}");
    }
    Ok(segments)
}

fn normalize(s: &str) -> String {
    let slash = s.replace('\\', "/");
    slash.strip_prefix("./").unwrap_or(&slash).to_string()
}

fn collect_files(entry: &Entry, parent: &[String], out: &mut BTreeMap<String, Vec<String>>) {
    let mut path = parent.to_vec();
    if entry.class != "DataModel" {
        path.push(entry.name.clone());
    }
    if !path.is_empty() {
        for f in &entry.files {
            if f.ends_with(".luau") || f.ends_with(".lua") {
                out.insert(normalize(f), path.clone());
            }
        }
    }
    for child in &entry.children {
        collect_files(child, &path, out);
    }
}

async fn send(
    cx: &Cx,
    settings: &Settings,
    place: Option<&str>,
    request: Json,
    timeout_ms: Option<u64>,
) -> Result<Json> {
    let game = cx.game("forge debug")?;
    let (_, place_id) = forge_core::game::resolve_place(&game.places, place)?;
    let mut link = client::connect(settings, cx.settings_file(), cx.this_repo()?, true)
        .await?
        .expect("connect starts the server when asked to");
    match link
        .request(&Message::ToStudio {
            place: place_id,
            request,
            timeout_ms,
        })
        .await?
    {
        Message::FromStudio { reply } => Ok(reply),
        Message::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply from Studio: {other:?}"),
    }
}

fn target_segments(cx: &Cx, place: Option<&str>, target: &str) -> Result<Vec<String>> {
    let core_game = cx.game("forge debug")?;
    let sync_game = trees::read(&core_game)?;
    let sm = build_place(&sync_game, place, false)?;
    resolve_target(&sync_game.root, &sm, target)
}

pub async fn set_breakpoint(
    cx: &Cx,
    settings: &Settings,
    target: &str,
    line: u32,
    condition: Option<&str>,
    log: Option<&str>,
    place: Option<&str>,
) -> Result<()> {
    if line == 0 {
        bail!("breakpoint line must be >= 1");
    }
    let path = target_segments(cx, place, target)?;
    let reply = send(
        cx,
        settings,
        place,
        json!({
            "tool": "debug",
            "action": "break",
            "path": path,
            "line": line,
            "condition": condition,
            "logMessage": log,
        }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn remove_breakpoint(
    cx: &Cx,
    settings: &Settings,
    target: &str,
    line: u32,
    place: Option<&str>,
) -> Result<()> {
    let path = target_segments(cx, place, target)?;
    let reply = send(
        cx,
        settings,
        place,
        json!({
            "tool": "debug",
            "action": "unbreak",
            "path": path,
            "line": line,
        }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn clear_breakpoints(cx: &Cx, settings: &Settings, place: Option<&str>) -> Result<()> {
    let reply = send(
        cx,
        settings,
        place,
        json!({ "tool": "debug", "action": "clear" }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn set_exceptions(
    cx: &Cx,
    settings: &Settings,
    mode: &str,
    place: Option<&str>,
) -> Result<()> {
    let canonical = match mode.to_ascii_lowercase().as_str() {
        "always" => "Always",
        "unhandled" => "Unhandled",
        "never" => "Never",
        _ => bail!("unknown exception mode {mode:?}: expected always, unhandled, or never"),
    };
    let reply = send(
        cx,
        settings,
        place,
        json!({ "tool": "debug", "action": "exceptions", "mode": canonical }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn wait_for_stop(
    cx: &Cx,
    settings: &Settings,
    timeout_ms: Option<u64>,
    place: Option<&str>,
) -> Result<()> {
    let wait_ms = timeout_ms.unwrap_or(settings.debug.wait_timeout_ms);
    let reply = send(
        cx,
        settings,
        place,
        json!({ "tool": "debug", "action": "wait", "timeoutMs": wait_ms }),
        Some(wait_ms.saturating_add(5000)),
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn threads(cx: &Cx, settings: &Settings, place: Option<&str>) -> Result<()> {
    let reply = send(
        cx,
        settings,
        place,
        json!({ "tool": "debug", "action": "threads" }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn stack(
    cx: &Cx,
    settings: &Settings,
    thread_id: i64,
    start: Option<u32>,
    place: Option<&str>,
) -> Result<()> {
    let reply = send(
        cx,
        settings,
        place,
        json!({
            "tool": "debug",
            "action": "stack",
            "threadId": thread_id,
            "startFrame": start,
        }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn vars(
    cx: &Cx,
    settings: &Settings,
    frame_id: Option<i64>,
    var_ref: Option<i64>,
    place: Option<&str>,
) -> Result<()> {
    let req = match (frame_id, var_ref) {
        (_, Some(vref)) => json!({
            "tool": "debug",
            "action": "vars",
            "variablesReference": vref,
        }),
        (Some(fid), None) => json!({
            "tool": "debug",
            "action": "vars",
            "frameId": fid,
        }),
        (None, None) => return Err(anyhow!("pass a frame id or --ref <variables-reference>")),
    };
    let reply = send(cx, settings, place, req, None).await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn eval(
    cx: &Cx,
    settings: &Settings,
    expression: &str,
    frame_id: Option<i64>,
    place: Option<&str>,
) -> Result<()> {
    let reply = send(
        cx,
        settings,
        place,
        json!({
            "tool": "debug",
            "action": "eval",
            "expression": expression,
            "frameId": frame_id,
        }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn pause(cx: &Cx, settings: &Settings, place: Option<&str>) -> Result<()> {
    let reply = send(
        cx,
        settings,
        place,
        json!({ "tool": "debug", "action": "pause" }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

pub async fn resume(
    cx: &Cx,
    settings: &Settings,
    step: Option<&str>,
    place: Option<&str>,
) -> Result<()> {
    let kind = match step.map(|s| s.to_ascii_lowercase()).as_deref() {
        None | Some("resume") => "Resume",
        Some("over") => "StepOver",
        Some("into") => "StepInto",
        Some("out") => "StepOut",
        Some(other) => bail!("unknown step mode {other:?}: expected over, into, or out"),
    };
    let reply = send(
        cx,
        settings,
        place,
        json!({ "tool": "debug", "action": "resume", "resumeType": kind }),
        None,
    )
    .await?;
    say!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_sourcemap() -> Entry {
        Entry {
            name: "game".into(),
            class: "DataModel".into(),
            files: vec!["forge.toml".into()],
            children: vec![Entry {
                name: "ServerScriptService".into(),
                class: "ServerScriptService".into(),
                files: vec![],
                children: vec![Entry {
                    name: "Server".into(),
                    class: "Folder".into(),
                    files: vec![],
                    children: vec![Entry {
                        name: "Main".into(),
                        class: "Script".into(),
                        files: vec!["server/Main.server.luau".into()],
                        children: vec![],
                    }],
                }],
            }],
        }
    }

    #[test]
    fn resolves_disk_file_and_studio_paths() {
        let root = Path::new("/repo");
        let sm = sample_sourcemap();
        assert_eq!(
            resolve_target(root, &sm, "server\\Main.server.luau").unwrap(),
            vec!["ServerScriptService", "Server", "Main"]
        );
        assert_eq!(
            resolve_target(root, &sm, "ServerScriptService.Server.Main").unwrap(),
            vec!["ServerScriptService", "Server", "Main"]
        );
        assert!(resolve_target(root, &sm, "server/Missing.luau").is_err());
    }
}
