//! Asset URI extraction, kind hints, Studio place scanning, and offline `--from-disk` scanning.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use anyhow::{Context, Result, bail};
use forge_build::reflection::Reflection;
use forge_core::protocol::Message;
use forge_core::{Cx, client, say};
use forge_sync::commands::{disk_tree, missing};
use forge_sync::tree::Node;
use forge_sync::trees::{self, Kind};
use forge_sync::value::Value;
use rbx_dom_weak::types::Variant;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Reference {
    pub path: String,
    pub class: String,
    pub property: String,
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetEntry {
    pub id: String,
    pub kind: String,
    pub references: Vec<Reference>,
}

pub struct ListOptions<'a> {
    pub place: Option<&'a str>,
    pub from_disk: bool,
    pub scripts: bool,
    pub builtin: bool,
    pub json: bool,
}

#[derive(Deserialize)]
struct StudioRef {
    path: String,
    class: String,
    property: String,
    uri: String,
}

pub async fn run_list(cx: &Cx, opts: &ListOptions<'_>) -> Result<()> {
    let raw_refs = if opts.from_disk {
        scan_disk(cx, opts.place, opts.scripts)?
    } else {
        scan_studio(cx, opts.place).await?
    };

    let entries = aggregate(&raw_refs, opts.builtin);
    if opts.json {
        say!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }

    if entries.is_empty() {
        say!("no asset references found");
        return Ok(());
    }
    for e in &entries {
        let locs: Vec<String> = e
            .references
            .iter()
            .map(|r| format!("{}.{}", r.path, r.property))
            .collect();
        say!(
            "{} [{}] ({} ref{}): {}",
            e.id,
            e.kind,
            e.references.len(),
            if e.references.len() == 1 { "" } else { "s" },
            locs.join(", ")
        );
    }
    say!("total: {} unique asset(s)", entries.len());
    Ok(())
}

async fn scan_studio(cx: &Cx, place: Option<&str>) -> Result<Vec<StudioRef>> {
    let game = cx.game("forge assets list")?;
    let (_, place_id) = forge_core::game::resolve_place(&game.places, place)?;
    let settings = cx.settings()?;
    let mut link = client::connect(&settings, cx.settings_file(), cx.this_repo()?, true)
        .await?
        .expect("connect starts the server when asked to");
    let reply = match link
        .request(&Message::ToStudio {
            place: place_id,
            request: json!({
                "tool": "assets",
                "action": "scan",
            }),
            timeout_ms: Some(settings.server.request_timeout_ms.max(60000)),
        })
        .await?
    {
        Message::FromStudio { reply } => reply,
        Message::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply from Studio: {other:?}"),
    };
    let refs: Vec<StudioRef> = serde_json::from_value(reply["references"].clone())
        .context("reading asset references from Studio reply")?;
    Ok(refs)
}

fn scan_disk(cx: &Cx, place: Option<&str>, include_scripts: bool) -> Result<Vec<StudioRef>> {
    let core_game = cx.game("forge assets list")?;
    let reflection = Reflection::load(&core_game.root, None)?;
    let sync_game = trees::read(&core_game)?;
    let (place_name, _) = sync_game.resolve_place(place)?;

    let mut out = Vec::new();
    for tree in sync_game.trees_for(place_name) {
        let folder = sync_game.root.join(&tree.disk);
        if let Some(why) = missing(tree.kind, &folder) {
            bail!("{}: {why}", tree.disk.display());
        }
        let top_name = tree.studio.last().expect("checked in trees::read");
        let node = disk_tree(
            tree.kind,
            top_name,
            &folder,
            &tree.ignore,
            reflection.schema(),
        )
        .with_context(|| format!("reading {}", tree.studio.join(".")))?;
        let prefix = if tree.kind == Kind::Service {
            String::new()
        } else {
            tree.studio[..tree.studio.len() - 1].join(".")
        };
        walk_node(&node, &prefix, include_scripts, &mut out);
    }
    Ok(out)
}

