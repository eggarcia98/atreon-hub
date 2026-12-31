//! Phase P4 API tests against a real server on an ephemeral loopback port.

use std::fs;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use atreon_adapters::{ClaudeCode, Codex, OpenCode, Shell};
use atreon_api::{AgentCli, AppState, InstanceInfo, Tools};
use atreon_core::InstanceName;
use atreon_devices::fake::Fake;
use atreon_instance::{Config, InstanceLock, ManagedRoot};
use atreon_runtime::{RuntimeConfig, Supervisor};
use atreon_store::Store;
use atreon_workspace::{Git, Workspace};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

struct Server {
    tmp: TempDir,
    tools: Tools,
    addr: SocketAddr,
    /// The room docs site.
    docs: SocketAddr,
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

/// Retries detection while a freshly written fake executable is briefly
/// "text file busy": a test running in parallel may fork while the file is
/// still open for writing, and the child holds it until it execs.
fn detect_retrying<T>(detect: impl Fn() -> Result<T, atreon_adapters::AdapterError>) -> T {
    for _ in 0..50 {
        match detect() {
            Ok(tool) => return tool,
            Err(atreon_adapters::AdapterError::Run { source, .. })
                if source.kind() == std::io::ErrorKind::ExecutableFileBusy =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("{e}"),
        }
    }
    panic!("fake tool stayed busy");
}

/// A stand-in for Claude Code: answers `--version`, then shows its arguments,
/// working directory and selected environment, and waits for input.
fn fake_claude(dir: &Path) -> ClaudeCode {
    let home = dir.join("claude-home");
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
    let script = bin.join("claude");
    fs::write(
        &script,
        "#!/bin/sh\n\
         if [ \"$1\" = --version ]; then echo '2.1.332 (Claude Code)'; exit 0; fi\n\
         printf 'FAKE-CLAUDE ARGS:%s|\\n' \"$*\"\n\
         printf 'CWD:%s|\\n' \"$(pwd)\"\n\
         printf 'AUTOUPDATER:%s|\\n' \"$DISABLE_AUTOUPDATER\"\n\
         printf 'AIMCONFIG:%s|\\n' \"$ATREON_CONFIG\"\n\
         read line\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    detect_retrying(|| ClaudeCode::detect(&home))
}

/// A stand-in for the Codex CLI: answers `--version` and `login status`,
/// then shows its arguments, working directory and selected environment.
fn fake_codex(dir: &Path) -> Codex {
    let home = dir.join("codex-home");
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let script = bin.join("codex");
    // Like Codex, a new conversation records a session file whose first
    // line names its ID and working directory.
    let sessions = home.join(".codex/sessions");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
         if [ \"$1\" = --version ]; then echo 'codex-cli 0.172.0'; exit 0; fi\n\
         if [ \"$1 $2\" = 'login status' ]; then exit 0; fi\n\
         if [ \"$1\" != resume ]; then\n\
           d={sessions}/$(date -u +%Y/%m/%d); mkdir -p $d\n\
           printf '{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{CODEX_ID}\",\"timestamp\":\"%s\",\"cwd\":\"%s\"}}}}\\n' \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\" \"$(pwd)\" > $d/rollout-test-{CODEX_ID}.jsonl\n\
         fi\n\
         for a in \"$@\"; do printf 'ARG[%s]\\n' \"$a\"; done\n\
         printf 'CWD:%s|\\n' \"$(pwd)\"\n\
         printf 'AIMCONFIG:%s|\\n' \"$ATREON_CONFIG\"\n\
         read line\n",
            sessions = sessions.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    detect_retrying(|| Codex::detect(&home))
}

/// The conversation ID the fake Codex records.
const CODEX_ID: &str = "01a22f6a-a85f-7a20-af57-7a62e4f3d7ca";

/// The conversation ID the fake OpenCode reports.
const OPENCODE_ID: &str = "ses_dcfb5d021ffeVS3gzFmVaYE9Yd";

/// A stand-in for OpenCode: answers `--version`, then shows its arguments.
fn fake_opencode(dir: &Path) -> OpenCode {
    let home = dir.join("opencode-home");
    let bin = home.join(".opencode/bin");
    fs::create_dir_all(&bin).unwrap();
    let script = bin.join("opencode");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
         if [ \"$1\" = --version ]; then echo '1.19.6'; exit 0; fi\n\
         if [ \"$1 $2\" = 'session list' ]; then\n\
           [ -e .opencode-session ] && printf '[{{\"id\":\"{OPENCODE_ID}\",\"created\":%s,\"directory\":\"%s\"}}]' \"$(cat .opencode-session)\" \"$(pwd)\" || echo '[]'\n\
           exit 0\n\
         fi\n\
         [ \"$1\" = --session ] || date +%s%3N > .opencode-session\n\
         for a in \"$@\"; do printf 'ARG[%s]\\n' \"$a\"; done\n\
         printf 'AIMCONFIG:%s|\\n' \"$ATREON_CONFIG\"\n\
         read line\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    detect_retrying(|| OpenCode::detect(&home))
}

async fn start() -> Server {
    start_with(Fake::default()).await
}

/// A server whose device simulator uses `browser`.
async fn start_with(browser: Fake) -> Server {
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
    let tools = Tools {
        shell: Shell {
            program: PathBuf::from("/bin/sh"),
            args: vec![],
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        },
        claude: Ok(fake_claude(tmp.path())),
        codex: Ok(fake_codex(tmp.path())),
        opencode: Ok(fake_opencode(tmp.path())),
        agent_cli: Some(AgentCli {
            program: PathBuf::from("/opt/aim/bin/atreon"),
            config: PathBuf::from("/etc/aim/dev.toml"),
        }),
        home: tmp.path().join("skills-home"),
        config_home: None,
        browser: Arc::new(browser.clone()),
    };
    let state = AppState::new(
        workspace,
        supervisor,
        config.auth.token.clone(),
        InstanceInfo {
            name: config.instance.name.clone(),
            id: config.instance.id,
            version: "test".into(),
            docs_url: None,
            commit: None,
            dirty: false,
            update: atreon_api::UpdateChannel::Unavailable("not in tests".into()),
        },
        tools.clone(),
    );
    atreon_api::spawn_session_linker(state.clone());

    let docs_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let docs = docs_listener.local_addr().unwrap();
    tokio::spawn(atreon_api::serve(
        docs_listener,
        atreon_api::docs_router(state.clone()),
        std::future::pending(),
    ));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(atreon_api::serve(
        listener,
        atreon_api::router(state, None),
        async {
            let _ = rx.await;
        },
    ));
    Server {
        tools,
        tmp,
        addr,
        docs,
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

    async fn delete(&self, path: &str, body: Value) -> (u16, Value) {
        let r = self
            .http
            .delete(self.url(path))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap_or(Value::Null))
    }

    async fn put(&self, path: &str, body: Value) -> (u16, Value) {
        let r = self
            .http
            .put(self.url(path))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap_or(Value::Null))
    }

    /// Clones the origin as `frontend` and creates a ready room.
    async fn ready_room(&self) -> u64 {
        let (s, _) = self
            .post(
                "/repositories",
                json!({"id": "frontend", "url": self.origin.to_str().unwrap(), "frontend": true}),
            )
            .await;
        assert_eq!(s, 201);
        let (s, room) = self
            .post(
                "/rooms",
                json!({"title": "Fix login",
                       "repositories": [{"repo_id": "frontend", "base_ref": "origin/main"}]}),
            )
            .await;
        assert_eq!(s, 201, "{room}");
        assert_eq!(room["state"], "ready");
        room["id"].as_u64().unwrap()
    }

    async fn launch(&self, room: u64, key: &str) -> (u16, Value) {
        self.post(
            &format!("/rooms/{room}/runs"),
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
        .post(server.url("/rooms"))
        .json(&json!({"title": "x", "repositories": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn instructions_round_trip_independently_and_restore_defaults() {
    let server = start().await;
    let (_, settings) = server.get("/settings").await;
    let default = settings["default_instructions"].as_str().unwrap();
    assert!(default.contains("{atreon} plan show"));
    assert!(default.contains("{atreon} finding add"));
    assert!(settings["agent_instructions"].is_null());
    let path = "/settings/instructions";
    let custom = "Review {room} in {repositories}.\nUse {atreon}.";
    let (status, saved) = server
        .put(path, json!({"agent_instructions": custom}))
        .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["agent_instructions"], custom);
    let (status, updated) = server
        .put("/settings", json!({"show_sessions": false}))
        .await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["agent_instructions"], custom);
    for invalid in ["  \n".into(), "x\0y".into(), "é".repeat(6145)] {
        let (status, body) = server
            .put(path, json!({"agent_instructions": invalid}))
            .await;
        assert_eq!(status, 422, "{body}");
    }
    let (_, settings) = server.get("/settings").await;
    assert_eq!(settings["agent_instructions"], custom);
    let (status, restored) = server
        .put(path, json!({"agent_instructions": default}))
        .await;
    assert_eq!(status, 200, "{restored}");
    assert!(restored["agent_instructions"].is_null());
    assert_eq!(restored["show_sessions"], false);
    assert_eq!(restored["default_instructions"], default);
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_skill_updates_both_copies_and_survives_startup() {
    let server = start().await;
    let path = "/settings/instructions";
    let (_, settings) = server.get("/settings").await;
    let default = settings["default_plan_skill"].as_str().unwrap();
    assert!(default.contains("`{atreon} scripts show`"));
    assert!(default.contains("`{atreon} scripts status`"));
    assert!(default.contains("## Findings"));
    assert!(!default.contains("{room}"));
    assert!(!default.contains("{repositories}"));
    assert!(settings["plan_skill"].is_null());
    let launch = "Launch {room}";
    server
        .put(path, json!({"agent_instructions": launch}))
        .await;
    let custom = "Read {atreon} plan show. Keep {room} literal.";
    let (status, saved) = server.put(path, json!({"plan_skill": custom})).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["agent_instructions"], launch);
    assert_eq!(saved["plan_skill"], custom);
    let copies = [".claude", ".agents"].map(|folder| {
        server
            .tools
            .home
            .join(folder)
            .join("skills/atreon-plan/SKILL.md")
    });
    for file in &copies {
        let body = fs::read_to_string(file).unwrap();
        assert!(body.contains("Read /opt/aim/bin/atreon plan show. Keep {room} literal."));
        assert!(!body.contains("scripts status"));
        assert!(!body.contains("finding add --type"));
    }
    let (_, updated) = server
        .put("/settings", json!({"show_sessions": false}))
        .await;
    assert_eq!(updated["plan_skill"], custom);
    let mut tools = server.tools.clone();
    tools.agent_cli.as_mut().unwrap().program = "/new/bin/atreon".into();
    let dirs = atreon_api::sync_plan_skill(&tools, &server.tmp.path().join("root/data")).unwrap();
    assert_eq!(dirs.len(), 2);
    for file in &copies {
        assert!(
            fs::read_to_string(file)
                .unwrap()
                .contains("Read /new/bin/atreon plan show.")
        );
    }
    let (status, restored) = server.put(path, json!({"plan_skill": default})).await;
    assert_eq!(status, 200, "{restored}");
    assert!(restored["plan_skill"].is_null());
    assert_eq!(restored["agent_instructions"], launch);
    assert_eq!(restored["show_sessions"], false);
    for file in copies {
        assert!(
            fs::read_to_string(file)
                .unwrap()
                .ends_with(&atreon_findings::plan_skill_body(Path::new(
                    "/opt/aim/bin/atreon"
                )))
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_skill_respects_user_owned_files_and_rejects_invalid_updates() {
    let server = start().await;
    let path = "/settings/instructions";
    let home = &server.tools.home;
    let skill = home.join(".agents/skills/atreon-plan/SKILL.md");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(&skill, "My own instructions").unwrap();
    for invalid in ["  ", "x\0y"] {
        let (status, _) = server.put(path, json!({"plan_skill": invalid})).await;
        assert_eq!(status, 422);
    }
    let (status, error) = server.put(path, json!({"plan_skill": "New rules"})).await;
    assert_eq!(status, 409, "{error}");
    assert_eq!(fs::read_to_string(skill).unwrap(), "My own instructions");
    assert!(!home.join(".claude/skills/atreon-plan").exists());
    let (_, settings) = server.get("/settings").await;
    assert!(settings["plan_skill"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_override_the_room_docs_link() {
    let server = start().await;

    let (status, body) = server.get("/settings").await;
    assert_eq!(status, 200);
    assert_eq!(body["show_sessions"], true);
    assert!(body["docs_url"].is_null());
    assert!(body["docs_default_url"].is_null());

    let (status, body) = server
        .put(
            "/settings",
            json!({"docs_url": "javascript:alert(1)", "show_sessions": true}),
        )
        .await;
    assert_eq!(status, 422, "{body}");

    let (status, body) = server
        .put(
            "/settings",
            json!({"docs_url": " https://rooms.example.com/ ", "show_sessions": false}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["docs_url"], "https://rooms.example.com");
    assert_eq!(body["show_sessions"], false);
    let (_, instance) = server.get("/instance").await;
    assert_eq!(instance["docs_url"], "https://rooms.example.com");

    // Empty goes back to the config's address (none here).
    let (status, _) = server
        .put("/settings", json!({"docs_url": "", "show_sessions": true}))
        .await;
    assert_eq!(status, 200);
    let (_, instance) = server.get("/instance").await;
    assert!(instance["docs_url"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn room_lifecycle_over_http() {
    let server = start().await;
    let room = server.ready_room().await;

    let (s, body) = server.get(&format!("/rooms/{room}")).await;
    assert_eq!(s, 200);
    assert_eq!(body["members"][0]["branch"], "feat/fix-login");
    assert!(
        body["members"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with(&"rooms/fix-login/frontend")
    );

    let (s, body) = server.get(&format!("/rooms/{room}/release-plan")).await;
    assert_eq!(s, 409, "release needs a closed room: {body}");
    assert_eq!(
        server
            .post(&format!("/rooms/{room}/close"), json!({}))
            .await
            .0,
        200
    );
    let (s, plan) = server.get(&format!("/rooms/{room}/release-plan")).await;
    assert_eq!(s, 200);
    assert_eq!(plan["blocked"], false);
    let (s, body) = server
        .post(&format!("/rooms/{room}/release"), json!({}))
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["state"], "released");

    let (s, list) = server.get("/rooms").await;
    assert_eq!(s, 200);
    assert_eq!(list.as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn room_docs_site_is_read_only_and_safe() {
    use atreon_findings::{Item, ItemStatus, LogKind, PlanOp, RoomFiles};

    let server = start().await;
    let room = server.ready_room().await;
    let files = RoomFiles::new(
        atreon_core::RoomId::new(room).unwrap(),
        server.tmp.path().join("root/rooms/fix-login/.atreon"),
    );
    files
        .apply_plan(
            vec![
                PlanOp::Overview {
                    summary: Some("Fix the <script>alert(1)</script> login.".into()),
                    budget_hours: Some(Some(4.0)),
                    assumptions: None,
                    scope_in: Some(vec!["Login form".into()]),
                    scope_out: None,
                },
                PlanOp::AddItem(Item {
                    id: "T1".into(),
                    parent: None,
                    title: "Validate input".into(),
                    status: ItemStatus::Done,
                    estimate_hours: Some(1.0),
                    labels: vec![],
                    files: vec!["frontend:src/login.ts".into()],
                    body: "[x](javascript:alert(1))".into(),
                    checks: vec![],
                }),
                PlanOp::UpdateItem {
                    id: "T1".into(),
                    title: None,
                    status: Some(ItemStatus::Blocked),
                    estimate_hours: None,
                    labels: None,
                    files: None,
                    body: None,
                    note: Some("Waiting for the API".into()),
                },
                PlanOp::Log {
                    kind: LogKind::Decision,
                    item: Some("T1".into()),
                    title: "Use zod".into(),
                    body: String::new(),
                },
            ],
            "agent:claude",
        )
        .unwrap();

    let http = reqwest::Client::new();
    let get = |path: &str| http.get(format!("http://{}{path}", server.docs)).send();

    let r = get("/").await.unwrap();
    assert_eq!(r.status(), 200);
    let csp = r.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(csp.starts_with("default-src 'none'"), "{csp}");
    let index = r.text().await.unwrap();
    assert!(index.contains("href=\"/rooms/fix-login\""), "{index}");
    assert!(index.contains("0 of 1"), "{index}");

    let page = get("/rooms/fix-login").await.unwrap().text().await.unwrap();
    assert!(page.contains("<h1>Fix login</h1>"), "{page}");
    assert!(page.contains("Validate input"), "{page}");
    assert!(page.contains("Use zod"), "{page}");
    // A status change leads with the new status and the item it is about.
    assert!(
        page.contains("Blocked</span> <a class=\"lref\" href=\"#i-T1\"><span class=\"mono\">T1</span> Validate input</a>"),
        "{page}"
    );
    assert!(page.contains("Was done ·"), "{page}");
    assert!(page.contains("feat/fix-login"), "{page}");
    assert!(!page.contains("<script"), "{page}");
    assert!(!page.contains("href=\"javascript"), "{page}");
    assert!(!page.contains("Jump to active work"));
    assert!(page.contains("class=\"back-top\" href=\"#main\""));

    // T2 inherits its displayed status from its children. The jump list
    // includes both nested steps and leaves out the blocked T1.
    let add = |id: &str, parent: Option<&str>, status: ItemStatus| {
        PlanOp::AddItem(Item {
            id: id.into(),
            parent: parent.map(str::to_owned),
            title: format!("Check <{id}>"),
            status,
            estimate_hours: None,
            labels: vec![],
            files: vec![],
            body: String::new(),
            checks: vec![],
        })
    };
    files
        .apply_plan(
            vec![
                add("T2", None, ItemStatus::Todo),
                add("T2.1", Some("T2"), ItemStatus::Doing),
                add("T2.2", Some("T2"), ItemStatus::Todo),
                add("T2.3", Some("T2"), ItemStatus::Done),
                add("T2.4", Some("T2"), ItemStatus::Dropped),
            ],
            "agent:claude",
        )
        .unwrap();
    let updated = get("/rooms/fix-login").await.unwrap().text().await.unwrap();
    let (_, list) = updated.split_once("Jump to active work").unwrap();
    let (list, _) = list.split_once("</details>").unwrap();
    assert_eq!(list.matches("In progress").count(), 2);
    assert_eq!(list.matches("To do").count(), 1);
    assert_eq!(list.matches("href=").count(), 3);
    for id in ["T2", "T2.1", "T2.2"] {
        assert!(list.contains(&format!("href=\"#i-{id}\"")));
        assert!(list.contains(&format!("Check &lt;{id}&gt;")));
        assert!(updated.contains(&format!("id=\"i-{id}\"")));
    }

    assert_eq!(get("/rooms/nope").await.unwrap().status(), 404);
    // Only GET pages: the API and anything that changes state are not here.
    assert_eq!(get("/api/v1/rooms").await.unwrap().status(), 404);
    let post = http
        .post(format!("http://{}/rooms/fix-login", server.docs))
        .send()
        .await
        .unwrap();
    assert_eq!(post.status(), 405);
    let css = get("/assets/docs.css").await.unwrap().text().await.unwrap();
    assert!(css.contains(".w100{width:100%}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_have_codes() {
    let server = start().await;
    let (s, body) = server.get("/rooms/999").await;
    assert_eq!(s, 404);
    assert_eq!(body["error"]["code"], "not_found");

    let (s, body) = server.get("/nope").await;
    assert_eq!(s, 404);
    assert_eq!(body["error"]["code"], "not_found");

    server.ready_room().await;
    let (s, body) = server
        .post(
            "/rooms",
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
async fn repository_edit_renames_room_members_and_validates_the_remote_branch() {
    let server = start().await;
    let room = server.ready_room().await;
    let findings = format!("/rooms/{room}/findings");
    let (status, _) = server
        .post(
            &findings,
            json!({"repository": "frontend", "type": "bug", "severity": "high",
        "title": "Still frontend in prose", "description": "Keep this description."}),
        )
        .await;
    assert_eq!(status, 201);
    let (status, _) = server.get("/repositories/frontend/github").await;
    assert_eq!(status, 422);
    let (status, _) = server
        .put(
            "/repositories/frontend",
            json!({"id":"client","base":"origin/missing"}),
        )
        .await;
    assert_eq!(status, 422);
    let (status, body) = server
        .put(
            "/repositories/frontend",
            json!({"id":"client","base":"origin/main"}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["id"], "client");
    assert_eq!(body["preferred_base"], "origin/main");
    let (_, catalog) = server.get("/repositories").await;
    assert_eq!(catalog[0]["default_base"], "origin/main");
    let (_, data) = server.get(&format!("/rooms/{room}")).await;
    assert_eq!(data["members"][0]["repo_id"], "client");
    let (_, list) = server.get(&findings).await;
    assert_eq!(list["findings"][0]["repository"], "client");
    assert_eq!(list["findings"][0]["title"], "Still frontend in prose");
    let (status, body) = server
        .put("/repositories/client", json!({"id":"client","base":null}))
        .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["preferred_base"].is_null());
    assert_eq!(body["default_base"], "origin/main");
}

#[tokio::test(flavor = "multi_thread")]
async fn repository_id_defaults_to_the_repository_name() {
    let server = start().await;
    let url = server.origin.to_str().unwrap();

    // No ID: derived from the last path segment ("origin").
    let (s, repo) = server.post("/repositories", json!({"url": url})).await;
    assert_eq!(s, 201, "{repo}");
    assert_eq!(repo["id"], "origin");
    assert_eq!(repo["default_base"], "origin/main");
    let (_, list) = server.get("/repositories").await;
    assert_eq!(list[0]["default_base"], "origin/main");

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
    let room = server.ready_room().await;
    let (s, run) = server.launch(room, "key-1").await;
    assert_eq!(s, 201, "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();

    // Same idempotency key: same run, nothing new started.
    let (s, again) = server.launch(room, "key-1").await;
    assert_eq!(s, 200);
    assert_eq!(again["id"], run["id"]);
    // A room with an active run cannot be closed.
    assert_eq!(
        server
            .post(&format!("/rooms/{room}/close"), json!({}))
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
    let cmd = "printf '\\007'; echo marker-$((40+2))\r";
    send(&mut ws, json!({"type": "input", "data": B64.encode(cmd)})).await;
    read_until(&mut ws, &mut screen, "marker-42").await;
    let (status, attention) = server.get("/attention").await;
    assert_eq!(status, 200);
    assert_eq!(attention[&run_id]["bells"], 1);
    assert!(attention[&run_id]["activity"].is_string());
    async fn terminal_event(ws: &mut Ws, kind: &str) -> Value {
        loop {
            let msg = recv(ws).await.expect("terminal connection closed");
            if msg["type"] == kind {
                return msg;
            }
        }
    }

    // A second client can take the lease, resize, and return it while both
    // sockets stay attached. A stale release cannot clear the new owner.
    let mut phone = connect(&server, &run_id, &server.token).await;
    assert_eq!(recv(&mut phone).await.unwrap()["controller"], "other");
    send(&mut phone, json!({"type": "take_control"})).await;
    assert_eq!(
        terminal_event(&mut phone, "control").await["controller"],
        "me"
    );
    assert_eq!(
        terminal_event(&mut ws, "control").await["controller"],
        "other"
    );
    send(
        &mut phone,
        json!({"type": "resize", "rows": 20, "cols": 40}),
    )
    .await;
    assert_eq!(terminal_event(&mut ws, "resized").await["cols"], 40);
    send(&mut ws, json!({"type": "release_control"})).await;
    send(&mut ws, json!({"type": "resize", "rows": 30, "cols": 90})).await;
    terminal_event(&mut ws, "error").await;
    send(&mut phone, json!({"type": "release_control"})).await;
    assert_eq!(
        terminal_event(&mut ws, "control").await["controller"],
        Value::Null
    );
    send(&mut ws, json!({"type": "take_control"})).await;
    assert_eq!(
        terminal_event(&mut phone, "control").await["controller"],
        Value::Null
    );
    assert_eq!(
        terminal_event(&mut phone, "control").await["controller"],
        "other"
    );
    send(&mut ws, json!({"type": "resize", "rows": 30, "cols": 90})).await;
    assert_eq!(terminal_event(&mut phone, "resized").await["cols"], 90);
    drop(phone);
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
            .post(&format!("/rooms/{room}/close"), json!({}))
            .await
            .0,
        200
    );
}

/// Launches through the API and returns the run, asserting success.
/// Writes the room plan's summary and next steps, as an agent would with
/// `atreon plan`.
fn set_plan(server: &Server, room: u64, dir: &str, summary: &str, next: &[&str]) {
    use atreon_findings::{PlanOp, RoomFiles};
    RoomFiles::new(
        atreon_core::RoomId::new(room).unwrap(),
        server.tmp.path().join(format!("root/rooms/{dir}/.atreon")),
    )
    .apply_plan(
        vec![
            PlanOp::Overview {
                summary: Some(summary.into()),
                budget_hours: None,
                assumptions: None,
                scope_in: None,
                scope_out: None,
            },
            PlanOp::NextSteps(next.iter().map(|s| s.to_string()).collect()),
        ],
        "agent:claude",
    )
    .unwrap();
}

async fn launch_body(server: &Server, room: u64, body: Value) -> Value {
    let (s, run) = server.post(&format!("/rooms/{room}/runs"), body).await;
    assert_eq!(s, 201, "{run}");
    run
}

/// Reads a run's terminal output until it contains `needle`.
async fn output_until(server: &Server, run: &str, needle: &str) -> String {
    let mut ws = connect(server, run, &server.token).await;
    let snap = recv(&mut ws).await.unwrap();
    let mut screen =
        String::from_utf8_lossy(&B64.decode(snap["data"].as_str().unwrap()).unwrap()).into_owned();
    read_until(&mut ws, &mut screen, needle).await;
    screen
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_sessions_start_and_resume_by_exact_id() {
    let server = start().await;
    let (_, tools) = server.get("/tools").await;
    let claude = &tools[0];
    assert_eq!(claude["name"], "claude-code");
    assert_eq!(claude["available"], true);
    assert_eq!(claude["version"], "2.1.332");
    assert_eq!(claude["tested"], true);
    assert_eq!(claude["credentials_found"], true);
    assert_eq!(tools[1]["name"], "codex");
    assert_eq!(tools[2]["name"], "opencode");
    assert_eq!(tools[3]["name"], "shell");

    // A two-repository room: the second repository gets its own ID.
    let room = server.ready_room().await;
    let url = server.origin.to_str().unwrap();
    let (s, _) = server
        .post("/repositories", json!({"id": "backend", "url": url}))
        .await;
    assert_eq!(s, 201);
    let (s, multi) = server
        .post(
            "/rooms",
            json!({"title": "Both", "repositories": [
                {"repo_id": "frontend", "base_ref": "origin/main"},
                {"repo_id": "backend", "base_ref": "origin/main"}]}),
        )
        .await;
    assert_eq!(s, 201, "{multi}");
    let multi = multi["id"].as_u64().unwrap();
    assert_ne!(multi, room);

    // New session, room-wide scope: anchor cwd, other worktree added, the
    // native ID pre-assigned, auto-update disabled, version recorded.
    let run = launch_body(
        &server,
        multi,
        json!({"tool": "claude-code", "anchor": "frontend", "idempotency_key": "c1",
               "rows": 100, "cols": 250}),
    )
    .await;
    assert_eq!(run["tool_version"], "2.1.332");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let (_, sessions) = server.get(&format!("/rooms/{multi}/sessions")).await;
    let session = &sessions[0];
    assert_eq!(session["tool"], "claude-code");
    assert_eq!(session["scope"], "room");
    let native = session["native_session_id"].as_str().unwrap().to_owned();
    assert_eq!(native.len(), 36);
    let screen = output_until(&server, &run_id, "AUTOUPDATER:1|").await;
    assert!(
        screen.contains(&format!("--session-id {native}")),
        "{screen}"
    );
    assert!(
        screen.contains("rooms/both/backend --session-id"),
        "{screen}"
    );
    assert!(
        screen.contains("rooms/both/frontend|"),
        "cwd is the anchor: {screen}"
    );

    // The shell cannot resume, and a Claude session cannot change tool or scope.
    let sid = session["id"].as_str().unwrap().to_owned();
    assert_eq!(
        server
            .post(&format!("/runs/{run_id}/stop"), json!({}))
            .await
            .0,
        200
    );
    for (body, why) in [
        (
            json!({"tool": "shell", "resume_session": sid, "idempotency_key": "x1",
                "rows": 24, "cols": 80}),
            "other tool",
        ),
        (
            json!({"tool": "claude-code", "resume_session": sid, "scope": "anchor",
                "idempotency_key": "x2", "rows": 24, "cols": 80}),
            "other scope",
        ),
        (
            json!({"tool": "claude-code", "resume_session": sid, "anchor": "backend",
                "idempotency_key": "x3", "rows": 24, "cols": 80}),
            "other anchor",
        ),
    ] {
        let (s, b) = server.post(&format!("/rooms/{multi}/runs"), body).await;
        assert_eq!(s, 422, "{why}: {b}");
    }

    // Resume: a new run in the same session, targeting the exact native ID.
    let resumed = launch_body(
        &server,
        multi,
        json!({"tool": "claude-code", "resume_session": sid, "idempotency_key": "c2",
               "rows": 100, "cols": 250}),
    )
    .await;
    assert_eq!(resumed["session_id"], sid);
    let resumed_id = resumed["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &resumed_id, "AUTOUPDATER:1|").await;
    assert!(screen.contains(&format!("--resume {native}")), "{screen}");
    assert!(!screen.contains("--session-id"), "{screen}");
    server
        .post(&format!("/runs/{resumed_id}/stop"), json!({}))
        .await;

    let (_, sessions) = server.get(&format!("/rooms/{multi}/sessions")).await;
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(sessions[0]["runs"], 2);
    assert_eq!(sessions[0]["last_run"]["id"], resumed_id.as_str());

    // Anchor-only scope: no other worktree is granted.
    let anchored = launch_body(
        &server,
        multi,
        json!({"tool": "claude-code", "anchor": "backend", "scope": "anchor",
               "idempotency_key": "c3", "rows": 100, "cols": 250}),
    )
    .await;
    let anchored_id = anchored["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &anchored_id, "AUTOUPDATER:1|").await;
    assert!(!screen.contains("--add-dir"), "{screen}");
    assert!(screen.contains("rooms/both/backend|"), "{screen}");
    server
        .post(&format!("/runs/{anchored_id}/stop"), json!({}))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_rejects_bad_tokens() {
    let server = start().await;
    let room = server.ready_room().await;
    let (_, run) = server.launch(room, "k").await;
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

#[tokio::test(flavor = "multi_thread")]
async fn findings_and_confirmed_handoff() {
    let server = start().await;
    let room = server.ready_room().await;
    let findings = format!("/rooms/{room}/findings");
    let (s, list) = server.get(&findings).await;
    assert_eq!(s, 200);
    assert_eq!(list, json!({"findings": [], "invalid": []}));

    // Validation: enum values and room membership.
    let finding = json!({"repository": "frontend", "type": "bug", "severity": "high",
        "title": "Token not refreshed", "description": "It expires.",
        "location": "src/auth.rs:42"});
    let mut bad_type = finding.clone();
    bad_type["type"] = json!("oops");
    let mut other_repo = finding.clone();
    other_repo["repository"] = json!("backend");
    for body in [bad_type, other_repo] {
        let (s, b) = server.post(&findings, body).await;
        assert_eq!(s, 422, "{b}");
    }

    let (s, created) = server.post(&findings, finding).await;
    assert_eq!(s, 201, "{created}");
    assert_eq!(created["origin"], "operator");
    assert_eq!(created["status"], "open");
    assert_eq!(created["type"], "bug");
    let fid = created["id"].as_str().unwrap().to_owned();

    // A hand-edited file is listed as invalid, not hidden.
    let (_, dto) = server.get(&format!("/rooms/{room}")).await;
    let worktree = PathBuf::from(dto["members"][0]["path"].as_str().unwrap());
    let private = worktree.parent().unwrap().join(".atreon");
    fs::write(private.join("findings/broken.md"), "hand edit\n").unwrap();
    let (_, list) = server.get(&findings).await;
    assert_eq!(list["findings"].as_array().unwrap().len(), 1);
    assert_eq!(list["invalid"][0]["file"], "broken.md");

    let (s, updated) = server
        .post(
            &format!("{findings}/{fid}/status"),
            json!({"status": "acknowledged"}),
        )
        .await;
    assert_eq!(s, 200, "{updated}");
    assert_eq!(updated["status"], "acknowledged");

    // The handoff comes from the plan: none until the plan is written.
    let handoff = format!("/rooms/{room}/handoff");
    let preview = json!({"tool": "claude-code", "anchor": "frontend"});
    let (s, b) = server
        .post(&format!("{handoff}/preview"), preview.clone())
        .await;
    assert_eq!(
        (s, b["error"]["code"].as_str()),
        (409, Some("handoff_empty"))
    );

    set_plan(&server, room, "fix-login", "Fix login", &["Write the test"]);

    let shell = json!({"tool": "shell", "anchor": "frontend"});
    assert_eq!(
        server.post(&format!("{handoff}/preview"), shell).await.0,
        422
    );
    let (s, p) = server.post(&format!("{handoff}/preview"), preview).await;
    assert_eq!(s, 200, "{p}");
    let text = p["text"].as_str().unwrap().to_owned();
    assert!(
        text.starts_with(&format!("Handoff for room-{room}: Fix login")),
        "{text}"
    );
    assert!(
        text.contains("- [high bug, acknowledged] frontend: Token not refreshed"),
        "{text}"
    );
    assert!(
        text.contains("## Summary\n\nFix login\n") && text.contains("1. Write the test"),
        "{text}"
    );

    // Launch only with exactly the previewed text.
    let launch = |key: &str, prompt: &str, instructions: bool| {
        json!({"tool": "claude-code", "anchor": "frontend", "idempotency_key": key,
               "rows": 100, "cols": 250, "handoff_prompt": prompt,
               "agent_instructions": instructions})
    };
    let (s, b) = server
        .post(
            &format!("/rooms/{room}/runs"),
            launch("h0", &format!("{text}x"), true),
        )
        .await;
    assert_eq!(
        (s, b["error"]["code"].as_str()),
        (409, Some("handoff_changed"))
    );

    let run = launch_body(&server, room, launch("h1", &text, true)).await;
    let run_id = run["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &run_id, "AIMCONFIG:/etc/aim/dev.toml|").await;
    assert!(
        screen.contains("--append-system-prompt This session runs inside Atreon Hub"),
        "{screen}"
    );
    assert!(screen.contains("plan show"), "{screen}");
    assert!(screen.contains("Ports → Forward"), "{screen}");
    assert!(screen.contains("Never add Co-Authored-By"), "{screen}");
    assert!(
        screen.contains("/opt/aim/bin/atreon finding add"),
        "{screen}"
    );
    assert!(
        screen.contains(&format!("Handoff for room-{room}: Fix login")),
        "{screen}"
    );
    server
        .post(&format!("/runs/{run_id}/stop"), json!({}))
        .await;

    // Instructions can be turned off. A new session is run 1 of it.
    let plain = launch_body(
        &server,
        room,
        json!({"tool": "claude-code", "anchor": "frontend", "idempotency_key": "p1",
               "rows": 40, "cols": 200, "agent_instructions": false}),
    )
    .await;
    assert_eq!(plain["session_run"], 1);
    assert_eq!(plain["tool"], "claude-code");
    let plain_id = plain["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &plain_id, "AIMCONFIG:").await;
    assert!(!screen.contains("--append-system-prompt"), "{screen}");
    assert!(!screen.contains("Ports → Forward"), "{screen}");
    assert!(!screen.contains("Co-Authored-By"), "{screen}");
    server
        .post(&format!("/runs/{plain_id}/stop"), json!({}))
        .await;

    // The handoff can be sent into that session: previewed for it, then
    // resumed by its exact ID with the text as the first message.
    let session = plain["session_id"].as_str().unwrap();
    let (s, p) = server
        .post(
            &format!("{handoff}/preview"),
            json!({"tool": "claude-code", "resume_session": session}),
        )
        .await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["resume_session"], session);
    let text = p["text"].as_str().unwrap().to_owned();
    let mut resume = launch("r1", &text, true);
    resume["resume_session"] = json!(session);
    resume.as_object_mut().unwrap().remove("anchor");
    let resumed = launch_body(&server, room, resume).await;
    assert_eq!(resumed["session_id"], session);
    assert_eq!(resumed["session_run"], 2);
    let resumed_id = resumed["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &resumed_id, "AIMCONFIG:").await;
    assert!(screen.contains("--resume "), "{screen}");
    assert!(
        screen.contains(&format!("Handoff for room-{room}: Fix login")),
        "{screen}"
    );
    server
        .post(&format!("/runs/{resumed_id}/stop"), json!({}))
        .await;
    let (_, fetched) = server.get(&format!("/runs/{resumed_id}")).await;
    assert_eq!(fetched["session_run"], 2);

    // Findings and the plan survive close and release.
    assert_eq!(
        server
            .post(&format!("/rooms/{room}/close"), json!({}))
            .await
            .0,
        200
    );
    let (s, b) = server
        .post(&format!("/rooms/{room}/release"), json!({}))
        .await;
    assert_eq!(s, 200, "{b}");
    assert!(!worktree.exists());
    let (_, list) = server.get(&findings).await;
    assert_eq!(list["findings"][0]["id"], fid.as_str());
    let (s, p) = server
        .post(
            &format!("{handoff}/preview"),
            json!({"tool": "claude-code", "anchor": "frontend"}),
        )
        .await;
    assert_eq!(s, 200, "{p}");
    assert!(p["text"].as_str().unwrap().contains("Fix login"));
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_starts_new_sessions_with_dirs_instructions_and_handoff() {
    let server = start().await;
    let (_, tools) = server.get("/tools").await;
    let codex = &tools[1];
    assert_eq!(codex["name"], "codex");
    assert_eq!(codex["version"], "0.172.0");
    assert_eq!(codex["credentials_found"], true);
    assert_eq!(codex["supports_resume"], true);
    assert_eq!(codex["supports_initial_prompt"], true);

    server.ready_room().await;
    let url = server.origin.to_str().unwrap();
    assert_eq!(
        server
            .post("/repositories", json!({"id": "backend", "url": url}))
            .await
            .0,
        201
    );
    let (_, multi) = server
        .post(
            "/rooms",
            json!({"title": "Both", "repositories": [
                {"repo_id": "frontend", "base_ref": "origin/main"},
                {"repo_id": "backend", "base_ref": "origin/main"}]}),
        )
        .await;
    let room = multi["id"].as_u64().unwrap();
    set_plan(&server, room, "both", "Port the API", &[]);
    let (s, preview) = server
        .post(
            &format!("/rooms/{room}/handoff/preview"),
            json!({"tool": "codex", "anchor": "frontend"}),
        )
        .await;
    assert_eq!(s, 200, "{preview}");
    let text = preview["text"].as_str().unwrap().to_owned();

    let run = launch_body(
        &server,
        room,
        json!({"tool": "codex", "anchor": "frontend", "idempotency_key": "x1",
               "rows": 100, "cols": 250, "handoff_prompt": text}),
    )
    .await;
    assert_eq!(run["tool_version"], "0.172.0");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &run_id, "AIMCONFIG:/etc/aim/dev.toml|").await;
    for expected in [
        "ARG[--no-daemon]".to_owned(),
        "ARG[check_for_update_on_startup=false]".to_owned(),
        "ARG[--sandbox]\r\nARG[workspace-write]".to_owned(),
        "ARG[developer_instructions=\"This session runs inside Atreon Hub".to_owned(),
        "Ports → Forward".to_owned(),
        "Never add Co-Authored-By".to_owned(),
        format!("ARG[--add-dir]\r\nARG[{}", server_path(&run, "backend")),
        format!("ARG[Handoff for room-{room}: Both"),
        format!("CWD:{}|", server_path(&run, "frontend")),
    ] {
        assert!(screen.contains(&expected), "{expected:?} not in {screen}");
    }
    server
        .post(&format!("/runs/{run_id}/stop"), json!({}))
        .await;

    // The server links the session to the conversation Codex recorded in
    // the anchor worktree, then resumes it by that exact ID.
    let mut linked = Value::Null;
    for _ in 0..50 {
        let (_, sessions) = server.get(&format!("/rooms/{room}/sessions")).await;
        linked = sessions[0]["native_session_id"].clone();
        if !linked.is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(linked, CODEX_ID);
    let (_, sessions) = server.get(&format!("/rooms/{room}/sessions")).await;
    let sid = sessions[0]["id"].as_str().unwrap().to_owned();
    let resumed = launch_body(
        &server,
        room,
        json!({"tool": "codex", "resume_session": sid, "idempotency_key": "x2",
               "rows": 100, "cols": 250}),
    )
    .await;
    assert_eq!(resumed["session_run"], 2);
    let resumed_id = resumed["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &resumed_id, "AIMCONFIG:").await;
    assert!(screen.contains("ARG[resume]"), "{screen}");
    assert!(screen.contains(&format!("ARG[{CODEX_ID}]")), "{screen}");
    server
        .post(&format!("/runs/{resumed_id}/stop"), json!({}))
        .await;
}

/// The worktree path of `repo` for the run's room (its cwd's sibling).
fn server_path(run: &Value, repo: &str) -> String {
    let cwd = PathBuf::from(run["cwd"].as_str().unwrap());
    cwd.parent().unwrap().join(repo).display().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn opencode_is_anchor_only_and_receives_the_handoff_with_prompt() {
    let server = start().await;
    let (_, tools) = server.get("/tools").await;
    let oc = &tools[2];
    assert_eq!(oc["name"], "opencode");
    assert_eq!(oc["version"], "1.19.6");
    assert_eq!(oc["supports_extra_dirs"], false);
    assert_eq!(oc["supports_system_prompt"], false);

    server.ready_room().await;
    let url = server.origin.to_str().unwrap();
    server
        .post("/repositories", json!({"id": "backend", "url": url}))
        .await;
    let (_, multi) = server
        .post(
            "/rooms",
            json!({"title": "Both", "repositories": [
                {"repo_id": "frontend", "base_ref": "origin/main"},
                {"repo_id": "backend", "base_ref": "origin/main"}]}),
        )
        .await;
    let room = multi["id"].as_u64().unwrap();

    // Room-wide access over two repositories is refused, not narrowed.
    let (s, b) = server
        .post(
            &format!("/rooms/{room}/runs"),
            json!({"tool": "opencode", "anchor": "frontend", "idempotency_key": "o0",
                   "rows": 24, "cols": 80}),
        )
        .await;
    assert_eq!(s, 422, "{b}");

    set_plan(&server, room, "both", "Check it", &[]);
    let (_, preview) = server
        .post(
            &format!("/rooms/{room}/handoff/preview"),
            json!({"tool": "opencode", "anchor": "frontend", "scope": "anchor",
                   "describe_repositories": true}),
        )
        .await;
    let text = preview["text"].as_str().unwrap().to_owned();
    assert!(text.contains("## Room repositories"), "{text}");
    assert!(
        text.contains("rooms/both/backend (branch feat/both; not granted"),
        "{text}"
    );
    // The same text without the matching flag is refused at launch.
    let (s, b) = server
        .post(
            &format!("/rooms/{room}/runs"),
            json!({"tool": "opencode", "anchor": "frontend", "scope": "anchor",
                   "idempotency_key": "o9", "rows": 40, "cols": 200, "handoff_prompt": text}),
        )
        .await;
    assert_eq!(
        (s, b["error"]["code"].as_str()),
        (409, Some("handoff_changed"))
    );
    // A room-wide preview for OpenCode is refused.
    let (s, _) = server
        .post(
            &format!("/rooms/{room}/handoff/preview"),
            json!({"tool": "opencode", "anchor": "frontend", "scope": "room"}),
        )
        .await;
    assert_eq!(s, 422);
    assert!(
        text.contains("backend (not granted to this session"),
        "{text}"
    );
    let run = launch_body(
        &server,
        room,
        json!({"tool": "opencode", "anchor": "frontend", "scope": "anchor",
               "idempotency_key": "o1", "rows": 40, "cols": 200, "handoff_prompt": text,
               "handoff_describe_repositories": true}),
    )
    .await;
    assert_eq!(run["tool_version"], "1.19.6");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &run_id, "AIMCONFIG:/etc/aim/dev.toml|").await;
    assert!(
        screen.contains("ARG[--prompt]\r\nARG[Handoff for room-"),
        "{screen}"
    );
    assert!(!screen.contains("--add-dir"), "{screen}");
    server
        .post(&format!("/runs/{run_id}/stop"), json!({}))
        .await;

    // The server asks OpenCode for the sessions of the anchor worktree and
    // links this one, then resumes it with --session <id>.
    let mut linked = Value::Null;
    for _ in 0..100 {
        let (_, sessions) = server.get(&format!("/rooms/{room}/sessions")).await;
        linked = sessions[0]["native_session_id"].clone();
        if !linked.is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(linked, OPENCODE_ID);
    let sid = run["session_id"].as_str().unwrap();
    let resumed = launch_body(
        &server,
        room,
        json!({"tool": "opencode", "resume_session": sid, "idempotency_key": "o2",
               "rows": 100, "cols": 250}),
    )
    .await;
    assert_eq!(resumed["session_run"], 2);
    let resumed_id = resumed["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &resumed_id, "AIMCONFIG:").await;
    assert!(
        screen.contains(&format!("ARG[--session]\r\nARG[{OPENCODE_ID}]")),
        "{screen}"
    );
    server
        .post(&format!("/runs/{resumed_id}/stop"), json!({}))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rooms_accept_an_id_kind_and_branch() {
    let server = start().await;
    server.ready_room().await;
    let repos = json!([{"repo_id": "frontend", "base_ref": "origin/main"}]);
    let (s, room) = server
        .post(
            "/rooms",
            json!({"title": "Payment outage", "repositories": repos, "id": 42, "kind": "hotfix"}),
        )
        .await;
    assert_eq!(s, 201, "{room}");
    assert_eq!(room["id"], 42);
    assert_eq!(room["kind"], "hotfix");
    assert_eq!(room["members"][0]["branch"], "hotfix/42-payment-outage");
    assert!(
        room["members"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("rooms/42-payment-outage/frontend")
    );

    let (s, custom) = server
        .post(
            "/rooms",
            json!({"title": "Docs", "repositories": repos, "kind": "task",
                   "branch": "docs/readme-refresh"}),
        )
        .await;
    assert_eq!(s, 201, "{custom}");
    assert_eq!(
        custom["id"], 43,
        "the sequence continues after an explicit ID"
    );
    assert_eq!(custom["members"][0]["branch"], "docs/readme-refresh");

    for (body, status) in [
        (
            json!({"title": "Again", "repositories": repos, "id": 42}),
            409,
        ),
        (
            json!({"title": "Docs", "repositories": repos, "branch": "docs/readme-refresh"}),
            409,
        ),
        (
            json!({"title": "Odd", "repositories": repos, "kind": "epic"}),
            422,
        ),
        (
            json!({"title": "Odd", "repositories": repos, "branch": "bad..name"}),
            422,
        ),
    ] {
        let (s, b) = server.post("/rooms", body).await;
        assert_eq!(s, status, "{b}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rooms_can_be_deleted_after_checks_and_confirmation() {
    let server = start().await;
    let room = server.ready_room().await;
    let plan_url = format!("/rooms/{room}/delete-plan");

    // An active run only blocks a deletion that does not stop it.
    let (_, run) = server.launch(room, "d1").await;
    let run_id = run["id"].as_str().unwrap().to_owned();
    let (s, shell) = server
        .post(
            &format!("/rooms/{room}/console"),
            json!({"anchor": "frontend", "idempotency_key": "d2", "rows": 24, "cols": 80}),
        )
        .await;
    assert_eq!(s, 201, "{shell}");
    let shell_id = shell["id"].as_str().unwrap().to_owned();
    let (s, plan) = server.get(&plan_url).await;
    assert_eq!(s, 200, "{plan}");
    assert_eq!(plan["blocked"], false, "{plan}");
    assert_eq!(plan["active_runs"], true, "{plan}");
    let (s, b) = server
        .delete(
            &format!("/rooms/{room}"),
            json!({"confirm": room.to_string()}),
        )
        .await;
    assert_eq!(
        (s, b["error"]["code"].as_str()),
        (409, Some("delete_blocked"))
    );
    assert!(
        b["error"]["message"]
            .as_str()
            .unwrap()
            .contains("still active"),
        "{b}"
    );

    let (_, plan) = server.get(&plan_url).await;
    assert_eq!(plan["blocked"], false, "{plan}");
    assert_eq!(plan["runs"], 2);
    assert_eq!(plan["worktrees"].as_array().unwrap().len(), 1);
    assert_eq!(plan["branches"][0]["branch"], "feat/fix-login");

    // The room ID must be typed to confirm.
    let (s, _) = server
        .delete(&format!("/rooms/{room}"), json!({"confirm": "yes"}))
        .await;
    assert_eq!(s, 422);
    let (_, dto) = server.get(&format!("/rooms/{room}")).await;
    let worktree = PathBuf::from(dto["members"][0]["path"].as_str().unwrap());
    // Deleting with `stop_runs` stops the agent run and the console first.
    let (s, b) = server
        .delete(
            &format!("/rooms/{room}"),
            json!({"confirm": room.to_string(), "stop_runs": true}),
        )
        .await;
    assert_eq!(s, 204, "{b}");
    for id in [&run_id, &shell_id] {
        assert_eq!(server.get(&format!("/runs/{id}")).await.0, 404, "{id}");
    }
    assert_eq!(server.get(&format!("/rooms/{room}")).await.0, 404);
    assert!(!worktree.exists());
    assert!(
        !worktree.parent().unwrap().exists(),
        "the room directory is gone"
    );
    let (_, rooms) = server.get("/rooms").await;
    assert!(rooms.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn pre_rooms_are_detached_hidden_from_docs_and_discarded_with_their_changes() {
    let server = start().await;
    let room = server.ready_room().await;
    let (s, pre) = server
        .post(
            "/rooms",
            json!({"title": "Try an idea", "pre_room": true,
                   "repositories": [{"repo_id": "frontend", "base_ref": "origin/main"}]}),
        )
        .await;
    assert_eq!(s, 201, "{pre}");
    assert_eq!(pre["pre_room"], true);
    assert_eq!(pre["state"], "ready");
    assert_eq!(pre["dir"], "pre-try-an-idea");
    assert!(pre["members"][0]["branch"].is_null(), "{pre}");
    let id = pre["id"].as_u64().unwrap();
    let worktree = PathBuf::from(pre["members"][0]["path"].as_str().unwrap());

    // A pre-room takes no branch, and room actions are refused.
    let (s, b) = server
        .post(
            "/rooms",
            json!({"title": "x", "pre_room": true, "branch": "feat/x",
                   "repositories": [{"repo_id": "frontend", "base_ref": "origin/main"}]}),
        )
        .await;
    assert_eq!(s, 422, "{b}");
    let (s, _) = server.post(&format!("/rooms/{id}/close"), json!({})).await;
    assert_eq!(s, 409);
    let (s, _) = server.get(&format!("/rooms/{room}/discard-plan")).await;
    assert_eq!(s, 409, "a room is not discarded");
    let (s, b) = server
        .post(
            &format!("/rooms/{id}/findings"),
            json!({"repository": "frontend", "type": "bug", "severity": "high",
                   "title": "t", "description": "d"}),
        )
        .await;
    assert_eq!(s, 409, "a pre-room records no findings: {b}");

    // No proposal until the agent writes one; then the room list carries
    // it, which is how open tabs learn about it.
    assert!(pre.get("proposal").is_none(), "{pre}");
    let files = atreon_findings::RoomFiles::new(
        atreon_core::RoomId::new(id).unwrap(),
        server.tmp.path().join("root/rooms/pre-try-an-idea/.atreon"),
    );
    files
        .apply_proposal(
            vec![
                atreon_findings::ProposalOp::Feedback {
                    verdict: Some(atreon_findings::Verdict::Worth),
                    summary: Some("<b>Worth it</b>".into()),
                },
                atreon_findings::ProposalOp::PutRoom(atreon_findings::ProposedRoom {
                    title: "Login hardening".into(),
                    kind: atreon_core::RoomKind::Bug,
                    branch: None,
                    repositories: vec![atreon_findings::ProposedRepo {
                        repo_id: atreon_core::RepoId::new("frontend").unwrap(),
                        base_ref: None,
                    }],
                    findings: vec![],
                    notes: String::new(),
                }),
            ],
            "agent:claude-code",
        )
        .unwrap();
    let (_, rooms) = server.get("/rooms").await;
    let listed = rooms
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap();
    assert_eq!(listed["proposal"]["verdict"], "worth", "{listed}");
    assert_eq!(listed["proposal"]["summary"], "<b>Worth it</b>");
    assert_eq!(listed["proposal"]["rooms"][0]["kind"], "bug");
    let plain = rooms
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == room)
        .unwrap();
    assert!(plain.get("proposal").is_none(), "{plain}");
    std::fs::write(files.proposal_path(), "{oops").unwrap();
    let (_, dto) = server.get(&format!("/rooms/{id}")).await;
    assert!(
        dto["proposal_error"]
            .as_str()
            .unwrap()
            .contains("proposal.json is invalid"),
        "{dto}"
    );
    std::fs::remove_file(files.proposal_path()).unwrap();

    // The docs site lists the room but not the pre-room.
    let http = reqwest::Client::new();
    let index = http
        .get(format!("http://{}/", server.docs))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(index.contains("/rooms/fix-login"), "{index}");
    assert!(!index.contains("pre-try-an-idea"), "{index}");
    let page = http
        .get(format!("http://{}/rooms/pre-try-an-idea", server.docs))
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), 404);

    // The agent gets the pre-room's job, not the room plan rules.
    let run = launch_body(
        &server,
        id,
        json!({"tool": "claude-code", "anchor": "frontend", "idempotency_key": "p0",
               "rows": 100, "cols": 250, "agent_instructions": true}),
    )
    .await;
    let run_id = run["id"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &run_id, "AIMCONFIG:/etc/aim/dev.toml|").await;
    assert!(
        screen.contains("--append-system-prompt This session runs inside an Atreon Hub pre-room, pre-try-an-idea"),
        "{screen}"
    );
    assert!(
        screen.contains("/opt/aim/bin/atreon proposal feedback"),
        "{screen}"
    );
    assert!(screen.contains("finding list --all-rooms"), "{screen}");
    assert!(!screen.contains("plan show"), "{screen}");
    assert!(!screen.contains("Scripts review due"), "{screen}");

    // Untracked work, a running agent and a console do not block: they
    // are listed and stopped first.
    std::fs::write(worktree.join("notes.txt"), "idea").unwrap();
    let (s, shell) = server
        .post(
            &format!("/rooms/{id}/console"),
            json!({"anchor": "frontend", "idempotency_key": "p1", "rows": 24, "cols": 80}),
        )
        .await;
    assert_eq!(s, 201, "{shell}");
    let (s, plan) = server.get(&format!("/rooms/{id}/discard-plan")).await;
    assert_eq!(s, 200, "{plan}");
    assert_eq!(plan["blocked"], false, "{plan}");
    assert_eq!(plan["active_runs"], true, "{plan}");
    let losses = plan["worktrees"][0]["losses"].to_string();
    assert!(losses.contains("notes.txt"), "{plan}");

    let (s, b) = server
        .post(&format!("/rooms/{id}/discard"), json!({}))
        .await;
    assert_eq!(
        (s, b["error"]["code"].as_str()),
        (409, Some("discard_blocked")),
        "{b}"
    );
    assert!(worktree.join("notes.txt").exists());

    let (s, b) = server
        .post(&format!("/rooms/{id}/discard"), json!({"stop_runs": true}))
        .await;
    assert_eq!(s, 204, "{b}");
    assert_eq!(server.get(&format!("/rooms/{id}")).await.0, 404);
    assert!(!worktree.parent().unwrap().exists());
    let (_, rooms) = server.get("/rooms").await;
    assert_eq!(rooms.as_array().unwrap().len(), 1, "the room stays");
}

#[tokio::test]
async fn pasted_images_are_saved_in_the_room() {
    let server = start().await;
    let room = server.ready_room().await;
    let (s, run) = server.launch(room, "p1").await;
    assert_eq!(s, 201, "{run}");
    let paste = |body: &'static [u8]| {
        let req = server
            .http
            .post(server.url(&format!("/runs/{}/paste", run["id"].as_str().unwrap())))
            .bearer_auth(&server.token)
            .body(body);
        async move {
            let r = req.send().await.unwrap();
            let status = r.status().as_u16();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let png: &[u8] = b"\x89PNG\r\n\x1a\nimage";
    let (s, body) = paste(png).await;
    assert_eq!(s, 201, "{body}");
    let path = std::path::PathBuf::from(body["path"].as_str().unwrap());
    let pastes = server
        .tmp
        .path()
        .join("root/rooms/fix-login/.atreon/uploads/screenshots");
    assert_eq!(path.parent().unwrap(), pastes);
    assert!(path.extension().is_some_and(|e| e == "png"));
    assert_eq!(fs::read(&path).unwrap(), png);
    let (_, again) = paste(png).await;
    assert_ne!(again["path"], body["path"]);

    let (s, _) = paste(b"<svg onload=alert(1)>").await;
    assert_eq!(s, 422);

    // A dropped file keeps a safe form of its name and may be any kind.
    let r = server
        .http
        .post(server.url(&format!(
            "/runs/{}/paste?name={}",
            run["id"].as_str().unwrap(),
            url_encode("my data.json")
        )))
        .bearer_auth(&server.token)
        .body(r#"{"a":1}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 201);
    let body: Value = r.json().await.unwrap();
    let path = std::path::PathBuf::from(body["path"].as_str().unwrap());
    assert_eq!(
        path.parent().unwrap(),
        pastes.parent().unwrap().join("files")
    );
    assert!(
        path.to_str().unwrap().ends_with("-my_data.json"),
        "{path:?}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"a":1}"#);
}

#[tokio::test]
async fn a_console_runs_beside_the_agent() {
    let server = start().await;
    let room = server.ready_room().await;
    let console =
        |key: &str| json!({"anchor": "frontend", "idempotency_key": key, "rows": 24, "cols": 80});
    let console_url = format!("/rooms/{room}/console");
    let (_, dto) = server.get(&format!("/rooms/{room}")).await;
    assert_eq!(dto["last_run_state"], Value::Null);

    let (s, agent) = server.launch(room, "a1").await;
    assert_eq!(s, 201, "{agent}");
    assert_eq!(agent["console"], false);
    let (s, shell) = server.post(&console_url, console("c1")).await;
    assert_eq!(s, 201, "{shell}");
    assert_eq!(shell["console"], true);
    assert_eq!(shell["tool"], "shell");
    assert!(shell["cwd"].as_str().unwrap().ends_with("/frontend"));
    let shell_id = shell["id"].as_str().unwrap().to_owned();

    // The same key returns the same console; a second one is refused.
    let (s, again) = server.post(&console_url, console("c1")).await;
    assert_eq!((s, again["id"].as_str()), (200, Some(shell_id.as_str())));
    let (s, b) = server.post(&console_url, console("c2")).await;
    assert_eq!(s, 409, "{b}");

    let (_, dto) = server.get(&format!("/rooms/{room}")).await;
    assert_eq!(dto["active_run"], agent["id"]);
    assert_eq!(dto["active_console"].as_str(), Some(shell_id.as_str()));
    assert_eq!(dto["last_run_state"], "running");

    // The console counts as a run: the room cannot close while it runs.
    let (s, _) = server
        .post(
            &format!("/runs/{}/stop", agent["id"].as_str().unwrap()),
            json!({}),
        )
        .await;
    assert_eq!(s, 200);
    // The agent's state is reported, not the running console's.
    let (_, dto) = server.get(&format!("/rooms/{room}")).await;
    assert_eq!(dto["last_run_state"], "stopped");
    let (s, b) = server
        .post(&format!("/rooms/{room}/close"), json!({}))
        .await;
    assert_eq!(s, 409, "{b}");
    server
        .post(&format!("/runs/{shell_id}/stop"), json!({}))
        .await;
    let (s, b) = server
        .post(&format!("/rooms/{room}/close"), json!({}))
        .await;
    assert_eq!(s, 200, "{b}");

    // Only room worktrees are accepted.
    let (s, _) = server
        .post(
            &console_url,
            json!({"anchor": "elsewhere", "idempotency_key": "c3", "rows": 24, "cols": 80}),
        )
        .await;
    assert!(s >= 400);
}

#[tokio::test]
async fn skills_list_who_can_see_each_skill() {
    let server = start().await;
    let home = server.tmp.path().join("skills-home");
    let skill = home.join(".agents/skills/release-notes");
    fs::create_dir_all(&skill).unwrap();
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: release-notes\ndescription: Drafts release notes\n---\nBody\n",
    )
    .unwrap();

    let (s, body) = server.get("/skills").await;
    assert_eq!(s, 200, "{body}");
    let roots = body["roots"].as_array().unwrap();
    assert!(
        roots
            .iter()
            .any(|r| r["path"] == "~/.claude/skills" && r["exists"] == false)
    );
    let skills = body["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "{body}");
    assert_eq!(skills[0]["name"], "release-notes");
    assert_eq!(skills[0]["description"], "Drafts release notes");
    assert_eq!(skills[0]["locations"][0], "~/.agents/skills/release-notes");
    assert_eq!(skills[0]["tools"], json!(["codex", "opencode"]));
}

#[tokio::test]
async fn skills_are_added_for_the_chosen_agents() {
    let server = start().await;
    let skill = |tools: Value| {
        json!({"name": "release-notes", "description": "Drafts release notes",
               "body": "# Release notes\n", "tools": tools})
    };
    let (s, body) = server
        .post("/skills", skill(json!(["codex", "opencode"])))
        .await;
    assert_eq!(s, 201, "{body}");
    assert_eq!(body["locations"], json!(["~/.agents/skills/release-notes"]));

    let (_, list) = server.get("/skills").await;
    assert_eq!(list["skills"][0]["tools"], json!(["codex", "opencode"]));

    // Adding the same name again, for any agent, is refused.
    let (s, body) = server.post("/skills", skill(json!(["claude-code"]))).await;
    assert_eq!(s, 409, "{body}");
    let (s, _) = server.post("/skills", skill(json!([]))).await;
    assert_eq!(s, 422);
}

#[tokio::test]
async fn skills_can_be_edited() {
    let server = start().await;
    let (s, _) = server
        .post(
            "/skills",
            json!({"name": "notes", "description": "Takes notes", "body": "Old\n",
                   "tools": ["claude-code"]}),
        )
        .await;
    assert_eq!(s, 201);
    let (s, detail) = server.get("/skills/notes").await;
    assert_eq!(s, 200, "{detail}");
    assert_eq!(detail["body"], "Old");
    let save = json!({"description": "Takes short notes", "body": "New\n",
                      "tools": ["claude-code", "codex"], "version": detail["version"]});
    let (s, body) = server.put("/skills/notes", save.clone()).await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(
        body["written"],
        json!(["~/.claude/skills/notes", "~/.agents/skills/notes"])
    );
    let (s, _) = server.put("/skills/notes", save).await;
    assert_eq!(s, 409, "a stale version is refused");
    assert_eq!(server.get("/skills/missing").await.0, 404);

    // Claude Code left out: its copy is removed.
    let (_, detail) = server.get("/skills/notes").await;
    let save = json!({"description": "Takes short notes", "body": "New\n",
                      "tools": ["codex", "opencode"], "version": detail["version"]});
    let (s, body) = server.put("/skills/notes", save).await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["removed"], json!(["~/.claude/skills/notes"]));
}

#[tokio::test]
async fn subagents_are_added_edited_turned_off_and_deleted() {
    let server = start().await;
    let (s, body) = server.get("/agents").await;
    assert_eq!(s, 200, "{body}");
    let agents = body["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 3);
    assert_eq!(agents[0]["tool"], "claude-code");
    assert_eq!(agents[0]["agents_dir"], "~/.claude/agents");
    assert_eq!(agents[0]["orchestrator"]["enabled"], false);
    assert_eq!(agents[0]["orchestrator"]["default_text"], true);

    let new = json!({"name": "reviewer", "description": "Reviews code", "model": "claude-opus-5-6",
                     "effort": "high", "instructions": "Review.\n"});
    let (s, body) = server
        .post("/agents/claude-code/subagents", new.clone())
        .await;
    assert_eq!(s, 201, "{body}");
    assert_eq!(body["location"], "~/.claude/agents/reviewer.md");
    let (s, _) = server.post("/agents/claude-code/subagents", new).await;
    assert_eq!(s, 409, "an existing subagent is never replaced");
    let (s, _) = server
        .post(
            "/agents/codex/subagents",
            json!({"name": "x", "description": "d", "effort": "turbo", "instructions": "i"}),
        )
        .await;
    assert_eq!(s, 422);

    let (s, detail) = server.get("/agents/claude-code/subagents/reviewer").await;
    assert_eq!(s, 200, "{detail}");
    assert_eq!(detail["instructions"], "Review.");
    assert_eq!(detail["effort"], "high");
    let save = json!({"description": "Reviews diffs", "model": "claude-sonnet-5-6", "effort": "",
                      "instructions": "Review the diff.", "version": detail["version"]});
    let (s, body) = server
        .put("/agents/claude-code/subagents/reviewer", save.clone())
        .await;
    assert_eq!(s, 200, "{body}");
    let (s, _) = server
        .put("/agents/claude-code/subagents/reviewer", save)
        .await;
    assert_eq!(s, 409, "a stale version is refused");

    let (s, body) = server
        .put(
            "/agents/claude-code/subagents/reviewer/enabled",
            json!({"enabled": false}),
        )
        .await;
    assert_eq!(s, 200, "{body}");
    let home = server.tmp.path().join("skills-home");
    assert!(!home.join(".claude/agents/reviewer.md").exists());
    let (_, list) = server.get("/agents").await;
    assert_eq!(list["agents"][0]["subagents"][0]["enabled"], false);

    let (_, detail) = server.get("/agents/claude-code/subagents/reviewer").await;
    let (s, _) = server
        .delete(
            "/agents/claude-code/subagents/reviewer",
            json!({"version": detail["version"]}),
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(
        server.get("/agents/claude-code/subagents/reviewer").await.0,
        404
    );

    let (s, body) = server.post("/agents/opencode/defaults", json!({})).await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["installed"].as_array().unwrap().len(), 3);
    assert_eq!(server.get("/agents/nope/subagents/x").await.0, 422);
}

#[tokio::test]
async fn orchestrators_are_turned_on_and_off() {
    let server = start().await;
    let home = server.tmp.path().join("skills-home");
    let agents_md = home.join(".codex/AGENTS.md");
    fs::create_dir_all(agents_md.parent().unwrap()).unwrap();
    fs::write(&agents_md, "# Mine\n").unwrap();

    let (s, body) = server
        .put("/agents/codex/orchestrator", json!({"enabled": true}))
        .await;
    assert_eq!(s, 200, "{body}");
    let codex = &body["agents"][1];
    assert_eq!(codex["orchestrator"]["enabled"], true);
    assert_eq!(codex["orchestrator"]["installed"], true);
    let text = fs::read_to_string(&agents_md).unwrap();
    assert!(
        text.starts_with("# Mine\n\n<!-- BEGIN Atreon Hub orchestrator"),
        "{text}"
    );

    let (s, body) = server
        .put(
            "/agents/codex/orchestrator",
            json!({"enabled": true, "instructions": "Work alone."}),
        )
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["agents"][1]["orchestrator"]["default_text"], false);
    assert!(
        fs::read_to_string(&agents_md)
            .unwrap()
            .contains("Work alone.")
    );

    let (s, _) = server
        .put("/agents/codex/orchestrator", json!({"enabled": false}))
        .await;
    assert_eq!(s, 200);
    assert_eq!(fs::read_to_string(&agents_md).unwrap(), "# Mine\n");
    // The text is kept while it is off; null goes back to the default.
    let (_, body) = server.get("/agents").await;
    assert_eq!(
        body["agents"][1]["orchestrator"]["instructions"],
        "Work alone."
    );
    let (_, body) = server
        .put(
            "/agents/codex/orchestrator",
            json!({"enabled": false, "instructions": null}),
        )
        .await;
    assert_eq!(body["agents"][1]["orchestrator"]["default_text"], true);
}

#[tokio::test]
async fn skills_can_be_deleted() {
    let server = start().await;
    let (s, _) = server
        .post(
            "/skills",
            json!({"name": "notes", "description": "Takes notes", "body": "Body\n",
                   "tools": ["claude-code", "codex"]}),
        )
        .await;
    assert_eq!(s, 201);
    let (s, _) = server
        .delete("/skills/notes", json!({"version": "stale"}))
        .await;
    assert_eq!(s, 409, "a stale version is refused");
    let (_, detail) = server.get("/skills/notes").await;
    let (s, body) = server
        .delete("/skills/notes", json!({"version": detail["version"]}))
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(
        body["removed"],
        json!(["~/.claude/skills/notes", "~/.agents/skills/notes"])
    );
    assert_eq!(server.get("/skills/notes").await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_sign_in_in_a_terminal_of_their_own() {
    let server = start().await;
    let home = server.tmp.path().join("skills-home");
    fs::create_dir_all(&home).unwrap();
    let size = json!({"rows": 24, "cols": 80});

    assert_eq!(server.get("/tools/claude-code/sign-in").await.0, 404);
    let (s, first) = server
        .post("/tools/claude-code/sign-in", size.clone())
        .await;
    assert_eq!(s, 201, "{first}");
    assert_eq!(first["running"], true);
    let run = first["run"].as_str().unwrap().to_owned();
    let screen = output_until(&server, &run, "AUTOUPDATER").await;
    assert!(screen.contains("ARGS:auth login|"), "{screen}");
    assert!(
        screen.contains(&format!("CWD:{}|", home.display())),
        "{screen}"
    );

    // Asking again returns the running sign-in; it is not a room run.
    let (s, again) = server
        .post("/tools/claude-code/sign-in", size.clone())
        .await;
    assert_eq!(s, 200);
    assert_eq!(again["run"], run.as_str());
    assert_eq!(server.get(&format!("/runs/{run}")).await.0, 404);

    let (s, stopped) = server
        .post("/tools/claude-code/sign-in/stop", json!({}))
        .await;
    assert_eq!(s, 200, "{stopped}");
    assert_eq!(stopped["running"], false);
    assert_eq!(server.post("/tools/nope/sign-in", size).await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn installing_an_available_agent_is_refused() {
    let server = start().await;
    let size = json!({"rows": 24, "cols": 80});
    let (s, body) = server
        .post("/tools/claude-code/install", size.clone())
        .await;
    assert_eq!(s, 409, "{body}");
    assert_eq!(body["error"]["code"], "already_installed");
    assert_eq!(server.get("/tools/codex/install").await.0, 404);
    assert_eq!(server.post("/tools/shell/install", size).await.0, 404);
}

/// The screen of a new Claude Code session in the `frontend` anchor, stopped
/// again.
async fn instructions(server: &Server, room: u64, scope: &str, key: &str) -> String {
    let run = launch_body(
        server,
        room,
        json!({"tool": "claude-code", "anchor": "frontend", "scope": scope,
               "idempotency_key": key, "rows": 200, "cols": 250, "agent_instructions": true}),
    )
    .await;
    let run_id = run["id"].as_str().unwrap().to_owned();
    let screen = output_until(server, &run_id, "AIMCONFIG:/etc/aim/dev.toml|").await;
    server
        .post(&format!("/runs/{run_id}/stop"), json!({}))
        .await;
    screen
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_are_listed_and_reviewed_only_when_due() {
    let server = start().await;
    server.ready_room().await;
    let url = server.origin.to_str().unwrap();
    let (s, _) = server
        .post("/repositories", json!({"id": "backend", "url": url}))
        .await;
    assert_eq!(s, 201);
    let (s, multi) = server
        .post(
            "/rooms",
            json!({"title": "Both", "repositories": [
                {"repo_id": "frontend", "base_ref": "origin/main"},
                {"repo_id": "backend", "base_ref": "origin/main"}]}),
        )
        .await;
    assert_eq!(s, 201, "{multi}");
    let room = multi["id"].as_u64().unwrap();
    let path = format!("/rooms/{room}/scripts");

    let (s, rows) = server.get(&path).await;
    assert_eq!(s, 200, "{rows}");
    assert_eq!(
        rows,
        json!([
            {"repository": "frontend", "updated_at": null, "updated_by": null,
             "scripts": [], "error": null},
            {"repository": "backend", "updated_at": null, "updated_by": null,
             "scripts": [], "error": null},
        ])
    );
    assert_eq!(server.get("/rooms/99/scripts").await.0, 404);

    // No sheet: the anchor's scope names the anchor only.
    let screen = instructions(&server, room, "anchor", "s1").await;
    assert!(
        screen.contains("Scripts review due for: frontend."),
        "{screen}"
    );
    let screen = instructions(&server, room, "room", "s2").await;
    assert!(
        screen.contains("Scripts review due for: frontend, backend."),
        "{screen}"
    );

    // Saved today: nothing about scripts.
    let data = server.tmp.path().join("root/data");
    let sheets = atreon_findings::ScriptSheets::new(data.clone());
    for name in ["frontend", "backend"] {
        sheets
            .save(
                &atreon_core::RepoId::new(name).unwrap(),
                vec![atreon_findings::Script {
                    command: "make run".into(),
                    engine: "make".into(),
                    description: "Run it".into(),
                }],
                "0000000000000000".into(),
                "agent:codex",
            )
            .unwrap();
    }
    let screen = instructions(&server, room, "room", "s3").await;
    assert!(!screen.contains("Scripts review"), "{screen}");
    assert!(!screen.contains("scripts save"), "{screen}");
    let (_, rows) = server.get(&path).await;
    assert_eq!(rows[0]["updated_by"], "agent:codex", "{rows}");
    assert_eq!(
        rows[0]["scripts"],
        json!([{"command": "make run", "engine": "make", "description": "Run it"}])
    );

    // From an earlier day: due only for the repository whose files changed.
    let (_, dto) = server.get(&format!("/rooms/{room}")).await;
    let git_program = atreon_workspace::Git::discover().unwrap();
    for member in dto["members"].as_array().unwrap() {
        let worktree = PathBuf::from(member["path"].as_str().unwrap());
        let file = data.join(format!(
            "scripts/{}.json",
            member["repo_id"].as_str().unwrap()
        ));
        let mut sheet: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        sheet["updated_at"] = json!("2026-01-01T00:00:00Z");
        sheet["fingerprint"] =
            json!(atreon_workspace::script_fingerprint(&git_program, &worktree).unwrap());
        fs::write(&file, sheet.to_string()).unwrap();
    }
    let screen = instructions(&server, room, "room", "s4").await;
    assert!(!screen.contains("Scripts review"), "{screen}");

    let backend = PathBuf::from(dto["members"][1]["path"].as_str().unwrap());
    fs::write(backend.join("Makefile"), "run:\n").unwrap();
    git(&backend, &["add", "Makefile"]);
    let screen = instructions(&server, room, "room", "s5").await;
    assert!(
        screen.contains("Scripts review due for: backend."),
        "{screen}"
    );

    // An unreadable sheet is shown as such and never due.
    fs::write(data.join("scripts/backend.json"), "{oops").unwrap();
    let screen = instructions(&server, room, "room", "s6").await;
    assert!(!screen.contains("Scripts review"), "{screen}");
    let (s, rows) = server.get(&path).await;
    assert_eq!(s, 200);
    assert!(
        rows[1]["error"].as_str().unwrap().contains("is invalid"),
        "{rows}"
    );
}

fn names(list: &Value) -> Vec<&str> {
    list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect()
}

fn q(path: &std::path::Path) -> String {
    url_encode(&path.display().to_string())
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_explorer_reads_and_edits_room_and_agent_files() {
    let server = start().await;
    server.ready_room().await;
    let home = server.tmp.path().join("root");
    let claude = server.tmp.path().join("skills-home/.claude");
    fs::create_dir_all(&claude).unwrap();
    fs::write(claude.join("settings.json"), "{}\n").unwrap();
    fs::write(claude.join(".credentials.json"), "{\"t\":1}").unwrap();

    let (s, places) = server.get("/files/places").await;
    assert_eq!(s, 200, "{places}");
    assert_eq!(places["home"], home.display().to_string());
    assert_eq!(places["agents"][0]["path"], claude.display().to_string());

    // Home shows rooms and the agents' folders, never data/ or repositories/.
    let (s, list) = server.get(&format!("/files/list?path={}", q(&home))).await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(names(&list), ["rooms", ".claude"], "{list}");
    assert_eq!(list["entries"][1]["target"], claude.display().to_string());
    assert!(list["parent"].is_null());
    for hidden in ["data", "data/manager.db", "repositories/frontend"] {
        let (s, _) = server
            .get(&format!("/files/list?path={}", q(&home.join(hidden))))
            .await;
        assert_eq!(s, 403, "{hidden}");
    }

    let (_, list) = server
        .get(&format!("/files/list?path={}", q(&home.join("rooms"))))
        .await;
    assert_eq!(names(&list), ["fix-login"]);
    let room_dir = home.join("rooms/fix-login");
    let (_, list) = server
        .get(&format!("/files/list?path={}", q(&room_dir)))
        .await;
    assert_eq!(names(&list), ["frontend", ".atreon"], "{list}");

    let worktree = room_dir.join("frontend");
    // A trailing slash is accepted.
    let (s, list) = server
        .get(&format!("/files/list?path={}/", q(&worktree)))
        .await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(names(&list), ["README.md"], ".git is hidden");
    assert_eq!(list["writable"], true);
    assert_eq!(list["parent"], room_dir.display().to_string());

    let readme = worktree.join("README.md");
    let (s, file) = server
        .get(&format!("/files/file?path={}", q(&readme)))
        .await;
    assert_eq!(s, 200, "{file}");
    assert_eq!(file["content"], "hi\n");
    assert_eq!(file["writable"], true);
    let version = file["version"].as_str().unwrap().to_owned();

    let body = json!({"path": readme, "version": version, "content": "hello\n"});
    let (s, saved) = server.put("/files/file", body.clone()).await;
    assert_eq!(s, 200, "{saved}");
    assert_eq!(fs::read_to_string(&readme).unwrap(), "hello\n");
    // Saving again with the old version is a conflict.
    let (s, err) = server.put("/files/file", body).await;
    assert_eq!(s, 409, "{err}");
    assert_eq!(err["error"]["code"], "file_changed");

    for bad in [
        format!("{}/../../../data/manager.db", worktree.display()),
        "/etc/passwd".into(),
        format!("{}/.git/config", worktree.display()),
        "relative/path".into(),
    ] {
        let (s, _) = server
            .get(&format!("/files/file?path={}", url_encode(&bad)))
            .await;
        assert!(s == 422 || s == 403, "{bad}: {s}");
    }

    let (s, list) = server
        .get(&format!("/files/list?path={}", q(&claude)))
        .await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(names(&list), ["settings.json"], "{list}");
    assert_eq!(list["parent"], home.display().to_string());
    let (s, _) = server
        .get(&format!(
            "/files/file?path={}",
            q(&claude.join(".credentials.json"))
        ))
        .await;
    assert_eq!(s, 403);

    let private = room_dir.join(".atreon");
    fs::write(private.join("note.md"), "n").unwrap();
    let (s, list) = server
        .get(&format!("/files/list?path={}", q(&private)))
        .await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(list["writable"], false);
    let (s, err) = server
        .put(
            "/files/file",
            json!({"path": private.join("note.md"), "version": "", "content": ""}),
        )
        .await;
    assert_eq!(s, 403, "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_explorer_creates_entries_without_replacing_existing_paths() {
    let server = start().await;
    server.ready_room().await;
    let room = server.tmp.path().join("root/rooms/fix-login");
    let tree = room.join("frontend");
    let create = |dir: PathBuf, name: &'static str, kind: &'static str| {
        server.post(
            "/files/entry",
            json!({ "dir": dir, "name": name, "kind": kind }),
        )
    };

    let (status, body) = create(tree.clone(), "new folder", "dir").await;
    assert_eq!(status, 201, "{body}");
    let folder = tree.join("new folder");
    assert!(folder.is_dir());
    let (status, body) = create(folder.clone(), "notes.md", "file").await;
    assert_eq!(status, 201, "{body}");
    let file = folder.join("notes.md");
    assert_eq!(body["path"], json!(file));
    assert!(fs::read(&file).unwrap().is_empty());

    fs::write(&file, "keep this").unwrap();
    assert_eq!(create(folder.clone(), "notes.md", "file").await.0, 409);
    assert_eq!(create(folder, "notes.md", "dir").await.0, 409);
    assert_eq!(fs::read_to_string(file).unwrap(), "keep this");

    assert_eq!(create(room, "outside.txt", "file").await.0, 403);
    assert_eq!(create(tree.clone(), ".git", "dir").await.0, 403);
    assert_eq!(create(tree.clone(), "nested/file", "file").await.0, 422);
    assert!(!tree.join("nested").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_explorer_uploads_and_downloads_files() {
    let server = start().await;
    server.ready_room().await;
    let room_dir = server.tmp.path().join("root/rooms/fix-login");
    let worktree = room_dir.join("frontend");
    let upload = |dir: &std::path::Path, name: &str, replace: bool, body: Vec<u8>| {
        let url = server.url(&format!(
            "/files/upload?dir={}&name={}&replace={replace}",
            q(dir),
            url_encode(name)
        ));
        let req = server.http.post(url).bearer_auth(&server.token).body(body);
        async move {
            let r = req.send().await.unwrap();
            let status = r.status().as_u16();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    let bytes: Vec<u8> = (0..=255u8).cycle().take(200_000).collect();
    let (s, body) = upload(&worktree, "logo one.bin", false, bytes.clone()).await;
    assert_eq!(s, 201, "{body}");
    assert_eq!(body["size"], 200_000);
    assert_eq!(fs::read(worktree.join("logo one.bin")).unwrap(), bytes);

    // An existing file is replaced only when asked.
    let (s, body) = upload(&worktree, "README.md", false, b"new".to_vec()).await;
    assert_eq!(s, 409, "{body}");
    assert_eq!(body["error"]["code"], "file_exists");
    assert_eq!(
        fs::read_to_string(worktree.join("README.md")).unwrap(),
        "hi\n"
    );
    let (s, _) = upload(&worktree, "README.md", true, b"new".to_vec()).await;
    assert_eq!(s, 201);
    assert_eq!(
        fs::read_to_string(worktree.join("README.md")).unwrap(),
        "new"
    );

    for (dir, name, code) in [
        (room_dir.join(".atreon"), "x.txt", 403),
        (room_dir.clone(), "x.txt", 403),
        (worktree.clone(), ".git", 403),
        (worktree.clone(), "..", 422),
    ] {
        let (s, body) = upload(&dir, name, false, b"x".to_vec()).await;
        assert_eq!(s, code, "{} {name}: {body}", dir.display());
    }
    // No temporary file is left behind.
    let left: Vec<_> = fs::read_dir(&worktree)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains("atreon-upload"))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // Files may name subfolders, which are created; they keep the rules.
    let (s, body) = upload(&worktree, "assets/img/a.txt", false, b"a".to_vec()).await;
    assert_eq!(s, 201, "{body}");
    assert_eq!(
        fs::read_to_string(worktree.join("assets/img/a.txt")).unwrap(),
        "a"
    );
    let (s, _) = upload(&worktree, "assets/.git/x", false, b"x".to_vec()).await;
    assert_eq!(s, 403);
    let (s, _) = upload(&worktree, "assets/../x", false, b"x".to_vec()).await;
    assert_eq!(s, 422);

    // A download is a one-time link fetched without the token.
    let server = &server;
    let link = |path: std::path::PathBuf| async move {
        server
            .post(
                "/files/download",
                json!({ "path": path.display().to_string() }),
            )
            .await
    };
    let (s, body) = link(worktree.join("logo one.bin")).await;
    assert_eq!(s, 200, "{body}");
    let url = format!("http://{}{}", server.addr, body["url"].as_str().unwrap());
    let r = server.http.get(&url).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let disposition = r.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(
        disposition.contains("filename*=UTF-8''logo%20one.bin"),
        "{disposition}"
    );
    assert_eq!(r.bytes().await.unwrap().to_vec(), bytes);
    let again = server.http.get(&url).send().await.unwrap();
    assert_eq!(again.status().as_u16(), 404);

    let (s, _) = link(worktree.join(".git/config")).await;
    assert_eq!(s, 403);
    let (s, _) = link(server.tmp.path().join("root/rooms")).await;
    assert_eq!(s, 422);

    // A folder comes as a ZIP archive, without `.git`.
    let (s, body) = link(worktree.clone()).await;
    assert_eq!(s, 200, "{body}");
    let url = format!("http://{}{}", server.addr, body["url"].as_str().unwrap());
    let zip = server
        .http
        .get(&url)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(&zip[..4], b"PK\x03\x04");
    assert_eq!(&zip[zip.len() - 22..zip.len() - 18], b"PK\x05\x06");
    let text = String::from_utf8_lossy(&zip);
    assert!(text.contains("frontend/assets/img/a.txt"));
    assert!(text.contains("frontend/README.md"));
    assert!(!text.contains("frontend/.git"));
    let saved = server.tmp.path().join("frontend.zip");
    fs::write(&saved, &zip).unwrap();
    if let Ok(out) = std::process::Command::new("python3")
        .args(["-c", "import sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print(z.read('frontend/assets/img/a.txt').decode())"])
        .arg(&saved)
        .output()
    {
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "a", "{}", String::from_utf8_lossy(&out.stderr));
    }

    // A whole room, too.
    let (s, body) = link(room_dir.clone()).await;
    assert_eq!(s, 200, "{body}");
    let url = format!("http://{}{}", server.addr, body["url"].as_str().unwrap());
    let zip = server
        .http
        .get(&url)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&zip).contains("fix-login/frontend/README.md"));

    // Search looks under the folder only.
    let (s, body) = server
        .get(&format!(
            "/files/search?path={}&q=A.TX",
            q(&worktree.join("assets"))
        ))
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(
        body["hits"][0]["path"],
        worktree.join("assets/img/a.txt").display().to_string()
    );
    assert_eq!(body["hits"].as_array().unwrap().len(), 1);
    let (_, body) = server
        .get(&format!("/files/search?path={}&q=config", q(&worktree)))
        .await;
    assert_eq!(body["hits"], json!([]), "{body}");
}

#[tokio::test]
async fn azure_connection_installs_the_agent_skill() {
    let server = start().await;
    let home = server.tmp.path().join("skills-home");
    let token = "a".repeat(52);
    let settings = json!({"organization": "contoso", "project": "Web App", "pat": token});
    let (s, body) = server.put("/integrations/azure-devops", settings).await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(
        body["skill_locations"],
        json!([
            "~/.claude/skills/atreon-azure",
            "~/.agents/skills/atreon-azure"
        ])
    );
    let text = fs::read_to_string(home.join(".claude/skills/atreon-azure/SKILL.md")).unwrap();
    assert!(text.contains("name: atreon-azure"), "{text}");
    assert!(text.contains(" azure show"), "{text}");
    assert!(!text.contains(&token), "the token never reaches the skill");

    let (_, list) = server.get("/integrations").await;
    let locations = list["azure_devops"]["skill_locations"].as_array().unwrap();
    assert_eq!(locations.len(), 2, "{list}");

    let (s, _) = server
        .delete("/integrations/azure-devops", json!(null))
        .await;
    assert_eq!(s, 204);
    assert!(!home.join(".claude/skills/atreon-azure").exists());
    assert!(!home.join(".agents/skills/atreon-azure").exists());
}

#[tokio::test]
async fn room_azure_links_are_listed_and_removed_one_by_one() {
    let server = start().await;
    let room = server.ready_room().await;
    let (s, body) = server.get(&format!("/rooms/{room}/azure")).await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body, json!({"links": []}));

    // A link written by `atreon azure link`, in the format of one link.
    let private = server.tmp.path().join("root/rooms/fix-login/.atreon");
    let snapshot = |root: u32| {
        json!({"root": root, "tree": false, "organization": "contoso", "project": "Web",
               "fetched_at": "2026-12-07T00:00:00Z", "items": [
                   {"id": root, "kind": "Bug", "title": "t", "state": "New", "assigned_to": null,
                    "parent": null, "depth": 0, "url": "u", "summary": null}]})
    };
    fs::write(
        private.join("azure.json"),
        json!({"links": [snapshot(1), snapshot(2)]}).to_string(),
    )
    .unwrap();

    let (_, body) = server.get(&format!("/rooms/{room}/azure")).await;
    assert_eq!(body["links"].as_array().unwrap().len(), 2, "{body}");
    let (s, body) = server
        .delete(&format!("/rooms/{room}/azure/1"), json!(null))
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["links"][0]["root"], 2);
    let (s, _) = server
        .delete(&format!("/rooms/{room}/azure/1"), json!(null))
        .await;
    assert_eq!(s, 404);
    let (s, _) = server
        .delete(&format!("/rooms/{room}/azure/2"), json!(null))
        .await;
    assert_eq!(s, 200);
    assert!(!private.join("azure.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_lists_the_ports_its_processes_listen_on() {
    let server = start().await;
    let room = server.ready_room().await;
    let (_, ports) = server.get(&format!("/rooms/{room}/ports")).await;
    assert_eq!(ports, json!([]));

    // A server started in the room's console.
    let (s, shell) = server
        .post(
            &format!("/rooms/{room}/console"),
            json!({"anchor": "frontend", "idempotency_key": "p1", "rows": 24, "cols": 120}),
        )
        .await;
    assert_eq!(s, 201, "{shell}");
    let shell_id = shell["id"].as_str().unwrap().to_owned();
    let mut ws = connect(&server, &shell_id, &server.token).await;
    recv(&mut ws).await.unwrap();
    send(&mut ws, json!({"type": "take_control"})).await;
    while recv(&mut ws).await.unwrap()["type"] != "control" {}
    let listen = "python3 -c \"import socket,time; s=socket.socket(); s.bind(('127.0.0.1',0)); \
                  s.listen(); print('PO'+'RT', s.getsockname()[1], 'END', flush=True); time.sleep(60)\"\r";
    send(
        &mut ws,
        json!({"type": "input", "data": B64.encode(listen)}),
    )
    .await;
    let mut screen = String::new();
    read_until(&mut ws, &mut screen, " END").await;
    let port: u64 = screen
        .split("PORT ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no port in {screen:?}"));

    let (s, ports) = server.get(&format!("/rooms/{room}/ports")).await;
    assert_eq!(s, 200, "{ports}");
    let found = ports.as_array().unwrap().iter().find(|p| p["port"] == port);
    let found = found.unwrap_or_else(|| panic!("{port} not in {ports}"));
    assert_eq!(found["address"], "127.0.0.1");
    assert!(
        found["process"].as_str().unwrap().starts_with("python"),
        "{found}"
    );

    server
        .post(&format!("/runs/{shell_id}/stop"), json!({}))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn room_changes_can_be_reviewed_accepted_and_rejected() {
    let server = start().await;
    let room = server.ready_room().await;
    let (_, dto) = server.get(&format!("/rooms/{room}")).await;
    let worktree = PathBuf::from(dto["members"][0]["path"].as_str().unwrap());
    fs::write(worktree.join("README.md"), "changed\n").unwrap();
    fs::write(worktree.join("new.txt"), "one\ntwo\n").unwrap();

    let (s, list) = server.get(&format!("/rooms/{room}/changes")).await;
    assert_eq!(s, 200, "{list}");
    let repo = &list[0];
    assert_eq!(repo["repo_id"], "frontend");
    let files = repo["uncommitted"].as_array().unwrap();
    let readme = files.iter().find(|f| f["path"] == "README.md").unwrap();
    assert_eq!(
        (readme["kind"].as_str(), readme["added"].as_u64()),
        (Some("modified"), Some(1))
    );
    let new = files.iter().find(|f| f["path"] == "new.txt").unwrap();
    assert_eq!(
        (new["kind"].as_str(), new["added"].as_u64()),
        (Some("untracked"), Some(2))
    );

    let url =
        format!("/rooms/{room}/changes/original?repo=frontend&path=README.md&scope=uncommitted");
    let (s, original) = server.get(&url).await;
    assert_eq!(s, 200, "{original}");
    assert_eq!(original, json!({"kind": "text", "content": "hi\n"}));
    // Only listed files: anything else is refused.
    let url = format!("/rooms/{room}/changes/original?repo=frontend&path=../x&scope=uncommitted");
    assert_eq!(server.get(&url).await.0, 422);

    let file = |path: &str| json!({"repo": "frontend", "path": path, "scope": "uncommitted"});
    let (s, b) = server
        .post(&format!("/rooms/{room}/changes/accept"), file("new.txt"))
        .await;
    assert_eq!(s, 200, "{b}");
    let (_, list) = server.get(&format!("/rooms/{room}/changes")).await;
    let new = list[0]["uncommitted"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "new.txt")
        .unwrap()
        .clone();
    assert_eq!(
        (new["kind"].as_str(), new["staged"].as_bool()),
        (Some("added"), Some(true))
    );

    // Rejecting keeps a copy in the room's .atreon/discarded.
    let (s, b) = server
        .post(&format!("/rooms/{room}/changes/reject"), file("README.md"))
        .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        fs::read_to_string(worktree.join("README.md")).unwrap(),
        "hi\n"
    );
    let backup = PathBuf::from(b["backup"].as_str().unwrap());
    assert!(
        backup.starts_with(worktree.parent().unwrap().join(".atreon/discarded")),
        "{backup:?}"
    );
    assert_eq!(fs::read_to_string(backup).unwrap(), "changed\n");
    let (s, _) = server
        .post(&format!("/rooms/{room}/changes/reject"), file("README.md"))
        .await;
    assert_eq!(s, 422, "nothing left to reject");
}

// ----- device simulator --------------------------------------------------------

async fn devices_socket(server: &Server, room: u64, token: &str) -> Ws {
    let url = format!("ws://{}/api/v1/rooms/{room}/devices/stream", server.addr);
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    send(&mut ws, json!({"t": "auth", "token": token})).await;
    ws
}

/// Reads messages until one satisfies `found`.
async fn receive(ws: &mut Ws, found: impl Fn(&Value) -> bool) -> Value {
    loop {
        let msg = recv(ws).await.expect("connection closed");
        if found(&msg) {
            return msg;
        }
    }
}

async fn open_device(ws: &mut Ws) -> u64 {
    send(ws, json!({"t": "open", "profile": "iphone", "url": ""})).await;
    let msg = receive(ws, |m| m["t"] == "opened" || m["t"] == "error").await;
    msg["id"].as_u64().unwrap_or_else(|| panic!("{msg}"))
}

async fn refused(ws: &mut Ws, expected: &str) {
    send(ws, json!({"t": "open", "profile": "iphone", "url": ""})).await;
    let msg = receive(ws, |m| m["t"] == "opened" || m["t"] == "error").await;
    let message = msg["message"].as_str().unwrap_or_default();
    assert!(message.contains(expected), "{msg}");
}

async fn second_room(server: &Server) -> u64 {
    let (status, room) = server
        .post(
            "/rooms",
            json!({"title": "Other room",
                   "repositories": [{"repo_id": "frontend", "base_ref": "origin/main"}]}),
        )
        .await;
    assert_eq!(status, 201, "{room}");
    room["id"].as_u64().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn device_simulator_settings_and_refusals() {
    let fake = Fake::default();
    fake.set_installed(false);
    let server = start_with(fake.clone()).await;
    let room = server.ready_room().await;

    let (status, body) = server.get("/integrations").await;
    assert_eq!(status, 200);
    let sim = &body["device_simulator"];
    assert_eq!(sim["installed"], false);
    assert_eq!(sim["enabled"], false);
    assert_eq!(sim["version"], Value::Null);
    assert_eq!((&sim["limit"], &sim["rooms"]), (&json!(2), &json!([])));

    let put = "/integrations/device-simulator";
    let (status, body) = server.put(put, json!({"enabled": true})).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("not_installed"))
    );

    // A bad token or an unknown room ends the stream.
    for (room, token) in [(room, "0".repeat(64)), (999, server.token.clone())] {
        let mut ws = devices_socket(&server, room, &token).await;
        assert_eq!(recv(&mut ws).await.unwrap()["t"], "error");
        assert!(recv(&mut ws).await.is_none());
    }

    let mut ws = devices_socket(&server, room, &server.token).await;
    let state = receive(&mut ws, |m| m["t"] == "state").await;
    assert_eq!(state["enabled"], false);
    assert_eq!(state["profiles"]["iphone"]["w"], 393);
    refused(&mut ws, "turned off").await;

    fake.set_installed(true);
    let (status, body) = server.put(put, json!({"enabled": true})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["enabled"], true);
    assert_eq!(body["version"], "159.0.1.2");
    fake.set_installed(false);
    refused(&mut ws, "not installed").await;
    fake.set_installed(true);

    open_device(&mut ws).await;
    let (status, body) = server.put(put, json!({"enabled": false})).await;
    assert_eq!(status, 200);
    assert_eq!(body["rooms"], json!([]));
    receive(&mut ws, |m| m["t"] == "state" && m["in_use"] == 0).await;

    // Chrome is not an agent, and unknown tools stay unknown.
    let (_, tools) = server.get("/tools").await;
    assert!(!tools.to_string().contains("chrome"));
    let size = json!({"rows": 24, "cols": 80});
    let (status, _) = server.post("/tools/shell/install", size.clone()).await;
    assert_eq!(status, 404);
    let (status, body) = server.post("/tools/google-chrome/install", size).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("already_installed"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_belong_to_their_room_and_leave_with_it() {
    let fake = Fake::default();
    let server = start_with(fake.clone()).await;
    let first = server.ready_room().await;
    let other = second_room(&server).await;
    let (status, _) = server
        .put("/integrations/device-simulator", json!({"enabled": true}))
        .await;
    assert_eq!(status, 200);

    let mut a = devices_socket(&server, first, &server.token).await;
    let mut b = devices_socket(&server, other, &server.token).await;
    let x = open_device(&mut a).await;
    let y = open_device(&mut b).await;
    assert_ne!(x, y);
    // The limit is for the whole instance.
    refused(&mut a, "At most 2").await;

    // Another room's device can be neither seen nor controlled. The answer
    // to the message after them shows they were handled.
    for message in [
        json!({"t": "text", "id": y, "text": "stolen"}),
        json!({"t": "go", "id": y, "url": "localhost:1"}),
        json!({"t": "close", "id": y}),
        json!({"t": "watch", "id": y}),
        json!({"t": "nonsense"}),
    ] {
        send(&mut a, message).await;
    }
    receive(&mut a, |m| m["t"] == "error").await;
    assert!(fake.calls("Input.insertText").is_empty());
    assert!(fake.calls("Page.navigate").is_empty());
    assert!(fake.calls("Target.disposeBrowserContext").is_empty());
    let (_, body) = server.get("/integrations").await;
    assert_eq!(
        body["device_simulator"]["rooms"].as_array().unwrap().len(),
        2
    );

    let (status, body) = server
        .post(&format!("/rooms/{other}/close"), json!({}))
        .await;
    assert_eq!(status, 200, "{body}");
    receive(&mut b, |m| m["t"] == "state" && m["devices"] == json!([])).await;
    receive(&mut a, |m| m["t"] == "state" && m["in_use"] == 1).await;
    // A closed room opens nothing.
    refused(&mut b, "not ready").await;

    let (status, body) = server
        .delete(
            &format!("/rooms/{first}"),
            json!({"confirm": first.to_string(), "stop_runs": true}),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    receive(&mut a, |m| m["t"] == "state" && m["in_use"] == 0).await;
}

// ----- room browser --------------------------------------------------------------

async fn browser_socket(server: &Server, room: u64, token: &str) -> Ws {
    let url = format!("ws://{}/api/v1/rooms/{room}/browser/stream", server.addr);
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    send(&mut ws, json!({"t": "auth", "token": token})).await;
    ws
}

async fn enable_browser(server: &Server, enabled: bool) -> Value {
    let (status, body) = server
        .put("/integrations/room-browser", json!({"enabled": enabled}))
        .await;
    assert_eq!(status, 200, "{body}");
    body
}

/// Waits for the room's browser to be gone.
async fn closed(ws: &mut Ws) {
    receive(ws, |m| m["t"] == "state" && m["devices"] == json!([])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn room_browser_settings_and_refusals() {
    let fake = Fake::default();
    fake.set_installed(false);
    let server = start_with(fake.clone()).await;
    let room = server.ready_room().await;

    let (_, body) = server.get("/integrations").await;
    let browser = &body["room_browser"];
    assert_eq!(browser["installed"], false);
    assert_eq!(browser["enabled"], false);
    assert_eq!(
        (&browser["limit"], &browser["rooms"]),
        (&json!(3), &json!([]))
    );
    let (status, body) = server
        .put("/integrations/room-browser", json!({"enabled": true}))
        .await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("not_installed"))
    );

    // A bad token or an unknown room ends the stream.
    for (room, token) in [(room, "0".repeat(64)), (999, server.token.clone())] {
        let mut ws = browser_socket(&server, room, &token).await;
        assert_eq!(recv(&mut ws).await.unwrap()["t"], "error");
        assert!(recv(&mut ws).await.is_none());
    }

    let mut ws = browser_socket(&server, room, &server.token).await;
    let state = receive(&mut ws, |m| m["t"] == "state").await;
    assert_eq!(state["enabled"], false);
    refused(&mut ws, "browser is turned off").await;

    fake.set_installed(true);
    let body = enable_browser(&server, true).await;
    assert_eq!(body["enabled"], true);
    assert_eq!(body["version"], "159.0.1.2");
    open_device(&mut ws).await;
    let (_, body) = server.get("/integrations").await;
    assert_eq!(body["room_browser"]["rooms"][0]["id"], room);
    assert_eq!(body["device_simulator"]["enabled"], false);
    assert_eq!(body["device_simulator"]["rooms"], json!([]));

    // The simulator's switch does not reach it.
    let (status, _) = server
        .put("/integrations/device-simulator", json!({"enabled": false}))
        .await;
    assert_eq!(status, 200);
    let (_, body) = server.get("/integrations").await;
    assert_eq!(body["room_browser"]["rooms"].as_array().unwrap().len(), 1);

    let body = enable_browser(&server, false).await;
    assert_eq!(body["rooms"], json!([]));
    closed(&mut ws).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_browser_ends_with_its_room() {
    let fake = Fake::default();
    let server = start_with(fake.clone()).await;
    let room = server.ready_room().await;
    let other = second_room(&server).await;
    enable_browser(&server, true).await;
    let rooms = async || {
        let (_, body) = server.get("/integrations").await;
        body["room_browser"]["rooms"].as_array().unwrap().len()
    };

    let mut a = browser_socket(&server, room, &server.token).await;
    let mut b = browser_socket(&server, other, &server.token).await;
    open_device(&mut a).await;
    open_device(&mut b).await;
    assert_eq!(fake.launches(), 2);

    // Closed, and then not ready.
    let (status, body) = server
        .post(&format!("/rooms/{other}/close"), json!({}))
        .await;
    assert_eq!(status, 200, "{body}");
    closed(&mut b).await;
    assert_eq!(rooms().await, 1);
    refused(&mut b, "not ready").await;

    // Only a closed room is released; it has no browser left to end.
    let (status, body) = server
        .post(&format!("/rooms/{other}/release"), json!({}))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(rooms().await, 1);

    let (status, body) = server
        .delete(
            &format!("/rooms/{room}"),
            json!({"confirm": room.to_string(), "stop_runs": true}),
        )
        .await;
    assert_eq!(status, 204, "{body}");
    closed(&mut a).await;
    assert_eq!(rooms().await, 0);

    let (status, pre) = server
        .post(
            "/rooms",
            json!({"title": "Try", "pre_room": true,
                   "repositories": [{"repo_id": "frontend", "base_ref": "origin/main"}]}),
        )
        .await;
    assert_eq!(status, 201, "{pre}");
    let id = pre["id"].as_u64().unwrap();
    let mut c = browser_socket(&server, id, &server.token).await;
    open_device(&mut c).await;
    let (status, body) = server
        .post(&format!("/rooms/{id}/discard"), json!({}))
        .await;
    assert!(status == 204, "{status} {body}");
    closed(&mut c).await;
    assert_eq!(rooms().await, 0);
}
