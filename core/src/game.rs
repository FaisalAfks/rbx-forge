//! A game's `forge.toml`: which place or places it has, plus each tool's own keys (sync's `[[sync]]` trees, for
//! one). forge itself never knows about one game; everything game-specific is in this file, in the game's repo.
//!
//! Core reads `place` or `[places]` and checks that every other key belongs to a tool. Each tool reads and checks
//! its own keys (`Tool::game_lines`), so a game file with a mistake in it is refused by every command, whichever tool
//! it's for.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;

use crate::tool::Tool;

pub const FILE_NAME: &str = "forge.toml";

/// The place name used when `forge.toml` has a single `place = <id>`.
pub const DEFAULT_PLACE: &str = "main";

/// A game's `forge.toml`: its places, and the rest of the file for tools to read.
#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    /// The folder that holds `forge.toml`; every disk path is relative to it.
    pub root: PathBuf,
    /// Named places mapped to Studio place ids (`0` means not published yet in `[places]`).
    pub places: BTreeMap<String, u64>,
    /// True when `forge.toml` uses `[places]`, false when it uses single-place `place = <id>`.
    pub multi_place: bool,
    /// The keys other than `place` and `places`, which belong to tools.
    rest: toml::Table,
}

impl Game {
    /// A tool's key, read as `T`; missing means `T::default()`.
    pub fn get<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        match self.rest.get(key) {
            None => Ok(T::default()),
            Some(value) => value
                .clone()
                .try_into()
                .with_context(|| format!("`{key}` is wrong")),
        }
    }

    /// The sole place `(name, id)` when the repo has only one place.
    pub fn sole_place(&self) -> Option<(&str, u64)> {
        if self.places.len() == 1 {
            self.places
                .iter()
                .next()
                .map(|(name, id)| (name.as_str(), *id))
        } else {
            None
        }
    }

    /// Resolves `--place` (or the sole place when there is only one) to `(name, id)`.
    /// Allows `id == 0` so offline commands like `forge sync sourcemap` work before a place is published.
    pub fn resolve_place<'a>(&'a self, place: Option<&str>) -> Result<(&'a str, u64)> {
        resolve_place(&self.places, place)
    }

    /// Resolves `--place` and requires a published place id (`> 0`) for Studio-linked commands.
    pub fn resolve_studio_place<'a>(&'a self, place: Option<&str>) -> Result<(&'a str, u64)> {
        let (name, id) = self.resolve_place(place)?;
        if id == 0 {
            bail!(
                "place `{name}` has id 0 in {FILE_NAME}: set its place id from Studio (File > Game Settings > Basic Info)"
            );
        }
        Ok((name, id))
    }
}

/// Resolves `--place` against a map of `name -> id`.
pub fn resolve_place<'a>(
    places: &'a BTreeMap<String, u64>,
    place: Option<&str>,
) -> Result<(&'a str, u64)> {
    if places.len() == 1 {
        let (sole, id) = places.iter().next().expect("non-empty places");
        return match place {
            None => Ok((sole.as_str(), *id)),
            Some(name) if name == sole => Ok((sole.as_str(), *id)),
            Some(name) => bail!("unknown place `{name}` (this repo has `{sole}`)"),
        };
    }
    let available = places
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match place {
        None => bail!("this repo has multiple places ({available}): pass `--place <name>`"),
        Some(name) => match places.get_key_value(name) {
            Some((k, id)) => Ok((k.as_str(), *id)),
            None => bail!("unknown place `{name}` (available: {available})"),
        },
    }
}

/// Finds `forge.toml` in `start` or the nearest folder above it, the way git finds its repo.
pub fn find(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .map(|dir| dir.join(FILE_NAME))
        .find(|p| p.is_file())
}

/// Reads a `forge.toml` and has every tool check its keys.
pub fn load(path: &Path, tools: &[&dyn Tool]) -> Result<Game> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("can't read {}", path.display()))?;
    let root = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    parse(&text, root, tools).with_context(|| format!("{} is wrong", path.display()))
}

/// Parses the text of a `forge.toml` whose folder is `root`, and has every tool check its keys.
pub fn parse(text: &str, root: PathBuf, tools: &[&dyn Tool]) -> Result<Game> {
    let mut rest: toml::Table = text.parse()?;
    let single = rest.remove("place");
    let multi = rest.remove("places");
    let (places, multi_place) = match (single, multi) {
        (Some(_), Some(_)) => bail!(
            "{FILE_NAME} can't have both `place` and `[places]`: use `place` for one place or `[places]` for several"
        ),
        (None, None) => bail!("missing `place` or `[places]`: the place id from Studio"),
        (Some(toml::Value::Integer(id)), None) if id > 0 => {
            let mut map = BTreeMap::new();
            map.insert(DEFAULT_PLACE.to_string(), id as u64);
            (map, false)
        }
        (Some(_), None) => {
            bail!("`place` must be the place id from Studio (a number above 0)")
        }
        (None, Some(value)) => (parse_places(value)?, true),
    };
    let known: Vec<&str> = ["place", "places"]
        .into_iter()
        .chain(tools.iter().flat_map(|t| t.game_keys().iter().copied()))
        .collect();
    if let Some(key) = rest.keys().find(|k| !known.contains(&k.as_str())) {
        bail!("unknown key `{key}`, expected one of {}", quoted(&known));
    }
    let game = Game {
        root,
        places,
        multi_place,
        rest,
    };
    for tool in tools {
        tool.game_lines(&game)?;
    }
    Ok(game)
}