fn walk_node(node: &Node, parent: &str, include_scripts: bool, out: &mut Vec<StudioRef>) {
    let path = if parent.is_empty() {
        node.name.clone()
    } else {
        format!("{parent}.{}", node.name)
    };

    for (prop, val) in &node.properties {
        match val {
            Value::Content(s) | Value::String(s) => {
                collect_text_refs(&path, &node.class, prop, s, out)
            }
            Value::Font { family, .. } => collect_text_refs(&path, &node.class, prop, family, out),
            _ => {}
        }
    }

    for (attr, val) in &node.attributes {
        match val {
            Value::Content(s) | Value::String(s) => {
                collect_text_refs(&path, &node.class, &format!("Attribute:{attr}"), s, out);
            }
            Value::Font { family, .. } => {
                collect_text_refs(
                    &path,
                    &node.class,
                    &format!("Attribute:{attr}"),
                    family,
                    out,
                );
            }
            _ => {}
        }
    }

    if let Some(bytes) = &node.model {
        scan_model_bytes(&path, bytes, out);
    }

    if include_scripts && let Some(source) = &node.source {
        collect_text_refs(&path, &node.class, "Source", source, out);
    }

    for child in &node.children {
        walk_node(child, &path, include_scripts, out);
    }
}

fn scan_model_bytes(path: &str, bytes: &[u8], out: &mut Vec<StudioRef>) {
    let dom = match rbx_binary::from_reader(Cursor::new(bytes)) {
        Ok(d) => d,
        Err(_) => match rbx_xml::from_reader_default(Cursor::new(bytes)) {
            Ok(d) => d,
            Err(_) => return,
        },
    };
    for &id in dom.root().children() {
        scan_dom_inst(&dom, id, path, out);
    }
}

fn scan_dom_inst(
    dom: &rbx_dom_weak::WeakDom,
    id: rbx_dom_weak::types::Ref,
    path: &str,
    out: &mut Vec<StudioRef>,
) {
    let Some(inst) = dom.get_by_ref(id) else {
        return;
    };
    for (prop, val) in &inst.properties {
        match val {
            Variant::ContentId(c) => {
                collect_text_refs(path, &inst.class, prop.as_str(), c.as_str(), out);
            }
            Variant::Content(c) => {
                if let Some(uri) = c.as_uri() {
                    collect_text_refs(path, &inst.class, prop.as_str(), uri, out);
                }
            }
            Variant::String(s) => {
                collect_text_refs(path, &inst.class, prop.as_str(), s, out);
            }
            Variant::Font(f) => {
                collect_text_refs(path, &inst.class, prop.as_str(), &f.family, out);
            }
            _ => {}
        }
    }
    for &child in inst.children() {
        scan_dom_inst(dom, child, path, out);
    }
}

fn collect_text_refs(
    path: &str,
    class: &str,
    property: &str,
    text: &str,
    out: &mut Vec<StudioRef>,
) {
    for uri in extract_uris(text) {
        out.push(StudioRef {
            path: path.to_string(),
            class: class.to_string(),
            property: property.to_string(),
            uri,
        });
    }
}

/// Extracts every Roblox asset URI (`rbxassetid://...`, `roblox.com/asset/?id=...`, `rbxasset://...`) from `text`.
pub fn extract_uris(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let lower = text.to_ascii_lowercase();

    for scheme in ["rbxassetid://", "rbxasset://"] {
        let mut idx = 0;
        while let Some(pos) = lower[idx..].find(scheme) {
            let start = idx + pos;
            let rest = &text[start + scheme.len()..];
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && !"/._-".contains(c))
                .unwrap_or(rest.len());
            if end > 0 {
                found.push(text[start..start + scheme.len() + end].to_string());
            }
            idx = start + scheme.len() + end.max(1);
        }
    }

    for marker in ["roblox.com/asset/?id=", "roblox.com/asset?id="] {
        let mut idx = 0;
        while let Some(pos) = lower[idx..].find(marker) {
            let after = &text[idx + pos + marker.len()..];
            let digits_len = after.bytes().take_while(u8::is_ascii_digit).count();
            if digits_len > 0 {
                let id = &after[..digits_len];
                found.push(format!("rbxassetid://{id}"));
            }
            idx += pos + marker.len() + digits_len.max(1);
        }
    }

    found
}

