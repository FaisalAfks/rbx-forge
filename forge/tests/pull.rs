//! `forge sync pull` end to end, without Studio: the real `forge` binary as server and command, and a stand-in plugin
//! that answers the two requests with a small made-up tree (never game data). Studio's own side is checked in Studio.

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value as Json, json};
use tungstenite::Message;

/// The link protocol this forge speaks (core/src/protocol.rs).
const PROTOCOL: u32 = 3;

/// A script with CRLF line ends and no last newline: git would change those bytes without the `.gitattributes`.
const SCRIPT: &str = "local x = 1\r\nreturn x";

struct Server {
    dir: PathBuf,
    settings: PathBuf,
    port: u16,
}

impl Server {
    fn new(name: &str) -> Server {
        let dir = std::env::temp_dir().join(format!("forge pull {}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let settings = dir.join("settings.toml");
        std::fs::write(
            &settings,
            format!("[server]\nport = {port}\n[plugin]\nretry_ms = 100\nopen_timeout_ms = 100\n"),
        )
        .unwrap();
        Server {
            dir,
            settings,
            port,
        }
    }

    /// Runs forge with its output in pipes, with a deadline (see tests/link.rs).
    fn forge(&self, args: &[&str], cwd: &Path) -> (bool, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_forge"))
            .args(args)
            .current_dir(cwd)
            .env("FORGE_SETTINGS", &self.settings)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("forge runs");
        let (tx, rx) = mpsc::channel();
        for mut pipe in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = pipe.read_to_string(&mut text);
                let _ = tx.send(text);
            });
        }
        let mut text = String::new();
        for _ in 0..2 {
            text.push_str(
                &rx.recv_timeout(Duration::from_secs(60))
                    .expect("forge's output ended"),
            );
        }
        (child.wait().unwrap().success(), text)
    }

    /// A stand-in plugin on `place` that answers every request it gets, in a thread, and passes each request on.
    fn studio(&self, place: u64) -> mpsc::Receiver<Json> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let (mut ws, _) =
            tungstenite::client(format!("ws://127.0.0.1:{}", self.port), stream).unwrap();
        let hello = json!({ "op": "hello", "role": "studio", "protocol": PROTOCOL, "plugin": env!("CARGO_PKG_VERSION"),
                            "session": "S", "place": place, "game": 9, "name": "Place1" });
        ws.send(Message::text(hello.to_string())).unwrap();
        let welcome = ws.read().unwrap().into_text().unwrap().to_string();
        assert!(welcome.contains("welcome"), "{welcome}");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(frame) = ws.read() {
                let Ok(text) = frame.into_text() else {
                    continue;
                };
                let Ok(message) = serde_json::from_str::<Json>(text.as_str()) else {
                    continue;
                };
                if message["op"] != "request" {
                    continue;
                }
                let request = message["request"].clone();
                let reply = match request["action"].as_str() {
                    Some("classes") => classes(),
                    Some("drafts") => json!({ "drafts": [["StarterGui.Hud.Main"]] }),
                    // The copy differs in one value, so the check has something to report.
                    Some("check") => {
                        let mut copy = tree();
                        copy["trees"][0]["tree"]["properties"]["Size"]["value"] =
                            json!([0, 341, 0, 66]);
                        copy
                    }
                    _ => tree(),
                };
                let answer = json!({ "op": "reply", "id": message["id"], "reply": reply });
                if ws.send(Message::text(answer.to_string())).is_err() {
                    break;
                }
                let _ = tx.send(request);
            }
        });
        rx
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.forge(&["stop"], &self.dir.clone());
    }
}

fn prop(name: &str, owner: &str, engine: &str, read: bool, write: bool) -> Json {
    json!({ "name": name, "owner": owner, "engine": engine, "serialized": true, "read": read, "write": write,
            "deprecated": false })
}

/// Studio's reflection data for the two classes in the tree, with one property plugins can't write.
fn classes() -> Json {
    json!({ "classes": {
        "Frame": [prop("Name", "Instance", "string", true, true), prop("Size", "GuiObject", "UDim2", true, true)],
        "ModuleScript": [prop("Name", "Instance", "string", true, true),
                         prop("RunContext", "BaseScript", "Enum", true, false)],
    } })
}

