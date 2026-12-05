//! sync's part of a game's `forge.toml`: the `[[sync]]` trees, each a part of a place (or every place) and the
//! folder it's synced to. Core reads the rest of the file (`forge_core::game`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, PathBuf};

use anyhow::{Context, Result, bail};
use forge_core::game::{self, Game as CoreGame};
use serde::Deserialize;

use crate::ignore::Ignore;

/// The `forge.toml` key sync owns.
pub const KEY: &str = "sync";

/// A game as sync sees it: its folder, its places and its trees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// The folder that holds `forge.toml`; every disk path is relative to it.
    pub root: PathBuf,
    pub places: BTreeMap<String, u64>,
    pub multi_place: bool,
    pub trees: Vec<Tree>,
}

impl Game {
    /// Resolves `--place` (or the sole place when there is only one) to `(name, id)`.
    pub fn resolve_place<'a>(&'a self, place: Option<&str>) -> Result<(&'a str, u64)> {
        game::resolve_place(&self.places, place)
    }

    /// The trees that sync to `place` (both shared trees and trees naming `place`).
    pub fn trees_for(&self, place: &str) -> Vec<Tree> {
        self.trees
            .iter()
            .filter(|t| t.applies_to(place))
            .cloned()
            .collect()
    }
}

/// One part of a place and the folder it's synced to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    /// The instance's path in Studio, one name per step, starting with a service (`["StarterGui", "Hud"]`).
    pub studio: Vec<String>,
    /// The folder on disk, relative to the game's root.
    pub disk: PathBuf,
    pub kind: Kind,
    /// Files in the folder the tree leaves alone (`ignore = ["*.md"]`).
    pub ignore: Ignore,
    /// Places this tree belongs to (`None` means every place in `forge.toml`).
    pub places: Option<Vec<String>>,
}

impl Tree {
    /// Whether this tree syncs to `place`.
    pub fn applies_to(&self, place: &str) -> bool {
        match &self.places {
            None => true,
            Some(places) => places.iter().any(|p| p == place),
        }
    }
}

/// Who owns a tree's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// Both sides: pull writes the files in layout C, push and watch carry the files to Studio.
    #[default]
    Synced,
    /// Disk alone (`kind = "packages"`, decision 0021): files `wally install` or `pesde install` made, read the way
    /// Rojo reads them. forge pushes them and never writes into the folder.
    Packages,
    /// A Roblox service's own saved properties, attributes and tags alone (no children): `<folder>/_.toml`.
    Service,
}

impl Kind {
    /// How `forge config` and the commands name it, after the tree.
    pub fn note(self) -> &'static str {
        match self {
            Kind::Synced => "",
            Kind::Packages => " (packages: disk owns it)",
            Kind::Service => " (service properties only)",
        }
    }
}

/// The values `kind` can take in forge.toml.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum FileKind {
    Packages,
    Service,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileTree {
    studio: StudioPath,
    disk: String,
    kind: Option<FileKind>,
    ignore: Option<Vec<String>>,
    places: Option<Vec<String>>,
}

/// Reads and checks a game's `[[sync]]` trees.
pub fn read(game: &CoreGame) -> Result<Game> {
    let trees = game
        .get::<Vec<FileTree>>(KEY)?
        .into_iter()
        .map(|t| {
            let kind = match t.kind {
                None => Kind::Synced,
                Some(FileKind::Packages) => Kind::Packages,
                Some(FileKind::Service) => Kind::Service,
            };
            let ignore = match (kind, t.ignore) {
                (_, None) => Ignore::default(),
                (Kind::Packages, Some(_)) => bail!(
                    "{:?}: a packages tree can't have `ignore`; forge reads only scripts in packages",
                    t.disk
                ),
                (Kind::Synced | Kind::Service, Some(p)) => {
                    Ignore::new(p).with_context(|| format!("{:?}", t.disk))?
                }
            };
            let places = check_places(t.places, &t.disk, &game.places)?;
            check_tree(t.studio.names(), &t.disk, kind, ignore, places)
        })
        .collect::<Result<Vec<_>>>()?;
    for place in game.places.keys() {
        let place_trees: Vec<&Tree> = trees.iter().filter(|t| t.applies_to(place)).collect();
        check_no_overlap(&place_trees, game.multi_place.then_some(place.as_str()))?;
    }
    Ok(Game {
        root: game.root.clone(),
        places: game.places.clone(),
        multi_place: game.multi_place,
        trees,
    })
}

fn check_places(
    places: Option<Vec<String>>,
    disk: &str,
    known: &BTreeMap<String, u64>,
) -> Result<Option<Vec<String>>> {
    let Some(list) = places else {
        return Ok(None);
    };
    if list.is_empty() {
        bail!("{disk:?}: `places` can't be empty (leave `places` out to sync to every place)");
    }
    let available = known
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let mut seen = BTreeSet::new();
    for name in &list {
        if !known.contains_key(name) {
            bail!("{disk:?}: unknown place `{name}` in `places` (available: {available})");
        }
        if !seen.insert(name.as_str()) {
            bail!("{disk:?}: duplicate place `{name}` in `places`");
        }
    }
    Ok(Some(list))
}