/// Normalizes a URI to a canonical ID key (`rbxassetid://<id>` or `rbxasset://...`) when `include_builtin` allows.
pub fn normalize_id(uri: &str, include_builtin: bool) -> Option<String> {
    let lower = uri.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("rbxassetid://") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        return (!digits.is_empty()).then(|| format!("rbxassetid://{digits}"));
    }
    if lower.starts_with("rbxasset://") {
        return include_builtin.then(|| uri.to_string());
    }
    None
}

pub fn infer_kind(class: &str, property: &str) -> &'static str {
    let prop = property.to_ascii_lowercase();
    if class == "Sound" || prop.contains("sound") {
        "Audio"
    } else if class == "MeshPart" && (prop == "meshid" || prop == "meshcontent")
        || prop.contains("meshid")
    {
        "Mesh"
    } else if class == "Animation" || prop.contains("animation") {
        "Animation"
    } else if class == "VideoFrame" || class == "VideoDisplay" || prop == "video" {
        "Video"
    } else if prop == "fontface" || prop == "font" {
        "Font"
    } else if matches!(
        class,
        "Decal"
            | "Texture"
            | "ImageLabel"
            | "ImageButton"
            | "Sky"
            | "Shirt"
            | "Pants"
            | "ShirtGraphic"
            | "SurfaceAppearance"
            | "ParticleEmitter"
            | "Beam"
            | "Trail"
    ) || prop.contains("image")
        || prop.contains("texture")
        || prop.contains("map")
        || prop.contains("icon")
    {
        "Image"
    } else {
        "Asset"
    }
}

fn aggregate(raw: &[StudioRef], include_builtin: bool) -> Vec<AssetEntry> {
    let mut grouped: BTreeMap<String, (BTreeSet<String>, BTreeSet<Reference>)> = BTreeMap::new();
    for r in raw {
        let Some(id) = normalize_id(&r.uri, include_builtin) else {
            continue;
        };
        let entry = grouped.entry(id).or_default();
        entry
            .0
            .insert(infer_kind(&r.class, &r.property).to_string());
        entry.1.insert(Reference {
            path: r.path.clone(),
            class: r.class.clone(),
            property: r.property.clone(),
            uri: r.uri.clone(),
        });
    }
    grouped
        .into_iter()
        .map(|(id, (kinds, refs))| {
            let kind = kinds
                .iter()
                .find(|k| *k != "Asset")
                .cloned()
                .unwrap_or_else(|| "Asset".into());
            AssetEntry {
                id,
                kind,
                references: refs.into_iter().collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_deduplicates_asset_uris() {
        let uris = extract_uris(
            "local a = 'rbxassetid://12345'\nlocal b = 'https://www.roblox.com/asset/?id=999'\nlocal c = 'rbxasset://textures/face.png'",
        );
        assert_eq!(
            uris,
            vec![
                "rbxassetid://12345",
                "rbxasset://textures/face.png",
                "rbxassetid://999",
            ]
        );

        let refs = vec![
            StudioRef {
                path: "Workspace.Audio".into(),
                class: "Sound".into(),
                property: "SoundId".into(),
                uri: "rbxassetid://12345".into(),
            },
            StudioRef {
                path: "Workspace.Prop".into(),
                class: "MeshPart".into(),
                property: "MeshId".into(),
                uri: "rbxassetid://555".into(),
            },
            StudioRef {
                path: "StarterGui.Hud.Icon".into(),
                class: "ImageLabel".into(),
                property: "Image".into(),
                uri: "rbxasset://textures/face.png".into(),
            },
        ];

        let external = aggregate(&refs, false);
        assert_eq!(external.len(), 2);
        assert_eq!(external[0].id, "rbxassetid://12345");
        assert_eq!(external[0].kind, "Audio");
        assert_eq!(external[1].id, "rbxassetid://555");
        assert_eq!(external[1].kind, "Mesh");

        let with_builtin = aggregate(&refs, true);
        assert_eq!(with_builtin.len(), 3);
    }
}