fn tree() -> Json {
    json!({ "trees": [ { "ms": 3, "tree": {
        "id": 1, "class": "Frame", "name": "Hud",
        "properties": { "Size": { "type": "UDim2", "value": [0, 340, 0, 66] } }, "attributes": [], "tags": [],
        "children": [ { "id": 2, "class": "ModuleScript", "name": "Main", "properties": [], "attributes": [],
                        "tags": [], "source": SCRIPT } ]
    }, "drafts": ["StarterGui.Hud.Main"] } ] })
}

fn game_repo(server: &Server) -> PathBuf {
    let repo = server.dir.join("game");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(
        repo.join("forge.toml"),
        "place = 42\n\n[[sync]]\nstudio = \"StarterGui.Hud\"\ndisk = \"ui/hud\"\n",
    )
    .unwrap();
    repo
}

#[test]
fn pull_writes_the_tree_and_a_second_pull_changes_nothing() {
    let server = Server::new("twice");
    let repo = game_repo(&server);
    assert!(server.forge(&["status"], &repo).0);
    let requests = server.studio(42);

    let (ok, out) = server.forge(&["sync", "pull"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("StarterGui.Hud -> ui"), "{out}");
    assert!(
        out.contains("2 instances; 3 written, 0 removed, 0 unchanged"),
        "{out}"
    );
    assert!(
        out.contains("BaseScript.RunContext (Enum)"),
        "the unwritable property is reported: {out}"
    );
    assert!(out.contains("1 scripts have an uncommitted draft"), "{out}");
    assert!(out.contains("  StarterGui.Hud.Main"), "{out}");

    let classes_request = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(classes_request["trees"], json!([["StarterGui", "Hud"]]));
    let read_request = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        read_request["properties"]["Frame"],
        json!({ "Size": "UDim2" })
    );
    assert_eq!(read_request["classes"], json!(["Frame", "ModuleScript"]));

    let hud = repo.join("ui").join("hud");
    let props = std::fs::read_to_string(hud.join("_.toml")).unwrap();
    assert!(props.contains("class = \"Frame\""), "{props}");
    assert!(props.contains("Size = [0, 340, 0, 66]"), "{props}");
    assert_eq!(
        std::fs::read(hud.join("Main.luau")).unwrap(),
        SCRIPT.as_bytes()
    );
    assert!(hud.join(".gitattributes").exists());

    let (ok, out) = server.forge(&["sync", "pull"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("0 written, 0 removed, 3 unchanged"), "{out}");
}

#[test]
fn pull_says_when_no_studio_has_the_place() {
    let server = Server::new("nostudio");
    let repo = game_repo(&server);
    let (ok, out) = server.forge(&["sync", "pull"], &repo);
    assert!(!ok);
    assert!(out.contains("no Studio with place 42"), "{out}");
}

#[test]
fn pulled_scripts_keep_their_bytes_through_git_with_autocrlf() {
    let server = Server::new("git");
    let repo = game_repo(&server);
    let git = |dir: &Path, args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "core.autocrlf=true",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
            ])
            .args(args)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    if !git(&repo, &["init", "-q"]) {
        return; // no git on this system
    }
    // The usual game repo setting, which the synced folder's own .gitattributes must win against.
    std::fs::write(repo.join(".gitattributes"), "* text=auto\n").unwrap();
    assert!(server.forge(&["status"], &repo).0);
    let _requests = server.studio(42);
    let (ok, out) = server.forge(&["sync", "pull"], &repo);
    assert!(ok, "{out}");
    assert!(git(&repo, &["add", "."]));
    assert!(git(&repo, &["commit", "-qm", "pull"]));

    let clone = server.dir.join("clone");
    let cloned = Command::new("git")
        .args(["-c", "core.autocrlf=true", "clone", "-q"])
        .arg(&repo)
        .arg(&clone)
        .output()
        .unwrap();
    assert!(
        cloned.status.success(),
        "{}",
        String::from_utf8_lossy(&cloned.stderr)
    );
    let script = std::fs::read(clone.join("ui").join("hud").join("Main.luau")).unwrap();
    assert_eq!(script, SCRIPT.as_bytes(), "git changed the script's bytes");
    let props = std::fs::read(clone.join("ui").join("hud").join("_.toml")).unwrap();
    assert_eq!(
        props,
        std::fs::read(repo.join("ui").join("hud").join("_.toml")).unwrap()
    );
}

