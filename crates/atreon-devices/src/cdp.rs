//! Chrome DevTools Protocol over the debugging pipe: JSON messages, each
//! ended by a NUL byte.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::DeviceError;

/// How long a command may take unless the caller says otherwise.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

/// Something Chrome reported on its own.
#[derive(Debug)]
pub(crate) struct Event {
    pub(crate) method: String,
    pub(crate) params: Value,
    pub(crate) session: Option<String>,
}

type Reply = Result<Value, DeviceError>;
/// `None` once Chrome is gone.
type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Reply>>>>>;

fn lock(waiting: &Waiting) -> MutexGuard<'_, Option<HashMap<u64, oneshot::Sender<Reply>>>> {
    waiting.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone)]
pub(crate) struct Cdp {
    out: mpsc::UnboundedSender<Vec<u8>>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
}

impl Cdp {
    /// Speaks to Chrome over `reader` and `writer`. The receiver ends when
    /// Chrome closes the pipe.
    pub(crate) fn new(
        reader: Box<dyn AsyncRead + Send + Unpin>,
        mut writer: Box<dyn AsyncWrite + Send + Unpin>,
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (out, mut queued) = mpsc::unbounded_channel::<Vec<u8>>();
        let (events, received) = mpsc::unbounded_channel();
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        tokio::spawn(async move {
            while let Some(message) = queued.recv().await {
                if writer.write_all(&message).await.is_err() || writer.flush().await.is_err() {
                    break;
                }
            }
        });
        let replies = waiting.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(reader);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(0, &mut buf).await {
                    Ok(n) if n > 0 && buf.last() == Some(&0) => {}
                    _ => break,
                }
                let Ok(mut message) = serde_json::from_slice::<Value>(&buf[..buf.len() - 1]) else {
                    continue;
                };
                if let Some(id) = message["id"].as_u64() {
                    let Some(tx) = lock(&replies).as_mut().and_then(|w| w.remove(&id)) else {
                        continue;
                    };
                    let reply = match message.get("error") {
                        Some(e) => Err(DeviceError::Chrome(
                            e["message"].as_str().unwrap_or("command failed").to_owned(),
                        )),
                        None => Ok(message["result"].take()),
                    };
                    let _ = tx.send(reply);
                } else if let Some(method) = message["method"].as_str() {
                    let event = Event {
                        method: method.to_owned(),
                        session: message["sessionId"].as_str().map(str::to_owned),
                        params: message["params"].take(),
                    };
                    if events.send(event).is_err() {
                        break;
                    }
                }
            }
            // Dropping the senders fails every command still waiting.
            lock(&replies).take();
        });
        let cdp = Self {
            out,
            waiting,
            next: Arc::new(AtomicU64::new(0)),
        };
        (cdp, received)
    }

    pub(crate) fn is_closed(&self) -> bool {
        lock(&self.waiting).is_none()
    }

    fn write(&self, id: u64, method: &str, params: Value, session: Option<&str>) {
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        let _ = self.out.send(bytes);
    }

    /// Sends a command without waiting for the answer. An open JavaScript
    /// dialog can stall input, so input never waits.
    pub(crate) fn send(&self, method: &str, params: Value, session: Option<&str>) {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.write(id, method, params, session);
    }

    /// Sends a command now; the answer is awaited with [`Pending::within`].
    /// Commands are written in the order of these calls.
    pub(crate) fn request(
        &self,
        method: &'static str,
        params: Value,
        session: Option<&str>,
    ) -> Pending {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        if let Some(waiting) = lock(&self.waiting).as_mut() {
            waiting.insert(id, tx);
            self.write(id, method, params, session);
        }
        Pending {
            method,
            id,
            rx,
            waiting: self.waiting.clone(),
        }
    }

    pub(crate) async fn call(
        &self,
        method: &'static str,
        params: Value,
        session: Option<&str>,
    ) -> Reply {
        self.request(method, params, session).within(TIMEOUT).await
    }
}

pub(crate) struct Pending {
    method: &'static str,
    id: u64,
    rx: oneshot::Receiver<Reply>,
    waiting: Waiting,
}

impl Pending {
    pub(crate) async fn within(mut self, limit: Duration) -> Reply {
        match tokio::time::timeout(limit, &mut self.rx).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Err(DeviceError::Stopped),
            Err(_) => Err(DeviceError::Timeout(self.method)),
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(waiting) = lock(&self.waiting).as_mut() {
            waiting.remove(&self.id);
        }
    }
}
