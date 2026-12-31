//! A stand-in Chrome on in-memory pipes, for tests: it answers the commands
//! the manager sends and reports what a test tells it to.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, duplex};
use tokio::sync::mpsc;

use crate::chrome::{Connection, Launcher};

/// A command the fake received.
#[derive(Debug, Clone)]
pub struct Sent {
    pub method: String,
    pub session: String,
    pub params: Value,
}

enum Order {
    Command(Value),
    Emit(Value),
    Die,
}

#[derive(Default)]
struct Script {
    missing: bool,
    muted: Vec<String>,
    history_index: usize,
    navigate_error: Option<String>,
    log: Vec<Sent>,
    launched: Vec<(PathBuf, Vec<String>)>,
    /// What every `Runtime.evaluate` returns.
    evaluation: Value,
    ids: usize,
    orders: Option<mpsc::UnboundedSender<Order>>,
}

#[derive(Default, Clone)]
pub struct Fake(Arc<Mutex<Script>>);

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    fn script(&self) -> MutexGuard<'_, Script> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn set_installed(&self, installed: bool) {
        self.script().missing = !installed;
    }

    /// Never answers `method` from now on.
    pub fn mute(&self, method: &str) {
        self.script().muted.push(method.to_owned());
    }

    pub fn unmute(&self) {
        self.script().muted.clear();
    }

    /// The history position every page reports.
    pub fn set_history_index(&self, index: usize) {
        self.script().history_index = index;
    }

    /// Navigations fail with `error` from now on.
    pub fn fail_navigation(&self, error: &str) {
        self.script().navigate_error = Some(error.to_owned());
    }

    pub fn launches(&self) -> usize {
        self.script().launched.len()
    }

    /// The profile and extra flags of each launch.
    pub fn launched(&self) -> Vec<(PathBuf, Vec<String>)> {
        self.script().launched.clone()
    }

    /// The value every script returns from now on.
    pub fn set_evaluation(&self, value: Value) {
        self.script().evaluation = value;
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.script().log.clone()
    }

    /// The commands named `method`.
    pub fn calls(&self, method: &str) -> Vec<Sent> {
        let mut sent = self.sent();
        sent.retain(|s| s.method == method);
        sent
    }

    /// Reports an event, as Chrome would on its own.
    pub fn emit(&self, method: &str, params: Value, session: &str) {
        let mut event = json!({"method": method, "params": params});
        if !session.is_empty() {
            event["sessionId"] = session.into();
        }
        self.order(Order::Emit(event));
    }

    /// Ends the running browser.
    pub fn die(&self) {
        self.order(Order::Die);
    }

    fn order(&self, order: Order) {
        if let Some(orders) = &self.script().orders {
            let _ = orders.send(order);
        }
    }

    fn next_id(&self) -> usize {
        let mut script = self.script();
        script.ids += 1;
        script.ids
    }

    /// The events and the answer to one command.
    fn answer(&self, command: &Value) -> Vec<Value> {
        let method = command["method"].as_str().unwrap_or_default().to_owned();
        let session = command["sessionId"].as_str().unwrap_or_default().to_owned();
        let params = command["params"].clone();
        let muted = {
            let mut script = self.script();
            script.log.push(Sent {
                method: method.clone(),
                session: session.clone(),
                params: params.clone(),
            });
            script.muted.contains(&method)
        };
        if muted {
            return Vec::new();
        }
        let mut out = Vec::new();
        let result = match method.as_str() {
            "Target.createBrowserContext" => {
                json!({"browserContextId": format!("C{}", self.next_id())})
            }
            "Target.createTarget" => {
                let target = format!("T{}", self.next_id());
                out.push(
                    json!({"method": "Target.targetCreated", "params": {"targetInfo": {
                    "targetId": target, "type": "page", "url": params["url"],
                    "browserContextId": params["browserContextId"]}}}),
                );
                json!({"targetId": target})
            }
            "Target.attachToTarget" => {
                json!({"sessionId": format!("S-{}", params["targetId"].as_str().unwrap_or_default())})
            }
            "Runtime.evaluate" => json!({"result": {"value": self.script().evaluation.clone()}}),
            "Page.getNavigationHistory" => {
                json!({"currentIndex": self.script().history_index})
            }
            "Page.navigate" => match &self.script().navigate_error {
                Some(error) => json!({"errorText": error}),
                None => json!({}),
            },
            "Target.closeTarget" => {
                out.push(json!({"method": "Target.targetDestroyed",
                    "params": {"targetId": params["targetId"]}}));
                json!({})
            }
            _ => json!({}),
        };
        out.push(json!({"id": command["id"], "result": result}));
        if method == "Page.startScreencast" {
            out.push(
                json!({"method": "Page.screencastFrame", "sessionId": session,
                "params": {"data": "anBlZw==", "sessionId": 1}}),
            );
        }
        out
    }

    async fn serve(self, mut orders: mpsc::UnboundedReceiver<Order>, mut writer: DuplexStream) {
        while let Some(order) = orders.recv().await {
            let messages = match order {
                Order::Command(command) => {
                    let messages = self.answer(&command);
                    if command["method"] == "Browser.close" {
                        break;
                    }
                    messages
                }
                Order::Emit(event) => vec![event],
                Order::Die => break,
            };
            for message in messages {
                let mut bytes = message.to_string().into_bytes();
                bytes.push(0);
                if writer.write_all(&bytes).await.is_err() {
                    return;
                }
            }
        }
    }
}

impl Launcher for Fake {
    fn installed(&self) -> bool {
        !self.script().missing
    }

    fn version(&self) -> Option<String> {
        self.installed().then(|| "159.0.1.2".to_owned())
    }

    fn launch(&self, profile: &Path, extra: &[String]) -> io::Result<Connection> {
        let (writer, commands) = duplex(1 << 20);
        let (answers, reader) = duplex(1 << 20);
        let (tx, rx) = mpsc::unbounded_channel();
        {
            let mut script = self.script();
            script.launched.push((profile.to_owned(), extra.to_vec()));
            script.orders = Some(tx.clone());
        }
        tokio::spawn(async move {
            let mut commands = BufReader::new(commands);
            let mut buf = Vec::new();
            while matches!(commands.read_until(0, &mut buf).await, Ok(1..)) {
                buf.pop();
                if let Ok(command) = serde_json::from_slice(&buf)
                    && tx.send(Order::Command(command)).is_err()
                {
                    break;
                }
                buf.clear();
            }
        });
        tokio::spawn(self.clone().serve(rx, answers));
        Ok(Connection {
            reader: Box::new(reader),
            writer: Box::new(writer),
            process: None,
        })
    }
}