#[test]
fn sync_status_lists_drafts() {
    let server = Server::new("status");
    let repo = game_repo(&server);
    assert!(server.forge(&["status"], &repo).0);
    let _requests = server.studio(42);
    let (ok, out) = server.forge(&["sync", "status"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("place 42: linked to Studio"), "{out}");
    assert!(
        out.contains("StarterGui.Hud -> ui/hud: 1 scripts with a draft"),
        "{out}"
    );
    assert!(out.contains("  StarterGui.Hud.Main"), "{out}");
}

#[test]
fn diff_shows_what_changed_on_disk() {
    let server = Server::new("diff");
    let repo = game_repo(&server);
    assert!(server.forge(&["status"], &repo).0);
    let _requests = server.studio(42);
    let (ok, out) = server.forge(&["sync", "diff"], &repo);
    assert!(ok, "{out}");
    assert!(
        out.contains("StarterGui.Hud -> ui/hud: not pulled yet"),
        "{out}"
    );

    assert!(server.forge(&["sync", "pull"], &repo).0);
    let (ok, out) = server.forge(&["sync", "diff"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("disk and Studio match"), "{out}");

    let props = repo.join("ui").join("hud").join("_.toml");
    let text = std::fs::read_to_string(&props)
        .unwrap()
        .replace("[0, 340, 0, 66]", "[0, 100, 0, 66]");
    std::fs::write(&props, text).unwrap();
    std::fs::write(repo.join("ui").join("hud").join("Main.luau"), "return 2").unwrap();
    let (ok, out) = server.forge(&["sync", "diff"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("2 differences, disk -> Studio"), "{out}");
    assert!(
        out.contains("  ~ (top) Size: [0, 100, 0, 66] -> [0, 340, 0, 66]"),
        "{out}"
    );
    assert!(out.contains("  ~ Main script: +2 -1 lines"), "{out}");
}

#[test]
fn check_reports_each_value_the_copy_lost() {
    let server = Server::new("check");
    let repo = game_repo(&server);
    assert!(server.forge(&["status"], &repo).0);
    let requests = server.studio(42);
    let (ok, out) = server.forge(&["sync", "check", "StarterGui.Hud"], &repo);
    assert!(!ok, "a difference fails the check: {out}");
    assert!(
        out.contains("StarterGui.Hud: 2 instances, 1 differences"),
        "{out}"
    );
    assert!(
        out.contains("  ~ (top) Size: [0, 340, 0, 66] -> [0, 341, 0, 66]"),
        "{out}"
    );
    let check = requests.iter().find(|r| r["action"] == "check").unwrap();
    assert_eq!(check["copies"][0]["class"], "Frame");
    assert_eq!(check["copies"][0]["children"][0]["source"], SCRIPT);

    let (ok, out) = server.forge(&["sync", "check", "Nope"], &repo);
    assert!(!ok);
    assert!(out.contains("forge.toml has no tree Nope"), "{out}");
}

impl Server {
    /// A stand-in plugin on `place` returning a custom tree list per `read` and custom drafts per `drafts`.
    fn studio_with(
        &self,
        place: u64,
        trees_reply: Json,
        drafts_reply: Json,
    ) -> mpsc::Receiver<Json> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let (mut ws, _) =
            tungstenite::client(format!("ws://127.0.0.1:{}", self.port), stream).unwrap();
        let hello = json!({ "op": "hello", "role": "studio", "protocol": PROTOCOL, "plugin": env!("CARGO_PKG_VERSION"),
                            "session": format!("S{place}"), "place": place, "game": 9, "name": format!("Place{place}") });
        ws.send(Message::text(hello.to_string())).unwrap();
        let welcome = ws.read().unwrap().into_text().unwrap().to_string();
        assert!(welcome.contains("welcome"), "{welcome}");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(frame) = ws.read() {
                let Ok(text) = frame.into_text() else {
                    continue;
                };
                let Ok(message) = serde_json::from_str::<Json>(text.as_str()) else {
                    continue;
                };
                if message["op"] != "request" {
                    continue;
                }
                let request = message["request"].clone();
                let reply = match request["action"].as_str() {
                    Some("classes") => json!({ "classes": {
                        "Folder": [prop("Name", "Instance", "string", true, true)],
                        "Frame": [prop("Name", "Instance", "string", true, true), prop("Size", "GuiObject", "UDim2", true, true)],
                        "Lighting": [prop("Name", "Instance", "string", true, true), prop("ClockTime", "Lighting", "float", true, true)],
                        "ModuleScript": [prop("Name", "Instance", "string", true, true),
                                         prop("RunContext", "BaseScript", "Enum", true, false)],
                    } }),
                    Some("drafts") => drafts_reply.clone(),
                    Some("push") => json!({ "result": "applied" }),
                    _ => trees_reply.clone(),
                };
                let answer = json!({ "op": "reply", "id": message["id"], "reply": reply });
                if ws.send(Message::text(answer.to_string())).is_err() {
                    break;
                }
                let _ = tx.send(request);
            }
        });
        rx
    }
}

