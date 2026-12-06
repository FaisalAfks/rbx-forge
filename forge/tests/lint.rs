//! `forge lint` and `forge lint clear` integration tests against a mock Studio WebSocket server.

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
    fn new(name: &str, extra_settings: &str) -> Self {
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
            format!(
                "[server]\nport = {port}\n[plugin]\nretry_ms = 100\nopen_timeout_ms = 100\n{extra_settings}"
            ),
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

fn write_fake_luau_lsp(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let p = dir.join("fake-luau-lsp.cmd");
        fs::write(
            &p,
            "@echo off\necho server/Main.server.luau:2.1-2.10: LocalUnused: unused local\n",
        )
        .unwrap();
        p
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("fake-luau-lsp.sh");
        fs::write(
            &p,
            "#!/bin/sh\necho 'server/Main.server.luau:2.1-2.10: LocalUnused: unused local'\n",
        )
        .unwrap();
        let mut perms = fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&p, perms).unwrap();
        p
    }
}

#[test]
fn lint_builds_sourcemap_pushes_to_studio_and_clears() {
    let bin_dir = std::env::temp_dir().join(format!("forge-lint-bin-{}", std::process::id()));
    let _ = fs::remove_dir_all(&bin_dir);
    fs::create_dir_all(&bin_dir).unwrap();
    let fake_bin = write_fake_luau_lsp(&bin_dir);
    let escaped = fake_bin.to_string_lossy().replace('\\', "\\\\");
    let extra = format!("[lint]\nluau_lsp = \"{escaped}\"\nselene = \"no-such-selene-bin\"\n");

    let server = MockServer::new("lint-e2e", &extra);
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

    let requests = server.studio(42, json!({ "published": 1, "cleared": true }));

    let (ok, out) = server.forge(
        &["lint", "--luau-only", "--studio", "--allow-warnings"],
        &repo,
    );
    assert!(ok, "{out}");
    assert!(
        out.contains("server/Main.server.luau:2:1: Warning"),
        "{out}"
    );
    assert!(repo.join(".forge/lint-sourcemap.json").is_file());

    let pub_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(pub_req["tool"], "lint");
    assert_eq!(pub_req["action"], "publish");
    assert_eq!(
        pub_req["diagnostics"]["ServerScriptService.Server.Main"][0]["code"],
        "luau-lsp:LocalUnused"
    );

    let (ok, out) = server.forge(&["lint", "clear"], &repo);
    assert!(ok, "{out}");
    assert!(out.contains("cleared forge lint diagnostics"), "{out}");

    let clr_req = requests.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(clr_req["tool"], "lint");
    assert_eq!(clr_req["action"], "clear");

    let _ = fs::remove_dir_all(&bin_dir);
}
