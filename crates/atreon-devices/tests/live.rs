//! Against a real Google Chrome, so ignored by default:
//! `cargo test -p atreon-devices --test live -- --ignored`.
//! `ATREON_TEST_CHROME` names another program than the installed one.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atreon_devices::{Browsers, Chrome, ClientMessage, DeviceError, Manager, Outgoing, Viewer};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout_at};

const PATIENCE: Duration = Duration::from_secs(30);

/// The tests time their gestures, so one Chrome at a time.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What the served pages told about themselves.
#[derive(Default)]
struct Site {
    reports: Mutex<Vec<Value>>,
    version: AtomicU32,
    /// Path, user agent and `sec-ch-ua` of each request.
    heads: Mutex<Vec<[String; 3]>>,
}

/// Values the desktop page keeps, which must never reach the disk.
const COOKIE: &str = "cookie-7f3a9c2e51d04b";
const STORED: &str = "storage-4b8d1e06a2c97f";

/// A page for a mouse and a keyboard. It tells its state ten times a second.
const DESK: &str = r#"<!doctype html><meta charset=utf-8>
<style>body{margin:0;font:20px monospace}body>*{position:absolute;margin:0;box-sizing:border-box}
#b{left:20px;top:20px;width:120px;height:40px}#t{left:20px;top:80px;width:400px;height:30px}
#i{left:20px;top:140px;width:240px;height:30px}#s{left:20px;top:200px;width:200px;height:40px}
#box{left:500px;top:20px;width:200px;height:100px;overflow:auto}a{left:500px;top:140px;width:200px;height:40px}
#p{left:500px;top:200px;width:200px;height:40px}#al{left:500px;top:260px;width:200px;height:40px}</style>
<button id=b>Button</button><div id=t>alpha bravo charlie</div><input id=i>
<select id=s><option>one</option><option>two</option><option>three</option></select>
<div id=box><div style="height:2000px">scroll</div></div><a href="/desk?tab" target=_blank>Open tab</a>
<button id=p>Sign in</button><button id=al>Alert</button>"#;

const DESK_SCRIPT: &str = r#"
const seen = { hover: 0, clicks: [], menus: 0, keys: [], wheel: null };
b.onmouseover = () => seen.hover++;
b.onclick = (e) => seen.clicks.push(e.detail);
b.oncontextmenu = (e) => { e.preventDefault(); seen.menus++; };
addEventListener('keydown', (e) => seen.keys.push([e.key, e.ctrlKey, e.shiftKey, e.altKey].join()));
box.addEventListener('wheel', (e) => { seen.wheel = [e.deltaY > 0, e.shiftKey]; });
p.onclick = () => window.open('/popup', 'sign', 'width=300,height=400');
al.onclick = () => alert('hello');
const middle = (el) => { const r = el.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; };
setInterval(() => report({ ...seen, ua: navigator.userAgent, brands: JSON.stringify(navigator.userAgentData?.brands),
  w: innerWidth, h: innerHeight, dpr: devicePixelRatio, sel: String(getSelection()), value: i.value,
  chosen: s.value, open: s.matches(':open'), options: [...s.options].map(middle),
  marked: s.hasAttribute('data-atreon-open'), style: s.getAttribute('style'), scrolled: box.scrollTop,
  cookie: document.cookie, stored: localStorage.secret ?? null }), 100);
"#;

const REPORT: &str = r#"
const report = async (more = {}) => fetch('/report', { method: 'POST', body: JSON.stringify({
  page: location.pathname + location.search, h: innerHeight,
  pad: document.querySelector('header') ? getComputedStyle(document.querySelector('header')).paddingTop : null,
  standalone: matchMedia('(display-mode: standalone)').matches, browser: matchMedia('(display-mode: browser)').matches,
  ...more }) });
"#;