fn two_trees(label: &str) -> Json {
    json!({ "trees": [
        { "ms": 1, "tree": {
            "id": 1, "class": "Folder", "name": "Shared", "properties": {}, "attributes": [], "tags": [],
            "children": [{ "id": 2, "class": "ModuleScript", "name": "Util", "properties": [], "attributes": [],
                           "tags": [], "source": "return 1\n" }]
        }, "drafts": [] },
        { "ms": 1, "tree": {
            "id": 3, "class": "Frame", "name": "Hud",
            "properties": { "Size": { "type": "UDim2", "value": [0, 100, 0, 50] } }, "attributes": [], "tags": [],
            "children": [{ "id": 4, "class": "ModuleScript", "name": "Main", "properties": [], "attributes": [],
                           "tags": [], "source": format!("return {label:?}\n") }]
        }, "drafts": [] }
    ] })
}

#[test]
fn multi_place_pull_status_and_push_backup_scope_by_place() {
    let server = Server::new("multi");
    let repo = server.dir.join("multi");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(
        repo.join("forge.toml"),
        r#"
[places]
hub = 42
mission = 43
draft = 0

[[sync]]
studio = "ReplicatedStorage.Shared"
disk = "shared"

[[sync]]
studio = "StarterGui.Hud"
disk = "places/hub/hud"
places = ["hub"]

[[sync]]
studio = "StarterGui.Hud"
disk = "places/mission/hud"
places = ["mission"]
"#,
    )
    .unwrap();

    // Omitting --place fails on pull/diff/push/check; id 0 fails on Studio commands.
    for cmd in ["pull", "diff", "push", "check"] {
        let (ok, out) = server.forge(&["sync", cmd], &repo);
        assert!(!ok, "{cmd}: {out}");
        assert!(
            out.contains("hub") && out.contains("mission"),
            "{cmd}: {out}"
        );

        let (ok, out) = server.forge(&["sync", cmd, "--place", "draft"], &repo);
        assert!(!ok, "{cmd} draft: {out}");
        assert!(
            out.contains("id 0") && out.contains("Studio"),
            "{cmd}: {out}"
        );
    }

    assert!(server.forge(&["status"], &repo).0);
    let _hub = server.studio_with(42, two_trees("hub"), json!({ "drafts": [[], []] }));
    let _mission = server.studio_with(
        43,
        two_trees("mission"),
        json!({ "drafts": [[], ["StarterGui.Hud.Main"]] }),
    );

    // Pull each place independently; shared + place-specific folders land cleanly.
    let (ok, out) = server.forge(&["sync", "pull", "--place", "hub"], &repo);
    assert!(ok, "{out}");
    assert_eq!(
        std::fs::read_to_string(repo.join("places/hub/hud/Main.luau")).unwrap(),
        "return \"hub\"\n"
    );
    assert!(!repo.join("places/mission/hud/Main.luau").exists());

    let (ok, out) = server.forge(&["sync", "pull", "--place", "mission"], &repo);
    assert!(ok, "{out}");
    assert_eq!(
        std::fs::read_to_string(repo.join("places/mission/hud/Main.luau")).unwrap(),
        "return \"mission\"\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("shared/Util.luau")).unwrap(),
        "return 1\n"
    );

    // sync status without --place reports every place, including place 0.
    let (ok, out) = server.forge(&["sync", "status"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("draft (place 0): no place id set"), "{out}");
    assert!(out.contains("hub (place 42): linked to Studio"), "{out}");
    assert!(
        out.contains("mission (place 43): linked to Studio"),
        "{out}"
    );
    assert!(out.contains("StarterGui.Hud.Main"), "{out}");

    // push scopes backup under .forge/backup/<place>-<time>/.
    std::fs::write(repo.join("places/hub/hud/Main.luau"), "return \"edited\"\n").unwrap();
    let (ok, out) = server.forge(&["sync", "push", "--place", "hub"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("applied in Studio"), "{out}");
    let backups: Vec<String> = std::fs::read_dir(repo.join(".forge/backup"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        backups.iter().any(|name| name.starts_with("hub-")),
        "{backups:?}"
    );
}

#[test]
fn diff_and_push_create_a_tree_missing_from_studio() {
    let server = Server::new("missing-tree");
    let repo = game_repo(&server);
    let hud = repo.join("ui").join("hud");
    std::fs::create_dir_all(&hud).unwrap();
    std::fs::write(
        hud.join("_.toml"),
        "class = \"Frame\"\nname = \"Hud\"\nSize = [0, 340, 0, 66]\n",
    )
    .unwrap();
    std::fs::write(hud.join("Main.luau"), "return 1\n").unwrap();

    assert!(server.forge(&["status"], &repo).0);
    let requests = server.studio_with(
        42,
        json!({ "trees": [ { "missing": true, "ms": 1, "drafts": [] } ] }),
        json!({ "drafts": [[]] }),
    );

    let (ok, out) = server.forge(&["sync", "diff"], &repo);
    assert!(ok, "{out}");
    assert!(
        out.contains("- (top) (Frame, 1 inside): on disk only"),
        "{out}"
    );
    let classes_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(classes_req["allowMissing"], true);
    assert!(
        classes_req["extraClasses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "Frame"),
        "{classes_req}"
    );
    let _read_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();

    let (ok, out) = server.forge(&["sync", "push"], &repo);
    assert!(ok, "{out}");
    assert!(
        out.contains("0 changed, 2 added, 0 removed, 0 moved"),
        "{out}"
    );
    assert!(out.contains("+ (top) (Frame, 1 inside): added"), "{out}");
    assert!(out.contains("applied in Studio"), "{out}");

    // Drain classes + read + push requests and inspect the push payload.
    let _ = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    let _ = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    let push_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(push_req["action"], "push");
    let op = &push_req["pushTrees"][0]["ops"][0];
    assert_eq!(op["op"], "add");
    assert_eq!(op["parentPath"], json!(["StarterGui"]));
    assert_eq!(op["tree"]["name"], "Hud");
    assert_eq!(op["tree"]["class"], "Frame");
}

#[test]
fn service_properties_pull_diff_push_and_check() {
    let server = Server::new("service-props");
    let repo = server.dir.join("game");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(
        repo.join("forge.toml"),
        "place = 42\n\n[[sync]]\nstudio = \"Lighting\"\ndisk = \"services/lighting\"\nkind = \"service\"\n",
    )
    .unwrap();

    assert!(server.forge(&["status"], &repo).0);
    let requests = server.studio_with(
        42,
        json!({ "trees": [ { "ms": 1, "tree": {
            "id": 1, "class": "Lighting", "name": "Lighting",
            "properties": { "ClockTime": { "type": "float", "value": 16.5 } },
            "attributes": {}, "tags": [], "children": []
        }, "drafts": [] } ] }),
        json!({ "drafts": [[]] }),
    );

    let (ok, out) = server.forge(&["sync", "pull"], &repo);
    assert!(ok, "{out}");
    let lighting_dir = repo.join("services/lighting");
    let toml_text = std::fs::read_to_string(lighting_dir.join("_.toml")).unwrap();
    assert!(toml_text.contains("class = \"Lighting\""), "{toml_text}");
    assert!(toml_text.contains("ClockTime = 16.5"), "{toml_text}");

    let classes_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(classes_req["shallow"], json!([true]));
    let read_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(read_req["shallow"], json!([true]));

    // Edit ClockTime on disk -> diff + push + check.
    std::fs::write(
        lighting_dir.join("_.toml"),
        toml_text.replace("ClockTime = 16.5", "ClockTime = 14"),
    )
    .unwrap();
    let (ok, out) = server.forge(&["sync", "diff"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("ClockTime: 14 -> 16.5"), "{out}");
    let _ = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    let _ = requests.recv_timeout(Duration::from_secs(5)).unwrap();

    let (ok, out) = server.forge(&["sync", "push"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("ClockTime: 16.5 -> 14"), "{out}");
    assert!(out.contains("applied in Studio"), "{out}");
    let _ = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    let _ = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    let push_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(push_req["pushTrees"][0]["ops"][0]["op"], "set");
    assert_eq!(push_req["pushTrees"][0]["ops"][0]["name"], "ClockTime");
    assert_eq!(push_req["pushTrees"][0]["ops"][0]["value"], 14.0);

    // Reject child scripts in a service properties folder.
    std::fs::write(lighting_dir.join("Extra.luau"), "return 1\n").unwrap();
    let (ok, out) = server.forge(&["sync", "diff"], &repo);
    assert!(!ok);
    assert!(out.contains("a service entry holds only `_.toml`"), "{out}");
}
