//! `forge ui shot` end-to-end against a mock Studio WebSocket server: checks the request payload and the PNG
//! written to disk.

use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use base64::Engine;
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

    fn forge(&self, args: &[&str], cwd: &std::path::Path) -> (bool, String) {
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
fn captures_ui_at_preset_size_and_writes_png() {
    let server = MockServer::new("ui-shot");
    let repo = server.dir.join("game");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("forge.toml"), "place = 42\n").unwrap();

    // 2x1 RGBA pixel buffer returned by the stand-in plugin.
    let rgba = vec![10u8, 20, 30, 255, 40, 50, 60, 255];
    let b64 = base64::engine::general_purpose::STANDARD.encode(&rgba);
    let requests = server.studio(42, json!({ "width": 2, "height": 1, "rgba": b64 }));

    let out_file = repo.join("hud-phone.png");
    let (ok, out) = server.forge(
        &[
            "ui",
            "shot",
            "StarterGui.Hud",
            "--size",
            "phone",
            "--backdrop",
            "#112233",
            "--out",
            out_file.to_str().unwrap(),
        ],
        &repo,
    );
    assert!(ok, "{out}");
    assert!(out.contains("hud-phone.png"), "{out}");

    let req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(req["tool"], "ui");
    assert_eq!(req["action"], "shot");
    assert_eq!(req["path"], json!(["StarterGui", "Hud"]));
    assert_eq!(req["width"], 844);
    assert_eq!(req["height"], 390);

    let png_bytes = fs::read(&out_file).unwrap();
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
}