/// A Studio path is written `"StarterGui.Hud"`, or as a list of names when a name has a dot in it.
#[derive(Deserialize)]
#[serde(untagged)]
enum StudioPath {
    Dotted(String),
    Names(Vec<String>),
}

impl StudioPath {
    fn names(self) -> Vec<String> {
        match self {
            StudioPath::Dotted(s) => s.split('.').map(str::to_string).collect(),
            StudioPath::Names(names) => names,
        }
    }
}

fn check_tree(
    studio: Vec<String>,
    disk: &str,
    kind: Kind,
    ignore: Ignore,
    places: Option<Vec<String>>,
) -> Result<Tree> {
    if studio.is_empty() || studio.iter().any(String::is_empty) {
        bail!("studio path {:?} has an empty name", studio.join("."));
    }
    match kind {
        Kind::Service if studio.len() != 1 => bail!(
            "service entry {:?} names a child inside {}; set a service name alone, like \"{}\", or drop `kind = \"service\"`",
            studio.join("."),
            studio[0],
            studio[0]
        ),
        Kind::Synced | Kind::Packages if studio.len() < 2 => bail!(
            "studio path {:?} is a whole service; name a part of it, like \"{}.Hud\", or set `kind = \"service\"` for its properties",
            studio[0],
            studio[0]
        ),
        _ => {}
    }
    let disk_path = PathBuf::from(disk);
    let inside = disk_path
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if disk.is_empty() || !inside {
        bail!("disk path {disk:?} must be a folder inside the game's repo, like \"game/ui\"");
    }
    Ok(Tree {
        studio,
        disk: disk_path,
        kind,
        ignore,
        places,
    })
}

