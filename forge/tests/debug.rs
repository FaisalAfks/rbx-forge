//! `forge debug` CLI integration tests against a mock Studio WebSocket server.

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

    fn studio(&self, place: u64) -> mpsc::Receiver<Json> {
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
                let req = msg["request"].clone();
                let reply = match req["action"].as_str() {
                    Some("wait") => json!({
                        "stopped": { "threadId": 7, "reason": "Breakpoint" },
                        "threads": [{ "threadId": 7 }],
                        "stack": { "frames": [{ "frameId": 11, "line": 4 }] },
                        "variables": [{ "name": "count", "value": "3" }],
                    }),
                    Some("eval") => json!({ "result": "42" }),
                    _ => json!({ "ok": true }),
                };
                let answer = json!({
                    "op": "reply",
                    "id": msg["id"],
                    "reply": reply,
                });
                if ws.send(Message::text(answer.to_string())).is_err() {
                    break;
                }
                let _ = tx.send(req);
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
fn debug_break_wait_eval_and_resume() {
    let server = MockServer::new("debug-e2e");
    let repo = server.dir.join("game");
    fs::create_dir_all(repo.join("server")).unwrap();
    fs::write(
        repo.join("forge.toml"),
        "place = 42\n\n[[sync]]\nstudio = \"ServerScriptService.Server\"\ndisk = \"server\"\n",
    )
    .unwrap();
    fs::write(
        repo.join("server/_.toml"),
        "name = \"Server\"\nclass = \"Folder\"\n",
    )
    .unwrap();
    fs::write(repo.join("server/Main.server.luau"), "local x = 1\n").unwrap();

    let requests = server.studio(42);

    // Breakpoint by synced disk path resolves through the place's sourcemap.
    let (ok, out) = server.forge(
        &[
            "debug",
            "break",
            "server/Main.server.luau",
            "4",
            "--condition",
            "x == 1",
        ],
        &repo,
    );
    assert!(ok, "{out}");
    let br = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(br["action"], "break");
    assert_eq!(br["path"], json!(["ServerScriptService", "Server", "Main"]));
    assert_eq!(br["line"], 4);
    assert_eq!(br["condition"], "x == 1");

    let (ok, out) = server.forge(&["debug", "wait", "--timeout-ms", "2000"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("Breakpoint"), "{out}");
    let _ = requests.recv_timeout(Duration::from_secs(5)).unwrap();

    let (ok, out) = server.forge(&["debug", "eval", "count + 1", "--frame", "11"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("42"), "{out}");
    let ev = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(ev["expression"], "count + 1");
    assert_eq!(ev["frameId"], 11);

    let (ok, out) = server.forge(&["debug", "resume", "--step", "over"], &repo);
    assert!(ok, "{out}");
    let res = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(res["resumeType"], "StepOver");
}
