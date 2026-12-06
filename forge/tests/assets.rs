//! `forge assets list` CLI integration tests for both `--from-disk` and mock Studio WebSocket modes.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use forge_core::protocol::PROTOCOL;
use serde_json::{Value as Json, json};
use tungstenite::Message;

struct MockServer {
    port: u16,
    settings: PathBuf,
    dir: PathBuf,
    child: Child,
}

impl MockServer {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{name} {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let settings = dir.join("settings.toml");
        fs::write(
            &settings,
            format!("[server]\nport = {port}\n[plugin]\nretry_ms = 100\nopen_timeout_ms = 100\n"),
        )
        .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_forge"))
            .args(["serve"])
            .env("FORGE_SETTINGS", &settings)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("forge serve runs");
        let server = Self {
            port,
            settings,
            dir,
            child,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return server;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("mock forge serve never opened port {port}");
    }

    fn studio(&self, place: u64, reply_payload: Json) -> mpsc::Receiver<Json> {
        let stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let (mut ws, _) =
            tungstenite::client(format!("ws://127.0.0.1:{}", self.port), stream).unwrap();
        let hello = json!({
            "op": "hello",
            "role": "studio",
            "protocol": PROTOCOL,
            "plugin": env!("CARGO_PKG_VERSION"),
            "session": format!("S{place}"),
            "place": place,
            "game": 9,
            "name": format!("Place{place}"),
        });
        ws.send(Message::text(hello.to_string())).unwrap();
        let welcome = ws.read().unwrap().into_text().unwrap().to_string();
        assert!(welcome.contains("welcome"), "{welcome}");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(frame) = ws.read() {
                let Ok(text) = frame.into_text() else {
                    continue;
                };
                let Ok(msg) = serde_json::from_str::<Json>(text.as_str()) else {
                    continue;
                };
                if msg["op"] != "request" {
                    continue;
                }
                let answer = json!({
                    "op": "reply",
                    "id": msg["id"],
                    "reply": reply_payload.clone(),
                });
                if ws.send(Message::text(answer.to_string())).is_err() {
                    break;
                }
                let _ = tx.send(msg["request"].clone());
            }
        });
        rx
    }

    fn forge(&self, args: &[&str], cwd: &Path) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_forge"))
            .args(args)
            .env("FORGE_SETTINGS", &self.settings)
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
}

impl Drop for MockServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn lists_assets_from_disk_and_studio() {
    let server = MockServer::new("assets-e2e");
    let repo = server.dir.join("game");
    fs::create_dir_all(repo.join("ui")).unwrap();
    fs::write(
        repo.join("forge.toml"),
        "place = 42\n\n[[sync]]\nstudio = \"StarterGui.Hud\"\ndisk = \"ui\"\n",
    )
    .unwrap();
    fs::write(
        repo.join("ui/_.toml"),
        "name = \"Hud\"\nclass = \"ScreenGui\"\n\n\
         [Icon]\nclass = \"ImageLabel\"\nImage = \"rbxassetid://111222\"\n",
    )
    .unwrap();
    fs::write(
        repo.join("ui/Hud.client.luau"),
        "local music = \"rbxassetid://333444\"\n",
    )
    .unwrap();

    // Offline scan (--from-disk) without --scripts finds only the ImageLabel reference.
    let (ok, out) = server.forge(&["assets", "list", "--from-disk", "--json"], &repo);
    assert!(ok, "{out}");
    let parsed: Json = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(parsed[0]["id"], "rbxassetid://111222");
    assert_eq!(parsed[0]["kind"], "Image");

    // Adding --scripts includes the script string literal.
    let (ok, out) = server.forge(&["assets", "list", "--from-disk", "--scripts"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("rbxassetid://111222"), "{out}");
    assert!(out.contains("rbxassetid://333444"), "{out}");
    assert!(out.contains("total: 2 unique asset(s)"), "{out}");

    // Linked Studio mode sends a scan request and aggregates references.
    let requests = server.studio(
        42,
        json!({
            "references": [
                {
                    "path": "SoundService.Ambience",
                    "class": "Sound",
                    "property": "SoundId",
                    "uri": "rbxassetid://777888"
                }
            ]
        }),
    );
    let (ok, out) = server.forge(&["assets", "list"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("rbxassetid://777888 [Audio]"), "{out}");
    let req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(req["tool"], "assets");
    assert_eq!(req["action"], "scan");
}