/// Two trees in the same place can't share a part of the place or a folder, or the same file would be written from
/// two places. A `kind = "service"` entry syncs only the service's own properties, so it never overlaps trees under it.
fn check_no_overlap(trees: &[&Tree], place: Option<&str>) -> Result<()> {
    let suffix = place.map_or_else(String::new, |p| format!(" in place `{p}`"));
    for (i, a) in trees.iter().enumerate() {
        for b in &trees[i + 1..] {
            let studio_overlaps = if a.kind == Kind::Service || b.kind == Kind::Service {
                a.kind == b.kind && a.studio == b.studio
            } else {
                a.studio.starts_with(&b.studio) || b.studio.starts_with(&a.studio)
            };
            if studio_overlaps {
                bail!(
                    "studio paths {:?} and {:?} overlap{suffix}",
                    a.studio.join("."),
                    b.studio.join(".")
                );
            }
            if a.disk.starts_with(&b.disk) || b.disk.starts_with(&a.disk) {
                bail!("disk paths {:?} and {:?} overlap{suffix}", a.disk, b.disk);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(text: &str) -> Result<Game> {
        let core = forge_core::game::parse(text, PathBuf::from("repo"), &[&crate::tool::SYNC])?;
        read(&core)
    }

    fn error(text: &str) -> String {
        format!("{:#}", game(text).unwrap_err())
    }

    #[test]
    fn reads_a_game() {
        let g = game(
            r#"
            place = 1234
            [[sync]]
            studio = "StarterGui.Hud"
            disk = "game/ui/hud"
            [[sync]]
            studio = ["ReplicatedStorage", "Shared.v2"]
            disk = "game/shared"
            "#,
        )
        .unwrap();
        assert_eq!(g.places.get(game::DEFAULT_PLACE), Some(&1234));
        assert_eq!(g.trees[0].studio, ["StarterGui", "Hud"]);
        assert_eq!(g.trees[0].disk, PathBuf::from("game/ui/hud"));
        assert_eq!(g.trees[1].studio, ["ReplicatedStorage", "Shared.v2"]);
    }

    #[test]
    fn reads_a_packages_tree() {
        let g = game(
            "place = 1
[[sync]]
studio = \"ReplicatedStorage.Packages\"
disk = \"Packages\"
kind = \"packages\"
             [[sync]]
studio = \"StarterGui.Hud\"
disk = \"ui\"",
        )
        .unwrap();
        assert_eq!(g.trees[0].kind, Kind::Packages);
        assert_eq!(g.trees[1].kind, Kind::Synced);
        assert!(
            error(
                "place = 1
[[sync]]
studio = \"A.B\"
disk = \"a\"
kind = \"rojo\""
            )
            .contains("unknown variant")
        );
    }

    #[test]
    fn reads_ignore_patterns() {
        let g = game(
            "place = 1
[[sync]]
studio = \"A.B\"
disk = \"a\"
ignore = [\"*.md\"]",
        )
        .unwrap();
        assert!(g.trees[0].ignore.skips("x/README.md"));
        assert!(
            error(
                "place = 1
[[sync]]
studio = \"A.B\"
disk = \"a\"
ignore = [\"*.luau\"]"
            )
            .contains("forge's own files")
        );
        assert!(
            error(
                "place = 1
[[sync]]
studio = \"A.B\"
disk = \"a\"
kind = \"packages\"
ignore = [\"*.md\"]"
            )
            .contains("packages tree can't have `ignore`")
        );
    }

    #[test]
    fn no_trees_is_allowed() {
        assert!(game("place = 1").unwrap().trees.is_empty());
    }

    #[test]
    fn rejects_bad_studio_paths() {
        assert!(
            error("place = 1\n[[sync]]\nstudio = \"StarterGui\"\ndisk = \"a\"")
                .contains("whole service")
        );
        assert!(
            error("place = 1\n[[sync]]\nstudio = \"StarterGui..Hud\"\ndisk = \"a\"")
                .contains("empty name")
        );
    }

    #[test]
    fn rejects_disk_paths_outside_the_repo() {
        for disk in ["../other", "/abs", ""] {
            let text = format!("place = 1\n[[sync]]\nstudio = \"StarterGui.Hud\"\ndisk = {disk:?}");
            assert!(error(&text).contains("inside the game's repo"), "{disk}");
        }
    }

    #[test]
    fn rejects_overlapping_trees() {
        let nested_studio = r#"
            place = 1
            [[sync]]
            studio = "StarterGui.Hud"
            disk = "a"
            [[sync]]
            studio = "StarterGui.Hud.Bar"
            disk = "b"
        "#;
        assert!(error(nested_studio).contains("overlap"));
        let same_disk = r#"
            place = 1
            [[sync]]
            studio = "StarterGui.Hud"
            disk = "game/ui"
            [[sync]]
            studio = "Workspace.Arena"
            disk = "game/ui/arena"
        "#;
        assert!(error(same_disk).contains("overlap"));
    }

    #[test]
    fn multi_place_allows_same_studio_path_across_different_places() {
        let g = game(
            r#"
            [places]
            hub = 100
            mission = 0

            [[sync]]
            studio = "ReplicatedStorage.Shared"
            disk = "src/shared"

            [[sync]]
            studio = "ServerScriptService.Boot"
            disk = "src/places/hub/server"
            places = ["hub"]

            [[sync]]
            studio = "ServerScriptService.Boot"
            disk = "src/places/mission/server"
            places = ["mission"]
            "#,
        )
        .unwrap();
        assert_eq!(g.trees_for("hub").len(), 2);
        assert_eq!(
            g.trees_for("hub")[1].disk,
            PathBuf::from("src/places/hub/server")
        );
        assert_eq!(g.trees_for("mission").len(), 2);
        assert_eq!(
            g.trees_for("mission")[1].disk,
            PathBuf::from("src/places/mission/server")
        );
    }

    #[test]
    fn multi_place_rejects_bad_places_and_per_place_overlap() {
        let empty = r#"
            [places]
            hub = 1
            [[sync]]
            studio = "A.B"
            disk = "a"
            places = []
        "#;
        assert!(error(empty).contains("can't be empty"));

        let unknown = r#"
            [places]
            hub = 1
            [[sync]]
            studio = "A.B"
            disk = "a"
            places = ["arena"]
        "#;
        assert!(error(unknown).contains("unknown place `arena`"));

        let duplicate = r#"
            [places]
            hub = 1
            [[sync]]
            studio = "A.B"
            disk = "a"
            places = ["hub", "hub"]
        "#;
        assert!(error(duplicate).contains("duplicate place `hub`"));

        let shared_overlap = r#"
            [places]
            hub = 1
            mission = 2
            [[sync]]
            studio = "ServerScriptService.Boot"
            disk = "src/shared_boot"
            [[sync]]
            studio = "ServerScriptService.Boot.Init"
            disk = "src/mission_boot"
            places = ["mission"]
        "#;
        let err = error(shared_overlap);
        assert!(err.contains("overlap") && err.contains("mission"), "{err}");

        let disk_overlap = r#"
            [places]
            hub = 1
            mission = 2
            [[sync]]
            studio = "StarterGui.Hud"
            disk = "src/ui"
            [[sync]]
            studio = "Workspace.Arena"
            disk = "src/ui/arena"
            places = ["hub"]
        "#;
        let err = error(disk_overlap);
        assert!(err.contains("overlap") && err.contains("hub"), "{err}");
    }

    #[test]
    fn reads_service_entries_and_checks_overlaps() {
        let g = game(
            r#"
            place = 1
            [[sync]]
            studio = "Lighting"
            disk = "services/lighting"
            kind = "service"

            [[sync]]
            studio = "Lighting.Atmosphere"
            disk = "services/atmosphere"
            "#,
        )
        .unwrap();
        assert_eq!(g.trees[0].kind, Kind::Service);
        assert_eq!(g.trees[0].studio, ["Lighting"]);
        assert_eq!(g.trees[1].kind, Kind::Synced);

        assert!(
            error(
                "place = 1\n[[sync]]\nstudio = \"Lighting.Fog\"\ndisk = \"a\"\nkind = \"service\""
            )
            .contains("service entry")
        );
        assert!(
            error(
                "place = 1\n[[sync]]\nstudio = \"Lighting\"\ndisk = \"a\"\nkind = \"service\"\n\
                 [[sync]]\nstudio = \"Lighting\"\ndisk = \"b\"\nkind = \"service\""
            )
            .contains("overlap")
        );
    }
}