fn page(path: &str) -> (&'static str, &'static str, String) {
    let html = "text/html; charset=utf-8";
    let style = "<style>body{margin:0}header{padding-top:calc(14px + env(safe-area-inset-top));height:20px}\
                 button,input{position:absolute;left:20px;width:200px;height:50px;margin:0}\
                 #b{top:100px}#i{top:170px}#p{top:240px}</style>";
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    match route {
        "/demo" => {
            let fit = if query.contains("cover") {
                ",viewport-fit=cover"
            } else {
                ""
            };
            let bar = if query.contains("tr") {
                "<meta name=\"apple-mobile-web-app-status-bar-style\" content=\"black-translucent\">"
            } else {
                ""
            };
            let body = format!(
                "<!doctype html><meta charset=utf-8>\
                 <meta name=viewport content=\"width=device-width,initial-scale=1{fit}\">{bar}{style}\
                 <header></header><button id=b>Tap</button><input id=i><button id=p>Sign in</button>\
                 <script>{REPORT}let taps = 0, signed = false;\
                 const tell = () => report({{ taps, signed, value: i.value }});\
                 b.onclick = () => {{ taps++; tell(); }}; i.oninput = tell;\
                 p.onclick = () => window.open('/popup', 'sign', 'width=300,height=400');\
                 onmessage = () => {{ signed = true; tell(); }};\
                 onload = onresize = tell;</script>"
            );
            ("200 OK", html, body)
        }
        "/desk" => (
            "200 OK",
            html,
            format!(
                "{DESK}<script>{REPORT}\
                 document.cookie = 'probe={COOKIE};max-age=9999'; localStorage.secret = '{STORED}';\
                 {DESK_SCRIPT}</script>"
            ),
        ),
        "/links" => (
            "200 OK",
            html,
            format!(
                "<!doctype html><meta name=viewport content=\"width=device-width\">{style}\
                 <style>a{{position:absolute;left:20px;top:100px;width:200px;height:50px}}</style>\
                 <a href=/tab target=_blank>Open</a><button id=p>Tell</button>\
                 <script>{REPORT}let taps = 0; const kept = Math.random(); onload = () => report({{ kept, taps }});\
                 p.onclick = () => {{ taps++; report({{ kept, taps }}); }};</script>"
            ),
        ),
        "/tab" => (
            "200 OK",
            html,
            format!(
                "<!doctype html><meta name=viewport content=\"width=device-width\">\
                 <script>{REPORT}onpageshow = () => report();</script>"
            ),
        ),
        "/touch" => (
            "200 OK",
            html,
            format!(
                "<!doctype html><meta name=viewport content=\"width=device-width\">\
                 <style>html,body{{margin:0;height:100%;touch-action:none}}</style>\
                 <script>{REPORT}const log = []; onload = () => report({{ log }});\
                 for (const type of ['touchstart', 'touchmove', 'touchend', 'touchcancel'])\
                 addEventListener(type, e => {{ log.push([type, e.touches.length,\
                 [...e.changedTouches].map(t => Math.round(t.clientX))]); report({{ log }}); }});</script>"
            ),
        ),
        "/nag" => (
            "200 OK",
            html,
            "<!doctype html><script>onload = () => { for (;;) alert('again'); };</script>".into(),
        ),
        "/popup" => (
            "200 OK",
            html,
            format!(
                "<!doctype html><meta name=viewport content=\"width=device-width\">{style}\
                 <button id=b>Allow</button><script>{REPORT}onload = () => report();\
                 b.onclick = () => {{ opener.postMessage('ok', '*'); window.close(); }};</script>"
            ),
        ),
        "/cache" => (
            "200 OK",
            html,
            format!(
                "<!doctype html><script src=/asset.js></script><script>{REPORT}\
                 if (!localStorage.s) {{ document.cookie = 'session=yes;max-age=9999'; localStorage.s = 'yes';\
                 navigator.serviceWorker.register('/sw.js'); }}\
                 setTimeout(async () => report({{ asset, cookie: document.cookie, ls: localStorage.s,\
                 caches: (await caches.keys()).length,\
                 workers: (await navigator.serviceWorker.getRegistrations()).length }}), 1000);</script>"
            ),
        ),
        "/sw.js" => (
            "200 OK",
            "text/javascript",
            "oninstall=e=>e.waitUntil(caches.open('c').then(c=>c.put('/x',new Response('old'))).then(()=>skipWaiting()));\
             onactivate=e=>e.waitUntil(clients.claim())"
                .into(),
        ),
        _ => ("404 Not Found", html, String::new()),
    }
}

