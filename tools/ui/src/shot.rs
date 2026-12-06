//! Argument parsing and PNG writing for `forge ui shot`.

use std::io::BufWriter;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use forge_core::protocol::Message;
use forge_core::{Cx, client, say};
use serde_json::{Value as Json, json};

use crate::settings::Settings;

/// Parses `--size`: either a preset name in `[ui.sizes]` or `WxH`.
pub fn parse_size(raw: &str, settings: &Settings) -> Result<(u32, u32)> {
    if let Some([w, h]) = settings.ui.sizes.get(raw) {
        if *w == 0 || *h == 0 {
            bail!("size preset {raw:?} has zero dimension ({w}x{h})");
        }
        return Ok((*w, *h));
    }
    let lower = raw.to_ascii_lowercase();
    if let Some((w_str, h_str)) = lower.split_once('x')
        && let (Ok(w), Ok(h)) = (w_str.parse::<u32>(), h_str.parse::<u32>())
        && w > 0
        && h > 0
    {
        return Ok((w, h));
    }
    let known: Vec<&str> = settings.ui.sizes.keys().map(String::as_str).collect();
    bail!(
        "unknown size {raw:?}: expected WxH (such as 1280x720) or one of {}",
        known.join(", ")
    );
}

/// Parses `#RRGGBB` into normalized `[r, g, b]` floats in `0.0..=1.0`.
pub fn parse_backdrop(raw: &str) -> Result<[f64; 3]> {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if hex.len() != 6 {
        bail!("backdrop {raw:?} must be a 6-digit hex colour such as #222429");
    }
    let r = u8::from_str_radix(&hex[0..2], 16)
        .map_err(|_| anyhow!("backdrop {raw:?} isn't valid hex"))?;
    let g = u8::from_str_radix(&hex[2..4], 16)
        .map_err(|_| anyhow!("backdrop {raw:?} isn't valid hex"))?;
    let b = u8::from_str_radix(&hex[4..6], 16)
        .map_err(|_| anyhow!("backdrop {raw:?} isn't valid hex"))?;
    Ok([
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    ])
}

/// Splits a Studio path like `StarterGui.Hud` into segments, validating it is non-empty.
pub fn parse_path(raw: &str) -> Result<Vec<String>> {
    let parts: Vec<String> = raw
        .split('.')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if parts.is_empty() {
        bail!("empty Studio path {raw:?}: pass something like StarterGui.Hud");
    }
    Ok(parts)
}

/// Encodes raw 8-bit RGBA pixels as a PNG file on disk.
pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| anyhow!("screenshot dimensions {width}x{height} overflow"))?;
    if rgba.len() != expected {
        bail!(
            "screenshot byte length {} doesn't match {width}x{height} RGBA ({expected} bytes)",
            rgba.len()
        );
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("can't create {}", parent.display()))?;
    }
    let file =
        std::fs::File::create(path).with_context(|| format!("can't create {}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().context("writing PNG header")?;
    writer
        .write_image_data(rgba)
        .context("writing PNG pixel data")?;
    Ok(())
}

pub fn default_out(root: &Path, studio_path: &[String], size_label: &str) -> PathBuf {
    let safe_path = studio_path
        .join("-")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let safe_size = size_label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    root.join(".forge")
        .join("shots")
        .join(format!("{safe_path}-{safe_size}.png"))
}

pub async fn run_shot(
    cx: &Cx,
    settings: &Settings,
    studio_path: &str,
    size: Option<&str>,
    backdrop: Option<&str>,
    out: Option<&Path>,
    place: Option<&str>,
) -> Result<()> {
    let game = cx.game("forge ui shot")?;
    let (_, place_id) = forge_core::game::resolve_place(&game.places, place)?;
    let path = parse_path(studio_path)?;
    let size_arg = size.unwrap_or("desktop");
    let (width, height) = parse_size(size_arg, settings)?;
    let backdrop_rgb = parse_backdrop(backdrop.unwrap_or(&settings.ui.backdrop))?;
    let dest = match out {
        Some(p) => p.to_path_buf(),
        None => default_out(&game.root, &path, size_arg),
    };

    let mut link = client::connect(settings, cx.settings_file(), cx.this_repo()?, true)
        .await?
        .expect("connect starts the server when asked to");
    let timeout_ms = settings.ui.capture_timeout_ms;
    let reply = match link
        .request(&Message::ToStudio {
            place: place_id,
            request: json!({
                "tool": "ui",
                "action": "shot",
                "path": path,
                "width": width,
                "height": height,
                "backdrop": backdrop_rgb,
                "timeoutMs": timeout_ms,
            }),
            timeout_ms: Some(timeout_ms.saturating_add(5000)),
        })
        .await?
    {
        Message::FromStudio { reply } => reply,
        Message::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply from Studio: {other:?}"),
    };

    let (cap_w, cap_h, rgba) = decode_reply(&reply)?;
    write_png(&dest, cap_w, cap_h, &rgba)?;
    say!("{}", dest.display());
    Ok(())
}

fn decode_reply(reply: &Json) -> Result<(u32, u32, Vec<u8>)> {
    let width = reply["width"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| anyhow!("Studio reply missing integer `width`: {reply}"))?;
    let height = reply["height"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| anyhow!("Studio reply missing integer `height`: {reply}"))?;
    let encoded = reply["rgba"]
        .as_str()
        .ok_or_else(|| anyhow!("Studio reply missing base64 `rgba`: {reply}"))?;
    let rgba = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .context("decoding base64 RGBA pixels from Studio")?;
    Ok((width, height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UI;

    fn test_settings() -> Settings {
        let core = forge_core::settings::load(None, &[&UI]).unwrap();
        Settings::from(core).unwrap()
    }

    #[test]
    fn parses_presets_and_explicit_dimensions() {
        let s = test_settings();
        assert_eq!(parse_size("phone", &s).unwrap(), (844, 390));
        assert_eq!(parse_size("tablet", &s).unwrap(), (1024, 768));
        assert_eq!(parse_size("desktop", &s).unwrap(), (1920, 1080));
        assert_eq!(parse_size("800x600", &s).unwrap(), (800, 600));
        assert_eq!(parse_size("640X480", &s).unwrap(), (640, 480));
        assert!(parse_size("0x100", &s).is_err());
        assert!(parse_size("watch", &s).is_err());
    }

    #[test]
    fn parses_hex_backdrops() {
        assert_eq!(parse_backdrop("#ff0080").unwrap()[0], 1.0);
        assert_eq!(parse_backdrop("00ff00").unwrap()[1], 1.0);
        assert!(parse_backdrop("#123").is_err());
        assert!(parse_backdrop("#zzzzzz").is_err());
    }

    #[test]
    fn encodes_and_decodes_png_round_trip() {
        let dir = std::env::temp_dir().join(format!("forge ui png {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("shot.png");
        let pixels = vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 128,
        ];
        write_png(&file, 2, 2, &pixels).unwrap();

        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&file).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(info.width, 2);
        assert_eq!(info.height, 2);
        assert_eq!(&buf[..info.buffer_size()], pixels.as_slice());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
