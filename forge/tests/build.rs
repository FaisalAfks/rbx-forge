//! `forge build` through the real CLI binary: binary/XML place and model builds and error cases, with no Studio.

use std::fs;
use std::process::Command;

use serde_json::json;

fn temp_repo(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("{name} {}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_forge(cwd: &std::path::Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_forge"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("forge runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn builds_binary_xml_and_models_from_disk_without_studio() {
    let repo = temp_repo("forge cli build");
    fs::write(
        repo.join("forge.toml"),
        "place = 42\n\n\
         [[sync]]\nstudio = \"Lighting\"\ndisk = \"services/lighting\"\nkind = \"service\"\n\n\
         [[sync]]\nstudio = \"ReplicatedStorage.Shared\"\ndisk = \"shared\"\n\n\
         [[sync]]\nstudio = \"Workspace.Prop\"\ndisk = \"prop\"\n",
    )
    .unwrap();

    fs::create_dir_all(repo.join("services/lighting")).unwrap();
    fs::write(
        repo.join("services/lighting/_.toml"),
        "name = \"Lighting\"\nclass = \"Lighting\"\nClockTime = 15\n",
    )
    .unwrap();

    fs::create_dir_all(repo.join("shared")).unwrap();
    fs::write(
        repo.join("shared/_.toml"),
        "name = \"Shared\"\nclass = \"Folder\"\n",
    )
    .unwrap();
    fs::write(repo.join("shared/Util.luau"), "return {}\n").unwrap();

    fs::create_dir_all(repo.join("prop")).unwrap();
    fs::write(
        repo.join("prop/_.toml"),
        "name = \"Prop\"\nclass = \"Part\"\nAnchored = true\nColor = \"#ff8000\"\nSize = [2, 4, 6]\n",
    )
    .unwrap();

    let (ok, out) = run_forge(&repo, &["build"]);
    assert!(ok, "{out}");
    assert!(repo.join("game.rbxl").is_file(), "{out}");
    assert!(out.contains("3 trees"), "{out}");

    let (ok, out) = run_forge(&repo, &["build", "--out", "game.rbxlx"]);
    assert!(ok, "{out}");
    let xml = fs::read_to_string(repo.join("game.rbxlx")).unwrap();
    assert!(xml.contains("ClockTime"), "{xml}");
    assert!(xml.contains("return {}"), "{xml}");

    // Multi-tree .rbxm requires --tree.
    let (ok, out) = run_forge(&repo, &["build", "--out", "prop.rbxm"]);
    assert!(!ok);
    assert!(out.contains("--tree"), "{out}");

    let (ok, out) = run_forge(
        &repo,
        &["build", "--tree", "Workspace.Prop", "--out", "prop.rbxm"],
    );
    assert!(ok, "{out}");
    assert!(repo.join("prop.rbxm").is_file(), "{out}");

    // Custom --api snapshot lets newer classes build cleanly.
    fs::write(
        repo.join("custom-api.json"),
        json!({
            "classes": {
                "FutureNode": {
                    "superclass": "Folder",
                    "properties": { "Score": { "engine": "int" } }
                }
            },
            "enums": {}
        })
        .to_string(),
    )
    .unwrap();
    fs::create_dir_all(repo.join("future")).unwrap();
    fs::write(
        repo.join("future/_.toml"),
        "name = \"Future\"\nclass = \"FutureNode\"\nScore = 7\n",
    )
    .unwrap();
    let mut cfg = fs::read_to_string(repo.join("forge.toml")).unwrap();
    cfg.push_str("\n[[sync]]\nstudio = \"ReplicatedStorage.Future\"\ndisk = \"future\"\n");
    fs::write(repo.join("forge.toml"), cfg).unwrap();

    let (ok, out) = run_forge(
        &repo,
        &[
            "build",
            "--tree",
            "ReplicatedStorage.Future",
            "--api",
            "custom-api.json",
            "--out",
            "future.rbxmx",
        ],
    );
    assert!(ok, "{out}");
    let future_xml = fs::read_to_string(repo.join("future.rbxmx")).unwrap();
    assert!(future_xml.contains("FutureNode"), "{future_xml}");

    let _ = fs::remove_dir_all(&repo);
}