fn serve(site: Arc<Site>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let site = site.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut request = String::new();
                if reader.read_line(&mut request).is_err() {
                    return;
                }
                let mut length = 0;
                let (mut agent, mut brands) = (String::new(), String::new());
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    let (name, value) = line.split_once(':').unwrap_or_default();
                    match name.to_ascii_lowercase().as_str() {
                        "content-length" => length = value.trim().parse().unwrap_or(0),
                        "user-agent" => agent = value.trim().to_owned(),
                        "sec-ch-ua" => brands = value.trim().to_owned(),
                        _ => {}
                    }
                    line.clear();
                }
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                if path != "/report" {
                    let head = [path.clone(), agent, brands];
                    site.heads.lock().unwrap().push(head);
                }
                let (status, kind, body, cache) = if path == "/report" {
                    let mut body = vec![0; length];
                    if reader.read_exact(&mut body).is_ok()
                        && let Ok(report) = serde_json::from_slice(&body)
                    {
                        site.reports.lock().unwrap().push(report);
                    }
                    ("200 OK", "text/plain", String::new(), "no-store")
                } else if path == "/asset.js" {
                    let version = site.version.load(Ordering::SeqCst);
                    let body = format!("window.asset = {version};");
                    ("200 OK", "text/javascript", body, "max-age=86400")
                } else {
                    let (status, kind, body) = page(&path);
                    (status, kind, body, "no-store")
                };
                let _ = write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nCache-Control: {cache}\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

struct Client {
    viewer: Viewer,
    site: Arc<Site>,
}

impl Client {
    fn send(&self, message: Value) {
        self.viewer
            .handle(serde_json::from_value::<ClientMessage>(message).unwrap());
    }

    /// Reads until a message satisfies `found`, acknowledging frames.
    async fn until(&self, what: &str, found: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let out = timeout_at(deadline, self.viewer.next())
                .await
                .unwrap_or_else(|_| panic!("never: {what}"))
                .unwrap();
            match out {
                Outgoing::Frame(frame) => self.send(json!({"t": "ack", "id": frame[0]})),
                Outgoing::Text(text) => {
                    let message: Value = serde_json::from_str(&text).unwrap();
                    assert_ne!(message["t"], "error", "{what}: {message}");
                    if found(&message) {
                        return message;
                    }
                }
            }
        }
    }

    async fn frame(&self) -> Arc<Vec<u8>> {
        loop {
            if let Outgoing::Frame(frame) = self.viewer.next().await.unwrap() {
                self.send(json!({"t": "ack", "id": frame[0]}));
                return frame;
            }
        }
    }

    /// Waits for the newest report of `page` to satisfy `found`.
    async fn page(&self, page: &str, found: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let last = self
                .site
                .reports
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|r| r["page"] == page)
                .cloned();
            if let Some(report) = &last
                && found(report)
            {
                return report.clone();
            }
            assert!(Instant::now() < deadline, "{page}: {last:?}");
            sleep(Duration::from_millis(50)).await;
        }
    }

    async fn tap(&self, id: u8, x: u32, y: u32) {
        let points = json!([{"x": x, "y": y, "id": 1}]);
        self.send(json!({"t": "touch", "id": id, "kind": "touchStart", "points": points}));
        sleep(Duration::from_millis(60)).await;
        self.send(json!({"t": "touch", "id": id, "kind": "touchEnd", "points": []}));
    }
}

/// Command lines of running processes that mention `needle`.
fn processes(needle: &Path) -> Vec<String> {
    let needle = needle.to_str().unwrap();
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .map(|c| String::from_utf8_lossy(&c).replace('\0', " "))
        .filter(|c| c.contains(needle))
        .collect()
}