fn parse_places(value: toml::Value) -> Result<BTreeMap<String, u64>> {
    let toml::Value::Table(table) = value else {
        bail!("`places` must be a table mapping place names to place ids");
    };
    if table.is_empty() {
        bail!("`[places]` has no places: add at least one, like `hub = 123456`");
    }
    let mut places = BTreeMap::new();
    let mut seen_ids: HashMap<u64, String> = HashMap::new();
    for (name, val) in table {
        if !is_valid_place_name(&name) {
            bail!(
                "place name {name:?} is invalid: use letters, digits, `-` or `_` (starting with a letter or digit)"
            );
        }
        let id = match val {
            toml::Value::Integer(id) if id >= 0 => id as u64,
            _ => bail!("`places.{name}` must be a place id from Studio (0 or above)"),
        };
        if id > 0
            && let Some(prev) = seen_ids.insert(id, name.clone())
        {
            bail!("places `{prev}` and `{name}` both have place id {id}");
        }
        places.insert(name, id);
    }
    Ok(places)
}

fn is_valid_place_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `a`, `b`, `c`: names as an error message lists them.
pub(crate) fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> String {
        format!("{:#}", parse(text, PathBuf::from("repo"), &[]).unwrap_err())
    }

    #[test]
    fn reads_the_place() {
        let g = parse("place = 1234", PathBuf::from("repo"), &[]).unwrap();
        assert!(!g.multi_place);
        assert_eq!(g.sole_place(), Some((DEFAULT_PLACE, 1234)));
        assert_eq!(g.resolve_place(None).unwrap(), (DEFAULT_PLACE, 1234));
        assert_eq!(
            g.resolve_place(Some(DEFAULT_PLACE)).unwrap(),
            (DEFAULT_PLACE, 1234)
        );
        assert!(g.resolve_place(Some("other")).is_err());
    }

    #[test]
    fn needs_a_place() {
        assert!(error("").contains("place"));
        assert!(error("place = 0").contains("place id"));
    }

    #[test]
    fn reads_multiple_places_including_zero() {
        let g = parse(
            "[places]\nhub = 136057330719264\nmission = 0\narena = 0\n",
            PathBuf::from("repo"),
            &[],
        )
        .unwrap();
        assert!(g.multi_place);
        assert_eq!(g.sole_place(), None);
        assert_eq!(g.places.get("hub"), Some(&136057330719264));
        assert_eq!(g.places.get("mission"), Some(&0));
        assert_eq!(g.places.get("arena"), Some(&0));

        assert_eq!(g.resolve_place(Some("mission")).unwrap(), ("mission", 0));
        let err = g
            .resolve_studio_place(Some("mission"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("id 0") && err.contains("Studio"), "{err}");

        let err = g.resolve_place(None).unwrap_err().to_string();
        assert!(err.contains("hub") && err.contains("mission"), "{err}");

        let err = g.resolve_place(Some("nope")).unwrap_err().to_string();
        assert!(
            err.contains("unknown place") && err.contains("hub"),
            "{err}"
        );
    }

    #[test]
    fn rejects_invalid_place_configs() {
        assert!(error("place = 1\n[places]\nhub = 2").contains("both `place` and `[places]`"));
        assert!(error("[places]").contains("no places"));
        assert!(error("places = 123").contains("table"));
        assert!(error("[places]\n\"\" = 1").contains("invalid"));
        assert!(error("[places]\n\"-bad\" = 1").contains("invalid"));
        assert!(error("[places]\n\"a.b\" = 1").contains("invalid"));
        assert!(error("[places]\n\"a/b\" = 1").contains("invalid"));
        assert!(error("[places]\n\"a b\" = 1").contains("invalid"));
        assert!(error("[places]\nhub = -1").contains("0 or above"));
        assert!(error("[places]\nhub = \"1\"").contains("0 or above"));
        assert!(error("[places]\nhub = 42\nmission = 42").contains("both have place id 42"));
    }

    #[test]
    fn rejects_keys_no_tool_owns() {
        assert!(error("place = 1\nplaec = 2").contains("plaec"));
    }

    #[test]
    fn finds_the_file_in_a_parent_folder() {
        let root = std::env::temp_dir().join(format!("forge-find-{}", std::process::id()));
        let deep = root.join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(root.join(FILE_NAME), "place = 1").unwrap();
        assert_eq!(find(&deep), Some(root.join(FILE_NAME)));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
