//! Phase P4 API tests against a real server on an ephemeral loopback port.

use std::fs;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use aim_api::{AppState, InstanceInfo, ShellTool};
use aim_core::InstanceName;
use aim_instance::{Config, InstanceLock, ManagedRoot};
use aim_runtime::{RuntimeConfig, Supervisor};
use aim_store::Store;
use aim_workspace::{Git, Workspace};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

struct Server {
    _tmp: TempDir,
    addr: SocketAddr,
    token: String,
    origin: PathBuf,
    http: reqwest::Client,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

async fn start() -> Server {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let origin = tmp.path().join("origin");
    fs::create_dir(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    fs::write(origin.join("README.md"), "hi\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "init"]);

    let config = Config::generate(
        InstanceName::new("dev").unwrap(),
        7401,
        tmp.path().join("root"),
        vec![],
    )
    .unwrap();
    let root = ManagedRoot::create(&config).unwrap();
    let mut store = Store::create(&root.database_path()).unwrap();
    store
        .bind_instance(config.instance.id, &config.instance.name)
        .unwrap();
    drop(store);
    let lock = InstanceLock::acquire(&root).unwrap();
    let workspace = Workspace::new(
        root.clone(),
        Store::open_existing(&root.database_path()).unwrap(),
        Git::discover().unwrap(),
        lock,
    );
    let (supervisor, _) = Supervisor::start(
        Store::open_existing(&root.database_path()).unwrap(),
        root,
        RuntimeConfig {
            stop_grace: Duration::from_millis(500),
            ..RuntimeConfig::default()
        },
    )
    .unwrap();
    let shell = ShellTool {
        program: PathBuf::from("/bin/sh"),
        args: vec![],
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
    };
    let state = AppState::new(
        workspace,
        supervisor,
        config.auth.token.clone(),
        InstanceInfo {
            name: config.instance.name.clone(),
            id: config.instance.id,
            version: "test".into(),
        },
        shell,
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(aim_api::serve(
        listener,
        aim_api::router(state, None),
        async {
            let _ = rx.await;
        },
    ));
    Server {
        _tmp: tmp,
        addr,
        token: config.auth.token.expose().to_owned(),
        origin,
        http: reqwest::Client::new(),
        shutdown: Some(tx),
    }
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("http://{}/api/v1{path}", self.addr)
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        let r = self
            .http
            .get(self.url(path))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap_or(Value::Null))
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let r = self
            .http
            .post(self.url(path))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap_or(Value::Null))
    }

    /// Clones the origin as `frontend` and creates a ready task.
    async fn ready_task(&self) -> u64 {
        let (s, _) = self
            .post(
                "/repositories",
                json!({"id": "frontend", "url": self.origin.to_str().unwrap(), "frontend": true}),
            )
            .await;
        assert_eq!(s, 201);
        let (s, task) = self
            .post(
                "/tasks",
                json!({"title": "Fix login",
                       "repositories": [{"repo_id": "frontend", "base_ref": "origin/main"}]}),
            )
            .await;
        assert_eq!(s, 201, "{task}");
        assert_eq!(task["state"], "ready");
        task["id"].as_u64().unwrap()
    }

    async fn launch(&self, task: u64, key: &str) -> (u16, Value) {
        self.post(
            &format!("/tasks/{task}/runs"),
            json!({"tool": "shell", "anchor": "frontend", "idempotency_key": key,
                   "rows": 24, "cols": 80}),
        )
        .await
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(server: &Server, run: &str, token: &str) -> Ws {
    let url = format!("ws://{}/api/v1/runs/{run}/terminal", server.addr);
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    ws.send(Message::text(
        json!({"type": "auth", "token": token}).to_string(),
    ))
    .await
    .unwrap();
    ws
}

async fn recv(ws: &mut Ws) -> Option<Value> {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("timed out waiting for a message")?;
        match msg.ok()? {
            Message::Text(t) => return Some(serde_json::from_str(&t).unwrap()),
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

async fn send(ws: &mut Ws, value: Value) {
    ws.send(Message::text(value.to_string())).await.unwrap();
}

/// Reads output until the rendered text contains `needle`.
async fn read_until(ws: &mut Ws, screen: &mut String, needle: &str) {
    while !screen.contains(needle) {
        let msg = recv(ws).await.expect("connection closed");
        if msg["type"] == "output" {
            let bytes = B64.decode(msg["data"].as_str().unwrap()).unwrap();
            screen.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
}

// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn api_requires_the_instance_token() {
    let server = start().await;
    let url = server.url("/instance");

    let r = server.http.get(&url).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 401);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["error"]["code"], "unauthorized");

    let r = server
        .http
        .get(&url)
        .bearer_auth("0".repeat(64))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);

    let (status, body) = server.get("/instance").await;
    assert_eq!(status, 200);
    assert_eq!(body["name"], "dev");

    // Mutations are protected too.
    let r = server
        .http
        .post(server.url("/tasks"))
        .json(&json!({"title": "x", "repositories": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn task_lifecycle_over_http() {
    let server = start().await;
    let task = server.ready_task().await;

    let (s, body) = server.get(&format!("/tasks/{task}")).await;
    assert_eq!(s, 200);
    assert_eq!(body["members"][0]["branch"], format!("ai/task-{task}"));
    assert!(
        body["members"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with(&format!("tasks/task-{task}/frontend"))
    );

    let (s, body) = server.get(&format!("/tasks/{task}/release-plan")).await;
    assert_eq!(s, 409, "release needs a closed task: {body}");
    assert_eq!(
        server
            .post(&format!("/tasks/{task}/close"), json!({}))
            .await
            .0,
        200
    );
    let (s, plan) = server.get(&format!("/tasks/{task}/release-plan")).await;
    assert_eq!(s, 200);
    assert_eq!(plan["blocked"], false);
    let (s, body) = server
        .post(&format!("/tasks/{task}/release"), json!({}))
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["state"], "released");

    let (s, list) = server.get("/tasks").await;
    assert_eq!(s, 200);
    assert_eq!(list.as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_have_codes() {
    let server = start().await;
    let (s, body) = server.get("/tasks/999").await;
    assert_eq!(s, 404);
    assert_eq!(body["error"]["code"], "not_found");

    let (s, body) = server.get("/nope").await;
    assert_eq!(s, 404);
    assert_eq!(body["error"]["code"], "not_found");

    server.ready_task().await;
    let (s, body) = server
        .post(
            "/tasks",
            json!({"title": "t", "repositories": [{"repo_id": "frontend", "base_ref": "no-such"}]}),
        )
        .await;
    assert_eq!(s, 422, "{body}");
    assert_eq!(body["error"]["code"], "invalid_input");

    let (s, body) = server
        .post("/repositories", json!({"id": "Bad Id", "url": "x"}))
        .await;
    assert_eq!(s, 422, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn repository_id_defaults_to_the_repository_name() {
    let server = start().await;
    let url = server.origin.to_str().unwrap();

    // No ID: derived from the last path segment ("origin").
    let (s, repo) = server.post("/repositories", json!({"url": url})).await;
    assert_eq!(s, 201, "{repo}");
    assert_eq!(repo["id"], "origin");

    // Blank ID counts as absent; the derived ID now exists.
    let (s, body) = server
        .post("/repositories", json!({"id": " ", "url": url}))
        .await;
    assert_eq!(s, 409, "{body}");

    // A custom ID is still accepted.
    let (s, repo) = server
        .post("/repositories", json!({"id": "custom-name", "url": url}))
        .await;
    assert_eq!(s, 201, "{repo}");
    assert_eq!(repo["id"], "custom-name");

    // Nothing to derive from: ask for an explicit ID.
    let (s, body) = server
        .post("/repositories", json!({"url": "https://example.invalid/"}))
        .await;
    assert_eq!(s, 422, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("provide one")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_reconnect_shows_the_same_session() {
    let server = start().await;
    let task = server.ready_task().await;
    let (s, run) = server.launch(task, "key-1").await;
    assert_eq!(s, 201, "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();

    // Same idempotency key: same run, nothing new started.
    let (s, again) = server.launch(task, "key-1").await;
    assert_eq!(s, 200);
    assert_eq!(again["id"], run["id"]);
    // A task with an active run cannot be closed.
    assert_eq!(
        server
            .post(&format!("/tasks/{task}/close"), json!({}))
            .await
            .0,
        409
    );

    // First client: take control and run a command.
    let mut ws = connect(&server, &run_id, &server.token).await;
    let snap = recv(&mut ws).await.unwrap();
    assert_eq!(snap["type"], "snapshot");
    assert_eq!(snap["controller"], Value::Null);
    send(&mut ws, json!({"type": "input", "data": B64.encode("x\r")})).await;
    let err = recv(&mut ws).await.unwrap();
    assert_eq!(err["type"], "error", "input without control is refused");
    send(&mut ws, json!({"type": "take_control"})).await;
    let mut screen = String::new();
    loop {
        let msg = recv(&mut ws).await.unwrap();
        if msg["type"] == "control" {
            assert_eq!(msg["controller"], "me");
            break;
        }
    }
    let cmd = "echo marker-$((40+2))\r";
    send(&mut ws, json!({"type": "input", "data": B64.encode(cmd)})).await;
    read_until(&mut ws, &mut screen, "marker-42").await;
    drop(ws); // the browser closes

    tokio::time::sleep(Duration::from_millis(200)).await;
    let (_, rec) = server.get(&format!("/runs/{run_id}")).await;
    assert_eq!(
        rec["state"], "running",
        "closing the client does not stop the run"
    );

    // Second client: the snapshot already shows the earlier output.
    let mut ws = connect(&server, &run_id, &server.token).await;
    let snap = recv(&mut ws).await.unwrap();
    let data = B64.decode(snap["data"].as_str().unwrap()).unwrap();
    assert!(String::from_utf8_lossy(&data).contains("marker-42"));
    assert_eq!(snap["controller"], Value::Null, "control was released");

    // Stop over HTTP; the client sees the exit.
    let (s, stopped) = server
        .post(&format!("/runs/{run_id}/stop"), json!({}))
        .await;
    assert_eq!(s, 200, "{stopped}");
    assert_eq!(stopped["state"], "stopped");
    loop {
        match recv(&mut ws).await {
            Some(msg) if msg["type"] == "exited" => {
                assert_eq!(msg["outcome"]["state"], "stopped");
                break;
            }
            Some(_) => {}
            None => panic!("closed before exited"),
        }
    }
    assert_eq!(
        server
            .post(&format!("/tasks/{task}/close"), json!({}))
            .await
            .0,
        200
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_rejects_bad_tokens() {
    let server = start().await;
    let task = server.ready_task().await;
    let (_, run) = server.launch(task, "k").await;
    let run_id = run["id"].as_str().unwrap();

    let mut ws = connect(&server, run_id, "wrong").await;
    let msg = recv(&mut ws).await.unwrap();
    assert_eq!(msg["type"], "error");
    assert!(recv(&mut ws).await.is_none(), "connection is closed");

    // A first message that is not auth is also rejected.
    let url = format!("ws://{}/api/v1/runs/{run_id}/terminal", server.addr);
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    send(&mut ws, json!({"type": "take_control"})).await;
    assert_eq!(recv(&mut ws).await.unwrap()["type"], "error");
}