async fn gone(profile: &Path) {
    let deadline = Instant::now() + PATIENCE;
    while profile.exists() || !processes(profile).is_empty() {
        assert!(
            Instant::now() < deadline,
            "left: {} {:?}",
            profile.exists(),
            processes(profile)
        );
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Google Chrome"]
async fn drives_a_real_chrome() {
    let _alone = ONE_AT_A_TIME.lock().await;
    let program = std::env::var_os("ATREON_TEST_CHROME")
        .map_or_else(|| "/opt/google/chrome/chrome".into(), PathBuf::from);
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("device-simulator");
    let manager = Manager::new(tmp.path().to_owned(), Arc::new(Chrome::at(program)));
    manager.set_enabled(true).unwrap();
    let site = Arc::new(Site::default());
    site.version.store(1, Ordering::SeqCst);
    let port = serve(site.clone());
    let c = Client {
        viewer: manager.attach(1),
        site: site.clone(),
    };
    let url = |page: &str| format!("localhost:{port}{page}");

    // Two devices opened at once, and no third.
    let (one, two) = (
        c.viewer.reserve("r").unwrap(),
        c.viewer.reserve("r").unwrap(),
    );
    assert!(matches!(
        c.viewer.reserve("r").map(|_| ()),
        Err(DeviceError::Limit(2))
    ));
    let (first, second) = (url("/demo?one"), url("/demo?two"));
    let (a, b) = tokio::join!(one.open("iphone", &first), two.open("pixel", &second));
    let (a, b) = (a.unwrap(), b.unwrap());
    c.page("/demo?one", |r| r["h"] == 659).await;
    c.page("/demo?two", |r| r["h"] == 792).await;
    println!("PASS two devices");

    c.send(json!({"t": "watch", "id": a}));
    let frame = c.frame().await;
    assert_eq!((frame[0], &frame[1..3]), (a, &[0xff, 0xd8][..]));

    c.tap(a, 120, 125).await;
    c.page("/demo?one", |r| r["taps"] == 1).await;
    println!("PASS tap");

    c.tap(a, 120, 195).await;
    sleep(Duration::from_millis(200)).await;
    c.send(json!({"t": "text", "id": a, "text": "hola ñ"}));
    c.send(json!({"t": "key", "id": a, "key": "Backspace"}));
    c.page("/demo?one", |r| r["value"] == "hola ").await;
    c.send(json!({"t": "hit", "id": a, "n": 1, "x": 120, "y": 195}));
    let hit = c.until("hit", |m| m["t"] == "hit").await;
    assert_eq!(hit["text"], true);
    c.send(json!({"t": "hit", "id": a, "n": 2, "x": 120, "y": 125}));
    let hit = c.until("hit", |m| m["t"] == "hit" && m["n"] == 2).await;
    assert_eq!(hit["text"], false);
    println!("PASS typing and field detection");

    c.tap(a, 120, 265).await;
    c.until("popup on top", |m| m["devices"][0]["popup"] == true)
        .await;
    c.page("/popup", |_| true).await;
    sleep(Duration::from_millis(500)).await;
    c.tap(a, 120, 125).await;
    c.until("popup gone", |m| m["devices"][0]["popup"] == false)
        .await;
    c.page("/demo?one", |r| r["signed"] == true).await;
    println!("PASS popup");

    // Installed apps: where the page draws.
    let sizes: [(u8, &str, &str, u32, &str); 5] = [
        (a, "iphone", "/demo?cover&tr", 852, "73px"),
        (a, "iphone", "/demo?cover", 793, "14px"),
        (a, "iphone", "/demo?plain", 759, "14px"),
        (b, "pixel", "/demo?cover", 872, "14px"),
        (b, "pixel", "/demo?plain&two", 848, "14px"),
    ];
    for (id, name, at, h, pad) in sizes {
        c.send(json!({"t": "profile", "id": id, "profile": name, "standalone": true}));
        c.send(json!({"t": "go", "id": id, "url": url(at)}));
        let found = c.page(at, |r| r["h"] == h && r["pad"] == pad).await;
        assert_eq!(
            (&found["standalone"], &found["browser"]),
            (&json!(true), &json!(false)),
            "{name} {at}"
        );
        println!("PASS {name} {at}: {h} {pad}");
    }
    c.send(json!({"t": "profile", "id": b, "profile": "pixel", "standalone": false}));
    c.page("/demo?plain&two", |r| r["h"] == 792 && r["browser"] == true)
        .await;

    // Clearing the cache keeps the sign-in.
    let shown = |asset: u32, caches: u32| {
        move |r: &Value| r["asset"] == asset && r["caches"] == caches && r["workers"] == caches
    };
    c.send(json!({"t": "go", "id": b, "url": url("/cache")}));
    c.page("/cache", shown(1, 1)).await;
    site.version.store(2, Ordering::SeqCst);
    site.reports.lock().unwrap().clear();
    c.send(json!({"t": "reload", "id": b}));
    c.page("/cache", shown(1, 1)).await;
    site.reports.lock().unwrap().clear();
    c.send(json!({"t": "clear", "id": b}));
    c.until("cleared", |m| m["t"] == "cleared" && m["id"] == b)
        .await;
    let after = c.page("/cache", shown(2, 0)).await;
    assert_eq!(after["cookie"], "session=yes");
    assert_eq!(after["ls"], "yes");
    println!("PASS cache cleared, cookies kept");

    // A new tab has nowhere to go back to, so Back closes it.
    c.send(json!({"t": "profile", "id": a, "profile": "iphone", "standalone": false}));
    // Leaving PWA mode reloads; wait for it, so it does not undo what follows.
    c.page("/demo?plain", |r| r["h"] == 659 && r["browser"] == true)
        .await;
    c.send(json!({"t": "watch", "id": a}));
    c.send(json!({"t": "go", "id": a, "url": url("/links")}));
    let opener = c.page("/links", |r| r["taps"] == 0).await;
    sleep(Duration::from_millis(500)).await;
    c.tap(a, 120, 125).await;
    c.until("new tab", |m| m["devices"][0]["popup"] == true)
        .await;
    c.page("/tab", |_| true).await;
    // With history of its own, Back stays in the tab.
    c.send(json!({"t": "go", "id": a, "url": url("/tab?next")}));
    c.page("/tab?next", |_| true).await;
    site.reports.lock().unwrap().retain(|r| r["page"] != "/tab");
    c.send(json!({"t": "back", "id": a}));
    c.page("/tab", |_| true).await;
    sleep(Duration::from_millis(300)).await;
    c.send(json!({"t": "back", "id": a}));
    c.until("tab closed", |m| m["devices"][0]["popup"] == false)
        .await;
    sleep(Duration::from_millis(500)).await;
    c.tap(a, 120, 265).await;
    let after = c.page("/links", |r| r["taps"] == 1).await;
    assert_eq!(after["kept"], opener["kept"], "the opener was reloaded");
    println!("PASS back closes a new tab");

    // One finger of two lifts.
    c.send(json!({"t": "go", "id": a, "url": url("/touch")}));
    c.page("/touch", |r| r["log"] == json!([])).await;
    sleep(Duration::from_millis(500)).await;
    let (left, right) = (
        json!({"x": 50, "y": 100, "id": 1}),
        json!({"x": 200, "y": 100, "id": 2}),
    );
    let touch = |kind: &str, points: Value| {
        c.send(json!({"t": "touch", "id": a, "kind": kind, "points": points}));
    };
    // The newest entry of `kind` once one leaves `down` fingers.
    let logged = async |kind: &str, down: u32| {
        let found = |r: &Value| {
            r["log"]
                .as_array()
                .is_some_and(|log| log.iter().any(|e| e[0] == kind && e[1] == down))
        };
        let report = c.page("/touch", found).await;
        let log = report["log"].as_array().unwrap();
        log.iter()
            .rfind(|e| e[0] == kind && e[1] == down)
            .unwrap()
            .clone()
    };
    touch("touchStart", json!([left]));
    logged("touchstart", 1).await;
    touch("touchStart", json!([left, right]));
    logged("touchstart", 2).await;
    touch("touchEnd", json!([left]));
    assert_eq!(logged("touchend", 1).await[2], json!([50]));
    touch("touchMove", json!([{"x": 210, "y": 100, "id": 2}]));
    assert_eq!(logged("touchmove", 1).await[2], json!([210]));
    touch("touchEnd", json!([]));
    assert_eq!(logged("touchend", 0).await[2], json!([210]));
    println!("PASS one of two fingers lifted");

    // A page that keeps asking is closed all the same.
    c.send(json!({"t": "watch", "id": b}));
    c.send(json!({"t": "go", "id": b, "url": url("/nag")}));
    c.until("dialog", |m| m["t"] == "dialog").await;
    c.send(json!({"t": "close", "id": b}));
    c.until("closed while asking", |m| m["in_use"] == 1).await;
    let b = c
        .viewer
        .reserve("r")
        .unwrap()
        .open("pixel", &url("/demo?again"))
        .await
        .unwrap();
    c.page("/demo?again", |r| r["h"] == 792).await;
    println!("PASS closed with a dialog open");

    // Chrome leaves with the last device.
    assert!(profile.exists() && !processes(&profile).is_empty());
    c.send(json!({"t": "close", "id": a}));
    c.send(json!({"t": "close", "id": b}));
    gone(&profile).await;
    println!("PASS stopped with the last device");

    c.viewer
        .reserve("r")
        .unwrap()
        .open("iphone", "")
        .await
        .unwrap();
    manager.shutdown().await;
    gone(&profile).await;
    println!("PASS nothing left after shutdown");
}

impl Client {
    #[allow(clippy::too_many_arguments)]
    fn mouse(
        &self,
        kind: &str,
        x: f64,
        y: f64,
        button: &str,
        buttons: u32,
        clicks: u32,
        mods: u32,
    ) {
        self.send(
            json!({"t": "mouse", "id": 0, "kind": kind, "x": x, "y": y, "button": button,
            "buttons": buttons, "clicks": clicks, "mods": mods}),
        );
    }

    /// Moves there and clicks `times` times with the left button.
    async fn click(&self, x: f64, y: f64, times: u32) {
        self.mouse("move", x, y, "none", 0, 0, 0);
        for n in 1..=times {
            self.mouse("down", x, y, "left", 1, n, 0);
            self.mouse("up", x, y, "left", 0, n, 0);
        }
        sleep(Duration::from_millis(100)).await;
    }

    /// Presses and releases a key.
    fn press(&self, key: &str, code: &str, vk: u32, mods: u32) {
        let text = (key.chars().count() == 1 && mods & 7 == 0).then_some(key);
        for down in [true, false] {
            self.send(
                json!({"t": "stroke", "id": 0, "down": down, "key": key, "code": code,
                "vk": vk, "mods": mods, "repeat": false, "location": 0, "text": text}),
            );
        }
    }

    /// Opens the select of `page` with the mouse and clicks its `option`.
    async fn choose(&self, page: &str, option: usize, value: &str) {
        self.click(120.0, 220.0, 1).await;
        let open = self.page(page, |r| r["open"] == true).await;
        let at = &open["options"][option];
        let (x, y) = (at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
        sleep(Duration::from_millis(200)).await;
        self.click(x, y, 1).await;
        let after = self
            .page(page, |r| r["chosen"] == value && r["marked"] == false)
            .await;
        assert_eq!(after["style"], Value::Null, "its style came back");
    }
}

/// Every file under `dir`; one Chrome removes meanwhile is skipped.
fn files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => files(&entry.path(), found),
            Ok(kind) if kind.is_file() => found.push(entry.path()),
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Google Chrome"]
async fn drives_a_desktop_browser() {
    let _alone = ONE_AT_A_TIME.lock().await;
    const CTRL: u32 = 2;
    const SHIFT: u32 = 8;
    let program = std::env::var_os("ATREON_TEST_CHROME")
        .map_or_else(|| "/opt/google/chrome/chrome".into(), PathBuf::from);
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("browsers/1");
    let browsers = Browsers::new(tmp.path().to_owned(), Arc::new(Chrome::at(program)));
    browsers.set_enabled(true).unwrap();
    let site = Arc::new(Site::default());
    let port = serve(site.clone());
    let url = |page: &str| format!("localhost:{port}{page}");
    let client = |room| Client {
        viewer: browsers.attach(room),
        site: site.clone(),
    };
    let (c, other) = (client(1), client(2));
    for (client, page) in [(&c, "/desk"), (&other, "/tab")] {
        let ticket = client.viewer.reserve("r").unwrap();
        assert_eq!(ticket.open("", &url(page)).await.unwrap(), 0);
    }
    c.send(json!({"t": "watch", "id": 0}));
    let frame = c.frame().await;
    assert_eq!((frame[0], &frame[1..3]), (0, &[0xff, 0xd8][..]));

    let first = c.page("/desk", |r| r["w"] == 1280 && r["h"] == 800).await;
    for text in [&first["ua"], &first["brands"]] {
        let text = text.as_str().unwrap();
        assert!(
            text.contains("Chrome") && !text.contains("Headless"),
            "{text}"
        );
    }
    println!("PASS user agent");

    c.click(80.0, 40.0, 3).await;
    let clicked = c.page("/desk", |r| r["clicks"] == json!([1, 2, 3])).await;
    assert!(clicked["hover"].as_u64().unwrap() > 0);
    c.mouse("down", 80.0, 40.0, "right", 2, 1, 0);
    c.mouse("up", 80.0, 40.0, "right", 0, 1, 0);
    c.page("/desk", |r| r["menus"] == 1).await;
    println!("PASS hover, double, triple and right click");

    // A drag across the text selects it; a double click takes one word.
    c.mouse("move", 22.0, 92.0, "none", 0, 0, 0);
    c.mouse("down", 22.0, 92.0, "left", 1, 1, 0);
    c.mouse("move", 100.0, 92.0, "left", 1, 0, 0);
    c.mouse("up", 100.0, 92.0, "left", 0, 1, 0);
    c.page("/desk", |r| {
        r["sel"].as_str().is_some_and(|s| s.starts_with("alpha"))
    })
    .await;
    sleep(Duration::from_millis(600)).await;
    c.click(115.0, 92.0, 2).await;
    c.page("/desk", |r| {
        r["sel"].as_str().map(str::trim) == Some("bravo")
    })
    .await;
    c.send(json!({"t": "copy", "id": 0}));
    let copied = c.until("copied", |m| m["t"] == "copied").await;
    assert_eq!(copied["text"].as_str().map(str::trim), Some("bravo"));
    println!("PASS drag selection, double click and copy");

    c.mouse("move", 600.0, 70.0, "none", 0, 0, 0);
    c.send(json!({"t": "wheel", "id": 0, "x": 600, "y": 70, "dx": 0, "dy": 200, "mods": 0}));
    c.page("/desk", |r| {
        r["scrolled"].as_f64() > Some(0.0) && r["wheel"] == json!([true, false])
    })
    .await;
    c.send(json!({"t": "wheel", "id": 0, "x": 600, "y": 70, "dx": 0, "dy": 50, "mods": SHIFT}));
    c.page("/desk", |r| r["wheel"][1] == true).await;
    println!("PASS wheel");

    c.click(100.0, 155.0, 1).await;
    for (key, code, vk) in [("o", "KeyO", 79), ("n", "KeyN", 78), ("e", "KeyE", 69)] {
        c.press(key, code, vk, 0);
    }
    c.page("/desk", |r| r["value"] == "one").await;
    c.press("Home", "Home", 36, 0);
    c.send(json!({"t": "text", "id": 0, "text": "two "}));
    c.page("/desk", |r| r["value"] == "two one").await;
    c.press("End", "End", 35, 0);
    c.press("ArrowLeft", "ArrowLeft", 37, SHIFT);
    c.press("Backspace", "Backspace", 8, 0);
    c.page("/desk", |r| r["value"] == "two on").await;
    c.press("z", "KeyZ", 90, CTRL);
    c.page("/desk", |r| r["value"] == "two one").await;
    // The selection is read before the key cuts it, and one Ctrl+Z undoes
    // the cut alone.
    c.press("a", "KeyA", 65, CTRL);
    c.send(json!({"t": "copy", "id": 0}));
    c.press("x", "KeyX", 88, CTRL);
    let cut = c.until("cut", |m| m["t"] == "copied").await;
    assert_eq!(cut["text"], "two one");
    c.page("/desk", |r| r["value"] == "").await;
    c.press("z", "KeyZ", 90, CTRL);
    c.page("/desk", |r| r["value"] == "two one").await;
    sleep(Duration::from_millis(300)).await;
    c.page("/desk", |r| r["value"] == "two one").await;
    c.press("Z", "KeyZ", 90, CTRL | SHIFT);
    c.page("/desk", |r| r["value"] == "").await;
    c.press("y", "KeyY", 89, CTRL);
    c.press("a", "KeyA", 65, CTRL);
    c.press("k", "KeyK", 75, 0);
    let typed = c.page("/desk", |r| r["value"] == "k").await;
    let keys = typed["keys"].as_array().unwrap();
    assert!(keys.contains(&json!("a,true,false,false")), "{keys:?}");
    assert!(
        keys.contains(&json!("ArrowLeft,false,true,false")),
        "{keys:?}"
    );
    c.press("Tab", "Tab", 9, 0);
    c.press("ArrowDown", "ArrowDown", 40, 0);
    c.page("/desk", |r| r["chosen"] == "two").await;
    println!("PASS keyboard with modifiers");

    c.press("Escape", "Escape", 27, 0);
    c.choose("/desk", 2, "three").await;
    c.choose("/desk", 0, "one").await;
    println!("PASS select by mouse");

    c.send(json!({"t": "size", "id": 0, "w": 900, "h": 500, "dpr": 2, "reveal": true}));
    c.until("resized", |m| m["devices"][0]["w"] == 900).await;
    c.page("/desk", |r| r["w"] == 900 && r["h"] == 500 && r["dpr"] == 2)
        .await;
    println!("PASS resize");

    // A new tab lies on top; Back closes it, having nowhere to go.
    c.click(550.0, 160.0, 1).await;
    c.until("new tab", |m| m["devices"][0]["popup"] == true)
        .await;
    c.page("/desk?tab", |r| r["w"] == 900).await;
    sleep(Duration::from_millis(500)).await;
    c.choose("/desk?tab", 1, "two").await;
    c.send(json!({"t": "back", "id": 0}));
    c.until("tab closed", |m| m["devices"][0]["popup"] == false)
        .await;
    sleep(Duration::from_millis(500)).await;
    c.click(550.0, 220.0, 1).await;
    c.until("popup", |m| m["devices"][0]["popup"] == true).await;
    c.page("/popup", |_| true).await;
    sleep(Duration::from_millis(500)).await;
    c.click(120.0, 125.0, 1).await;
    c.until("popup gone", |m| m["devices"][0]["popup"] == false)
        .await;
    println!("PASS popup and Back");

    let heads = site.heads.lock().unwrap().clone();
    for path in ["/desk", "/desk?tab", "/popup"] {
        let [_, agent, brands] = heads.iter().find(|h| h[0] == path).unwrap();
        assert!(
            agent.contains("Chrome/") && !agent.contains("Headless"),
            "{agent}"
        );
        assert!(
            brands.contains("Chrom") && !brands.contains("Headless"),
            "{brands}"
        );
    }
    println!("PASS clean headers from the first request");

    sleep(Duration::from_millis(500)).await;
    c.click(550.0, 280.0, 1).await;
    let dialog = c.until("dialog", |m| m["t"] == "dialog").await;
    assert_eq!(dialog["message"], "hello");
    c.send(json!({"t": "dialog", "id": 0, "accept": true}));
    c.until("answered", |m| m["t"] == "dialog_closed").await;
    println!("PASS dialog");

    c.send(json!({"t": "go", "id": 0, "url": url("/tab?next")}));
    c.page("/tab?next", |_| true).await;
    let reloaded = |page: &str| site.reports.lock().unwrap().retain(|r| r["page"] != page);
    reloaded("/desk");
    c.send(json!({"t": "back", "id": 0}));
    c.page("/desk", |_| true).await;
    reloaded("/tab?next");
    c.send(json!({"t": "forward", "id": 0}));
    c.page("/tab?next", |_| true).await;
    reloaded("/desk");
    c.send(json!({"t": "back", "id": 0}));
    let kept = c.page("/desk", |_| true).await;
    assert!(kept["cookie"].as_str().unwrap().contains(COOKIE), "{kept}");
    assert_eq!(kept["stored"], STORED);
    println!("PASS back and forward");

    // Chrome writes cookies and storage to disk within half a minute, if it
    // is going to.
    sleep(Duration::from_secs(35)).await;
    let mut found = Vec::new();
    files(&profile, &mut found);
    assert!(!found.is_empty(), "Chrome has a profile");
    for path in &found {
        let bytes = std::fs::read(path).unwrap_or_default();
        for secret in [COOKIE, STORED] {
            let wide: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for needle in [secret.as_bytes(), &wide] {
                assert!(
                    !bytes.windows(needle.len()).any(|w| w == needle),
                    "{secret} is in {}",
                    path.display()
                );
            }
        }
    }
    println!("PASS no cookie or local storage in {} files", found.len());

    browsers.close_room(1);
    gone(&profile).await;
    let second = tmp.path().join("browsers/2");
    assert!(second.exists() && !processes(&second).is_empty());
    println!("PASS closed with its room, the other stays");
    browsers.shutdown().await;
    gone(&second).await;
    println!("PASS nothing left after shutdown");
}
