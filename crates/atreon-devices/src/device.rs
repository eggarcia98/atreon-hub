//! One simulated device. Its task owns the stack of pages (popups lie on
//! top of their opener) and is the only one to change the emulation or the
//! screencast, so two changes never overlap.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::DeviceError;
use crate::cdp::Cdp;
use crate::manager::{Shared, View};
use crate::protocol::CustomFrame;

const PROBE: &str = include_str!("probe.js");
const PWA: &str = include_str!("pwa.js");
const SELECT: &str = include_str!("select.js");

const IOS: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
const ANDROID: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Mobile Safari/537.36";

/// How long a change of emulation may take.
const EMULATE: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// A page may still be painting when it says it loaded.
const PROBE_AGAIN: Duration = Duration::from_millis(1200);

/// Safe areas of an app on the home screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Insets {
    pub top: u32,
    pub bottom: u32,
}

/// A frame the client measured itself (its own screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Custom {
    pub w: u32,
    pub h: u32,
    pub dpr: u32,
    pub inset: Insets,
}

fn clamp(n: Option<f64>, min: u32, max: u32) -> u32 {
    let n = n.map(f64::round).filter(|n| *n != 0.0 && !n.is_nan());
    n.map_or(min, |n| n.clamp(f64::from(min), f64::from(max)) as u32)
}

impl From<CustomFrame> for Custom {
    fn from(c: CustomFrame) -> Self {
        let inset = c.inset.unwrap_or_default();
        Self {
            w: clamp(c.w, 240, 1200),
            h: clamp(c.h, 160, 1400),
            dpr: clamp(c.dpr, 1, 3),
            inset: Insets {
                top: clamp(inset.top, 0, 100),
                bottom: clamp(inset.bottom, 0, 100),
            },
        }
    }
}

/// The view of a room browser's tab, as its client measured it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Size {
    w: u32,
    h: u32,
    dpr: f64,
}

impl Default for Size {
    fn default() -> Self {
        Self {
            w: 1280,
            h: 800,
            dpr: 1.0,
        }
    }
}

impl Size {
    pub(crate) fn clamped(w: f64, h: f64, dpr: f64) -> Self {
        Self {
            w: w.round().clamp(320.0, 1920.0) as u32,
            h: h.round().clamp(200.0, 1200.0) as u32,
            dpr: dpr.clamp(1.0, 2.0),
        }
    }

    /// The page fills the whole view: no phone bars or safe areas.
    fn layout(self) -> Layout {
        Layout {
            w: self.w,
            h: self.h,
            dpr: self.dpr,
            rt: 0,
            rb: 0,
            under: false,
            insets: Insets { top: 0, bottom: 0 },
            screen: (self.w, self.h),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileId {
    Iphone,
    Pixel,
    Screen,
    /// The room browser's only one; no client can ask a device for it.
    Desktop,
}

pub(crate) struct Profile {
    pub(crate) name: &'static str,
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) dpr: f64,
    ua: &'static str,
    /// Height the phone's browser bars take.
    pub(crate) top: u32,
    pub(crate) bottom: u32,
    pub(crate) inset: Insets,
    pub(crate) android: bool,
}

impl ProfileId {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "iphone" => Some(Self::Iphone),
            "pixel" => Some(Self::Pixel),
            "screen" => Some(Self::Screen),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Iphone => "iphone",
            Self::Pixel => "pixel",
            Self::Screen => "screen",
            Self::Desktop => "desktop",
        }
    }

    pub(crate) fn get(self) -> Profile {
        let phone = |name, w, h, dpr, ua, top, bottom, inset: (u32, u32), android| Profile {
            name,
            w,
            h,
            dpr,
            ua,
            top,
            bottom,
            inset: Insets {
                top: inset.0,
                bottom: inset.1,
            },
            android,
        };
        match self {
            Self::Iphone => phone("iPhone 16", 393, 852, 3.0, IOS, 59, 134, (59, 34), false),
            Self::Pixel => phone("Pixel 9", 412, 924, 2.625, ANDROID, 108, 24, (52, 24), true),
            Self::Screen => phone("This screen", 390, 700, 2.0, IOS, 0, 0, (0, 0), false),
            Self::Desktop => phone("Desktop", 1280, 800, 1.0, "", 0, 0, (0, 0), false),
        }
    }
}

/// What the page asked for and the colours behind the system bars.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Meta {
    cover: bool,
    translucent: bool,
    pub(crate) bg: [u8; 3],
    pub(crate) color: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) w: u32,
    pub(crate) h: u32,
    dpr: f64,
    pub(crate) rt: u32,
    pub(crate) rb: u32,
    pub(crate) under: bool,
    insets: Insets,
    screen: (u32, u32),
}

/// Where the page draws. An installed app on iOS is under the status bar
/// only when it asks (`viewport-fit=cover` and a black-translucent status
/// bar); Android never is at the top. Without `viewport-fit=cover` the
/// bottom safe area is left out of the page too.
pub(crate) fn layout(
    profile: ProfileId,
    standalone: bool,
    custom: Option<Custom>,
    meta: Option<&Meta>,
) -> Layout {
    let p = profile.get();
    let mut out = Layout {
        w: custom.map_or(p.w, |c| c.w),
        h: 0,
        dpr: custom.map_or(p.dpr, |c| f64::from(c.dpr)),
        rt: 0,
        rb: 0,
        under: false,
        insets: Insets { top: 0, bottom: 0 },
        screen: custom.map_or((p.w, p.h), |c| (c.w, c.h)),
    };
    if !standalone && custom.is_none() {
        out.h = p.h - p.top - p.bottom;
        return out;
    }
    let full = out.screen.1;
    let inset = custom.map_or(p.inset, |c| c.inset);
    let cover = meta.is_some_and(|m| m.cover);
    out.under = !p.android && cover && meta.is_some_and(|m| m.translucent);
    out.rt = if out.under { 0 } else { inset.top };
    out.rb = if cover { 0 } else { inset.bottom };
    out.h = full - out.rt - out.rb;
    out.insets = Insets {
        top: if out.under { inset.top } else { 0 },
        bottom: if cover { inset.bottom } else { 0 },
    };
    out
}

/// An `http` or `https` address. Without a scheme, this machine means
/// `http` and anything else `https`.
pub fn address(raw: &str) -> Result<String, DeviceError> {
    let invalid = |m: &str| DeviceError::Invalid(m.to_owned());
    let raw = raw.trim();
    if raw.len() > 4096 {
        return Err(invalid("The address is too long."));
    }
    let has_scheme = raw
        .split_once("://")
        .is_some_and(|(s, _)| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphabetic()));
    let full = if has_scheme {
        raw.to_owned()
    } else {
        let local = ["localhost", "127.", "["]
            .iter()
            .any(|p| raw.to_ascii_lowercase().starts_with(p));
        format!("{}://{raw}", if local { "http" } else { "https" })
    };
    let url = url::Url::parse(&full).map_err(|_| invalid("That is not a web address."))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("Only http and https addresses."));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(invalid("That is not a web address."));
    }
    Ok(url.into())
}

pub(crate) enum Command {
    Popup {
        target: String,
        url: String,
    },
    Destroyed(String),
    Url {
        target: String,
        url: String,
    },
    /// The top page parsed (`settled` false) or finished loading.
    Loaded {
        session: String,
        settled: bool,
    },
    Probed {
        session: String,
        meta: Meta,
    },
    Back,
    /// The answer to what `Back` asked: whether the page on top has nothing
    /// to go back to.
    History {
        session: String,
        first: bool,
    },
    /// Somebody started or stopped watching.
    Watched,
    Profile {
        profile: Option<ProfileId>,
        standalone: bool,
        reveal: bool,
        custom: Option<Custom>,
    },
    /// The phone that lent its size left.
    Restore,
    /// A room browser's view changed size.
    Size {
        size: Size,
        reveal: bool,
    },
    Forward,
}

struct Page {
    target: String,
    url: String,
    session: String,
    /// The installed-app script, when added.
    script: Option<String>,
}

pub(crate) struct Device {
    pub(crate) shared: Arc<Shared>,
    pub(crate) cdp: Cdp,
    /// Tells this device from a later one with the same id.
    pub(crate) uid: u64,
    profile: ProfileId,
    before: ProfileId,
    standalone: bool,
    custom: Option<Custom>,
    /// The room browser's view.
    size: Size,
    meta: Option<Meta>,
    stack: Vec<Page>,
    commands: mpsc::WeakUnboundedSender<Command>,
}

impl Device {
    pub(crate) fn new(
        shared: Arc<Shared>,
        cdp: Cdp,
        uid: u64,
        profile: ProfileId,
        commands: mpsc::WeakUnboundedSender<Command>,
    ) -> Self {
        Self {
            shared,
            cdp,
            uid,
            profile,
            before: ProfileId::Iphone,
            standalone: false,
            custom: None,
            size: Size::default(),
            meta: None,
            stack: Vec::new(),
            commands,
        }
    }

    /// Takes the first page, says how that went, then serves commands until
    /// the device is closed.
    pub(crate) async fn run(
        mut self,
        target: String,
        mut commands: mpsc::UnboundedReceiver<Command>,
        ready: oneshot::Sender<Result<(), DeviceError>>,
    ) {
        let first = self.adopt(target, "about:blank".into()).await;
        let failed = first.is_err();
        if ready.send(first).is_err() || failed {
            return;
        }
        while let Some(command) = commands.recv().await {
            self.apply(command).await;
        }
    }

    fn session(&self) -> Option<String> {
        self.stack.last().map(|p| p.session.clone())
    }

    fn desktop(&self) -> bool {
        self.profile == ProfileId::Desktop
    }

    fn layout(&self) -> Layout {
        if self.desktop() {
            return self.size.layout();
        }
        layout(
            self.profile,
            self.standalone,
            self.custom,
            self.meta.as_ref(),
        )
    }

    fn publish(&self) {
        let layout = self.layout();
        self.shared.publish(
            self.uid,
            View {
                profile: self.profile,
                standalone: self.standalone,
                layout,
                meta: self.meta.clone(),
                url: self.stack.last().map(|p| p.url.clone()).unwrap_or_default(),
                popup: self.stack.len() > 1,
            },
            self.stack.iter().map(|p| p.session.clone()).collect(),
        );
    }

    async fn adopt(&mut self, target: String, url: String) -> Result<(), DeviceError> {
        let attached = self
            .cdp
            .call(
                "Target.attachToTarget",
                json!({"targetId": target, "flatten": true}),
                None,
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or_else(|| DeviceError::Chrome("no session for the page".into()))?
            .to_owned();
        if let Some(covered) = self.session() {
            self.cdp
                .send("Page.stopScreencast", json!({}), Some(&covered));
        }
        self.stack.push(Page {
            target,
            url,
            session: session.clone(),
            script: None,
        });
        self.publish();
        // A page that opens with a dialog answers none of this until the
        // dialog is closed, so a silent page is not an error.
        let enabled = self
            .cdp
            .request("Page.enable", json!({}), Some(&session))
            .within(EMULATE)
            .await;
        if self.desktop() {
            self.select_menus(&session);
        }
        self.pwa().await;
        self.emulate().await;
        self.publish();
        self.probe(Duration::ZERO);
        match enabled {
            Err(DeviceError::Stopped) => Err(DeviceError::Stopped),
            _ => Ok(()),
        }
    }

    /// Chrome draws a `<select>`'s menu outside the page, so the video
    /// would miss it. Nothing is awaited: a dialog may hold the page.
    fn select_menus(&self, session: &str) {
        self.cdp.send(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source": SELECT}),
            Some(session),
        );
        // A popup may have loaded already.
        self.cdp.send(
            "Runtime.evaluate",
            json!({"expression": SELECT}),
            Some(session),
        );
    }

    /// Adds or removes the installed-app script of the top page.
    async fn pwa(&mut self) {
        let ios = !self.profile.get().android;
        let standalone = self.standalone;
        let Some(page) = self.stack.last_mut() else {
            return;
        };
        if let Some(identifier) = page.script.take() {
            let _ = self
                .cdp
                .request(
                    "Page.removeScriptToEvaluateOnNewDocument",
                    json!({"identifier": identifier}),
                    Some(&page.session),
                )
                .within(EMULATE)
                .await;
        }
        if standalone {
            let added = self
                .cdp
                .request(
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({"source": format!("{}({ios})", PWA.trim_end())}),
                    Some(&page.session),
                )
                .within(EMULATE)
                .await;
            page.script = added
                .ok()
                .and_then(|r| r["identifier"].as_str().map(str::to_owned));
        }
    }

    async fn emulate(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let p = self.profile.get();
        let l = self.layout();
        let on = |method, params| self.cdp.request(method, params, Some(&session));
        let focus = || {
            on(
                "Emulation.setFocusEmulationEnabled",
                json!({"enabled": true}),
            )
        };
        // A desktop page is Chrome as it is, at the size of the tab.
        let mut sent = if self.desktop() {
            vec![
                on(
                    "Emulation.setDeviceMetricsOverride",
                    json!({"width": l.w, "height": l.h, "deviceScaleFactor": l.dpr,
                           "mobile": false}),
                ),
                focus(),
            ]
        } else {
            let platform = if p.android { "Linux armv81" } else { "iPhone" };
            vec![
                on(
                    "Emulation.setDeviceMetricsOverride",
                    json!({"width": l.w, "height": l.h, "screenWidth": l.screen.0,
                           "screenHeight": l.screen.1, "deviceScaleFactor": l.dpr,
                           "mobile": true}),
                ),
                on(
                    "Emulation.setTouchEmulationEnabled",
                    json!({"enabled": true, "maxTouchPoints": 5}),
                ),
                on(
                    "Emulation.setUserAgentOverride",
                    json!({"userAgent": p.ua, "platform": platform}),
                ),
                on(
                    "Emulation.setSafeAreaInsetsOverride",
                    json!({"insets": l.insets}),
                ),
                focus(),
            ]
        };
        sent.extend(self.screencast(&session, l));
        let deadline = tokio::time::Instant::now() + EMULATE;
        for pending in sent {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if let Err(e @ DeviceError::Chrome(_)) = pending.within(left).await {
                eprintln!("{}: {e}", self.shared.label());
            }
        }
    }

    /// Stops the video of the page and starts it again if somebody watches.
    fn screencast(&self, session: &str, l: Layout) -> Vec<crate::cdp::Pending> {
        let mut sent = vec![
            self.cdp
                .request("Page.stopScreencast", json!({}), Some(session)),
        ];
        if self.shared.watched(self.uid) {
            let scale = l.dpr.min(2.0);
            sent.push(self.cdp.request(
                "Page.startScreencast",
                json!({"format": "jpeg", "quality": 75,
                       "maxWidth": (f64::from(l.w) * scale).round() as u32,
                       "maxHeight": (f64::from(l.h) * scale).round() as u32}),
                Some(session),
            ));
        }
        sent
    }

    /// Asks the page about itself, apart: a page that is navigating may
    /// never answer.
    fn probe(&self, delay: Duration) {
        // Only a phone's frame depends on what the page says.
        if self.desktop() {
            return;
        }
        let (Some(session), cdp, commands) =
            (self.session(), self.cdp.clone(), self.commands.clone())
        else {
            return;
        };
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let reply = cdp
                .request(
                    "Runtime.evaluate",
                    json!({"expression": PROBE, "returnByValue": true}),
                    Some(&session),
                )
                .within(PROBE_TIMEOUT)
                .await;
            let Ok(mut reply) = reply else { return };
            let value: Value = reply["result"]["value"].take();
            if let (Ok(meta), Some(commands)) = (serde_json::from_value(value), commands.upgrade())
            {
                let _ = commands.send(Command::Probed { session, meta });
            }
        });
    }

    fn history_back(&self, session: &str) {
        self.cdp.send(
            "Runtime.evaluate",
            json!({"expression": "history.back()"}),
            Some(session),
        );
    }

    /// A page opened on top of another may have nothing to go back to. Chrome
    /// is asked apart, so that a page with a dialog does not hold the device.
    fn back(&self) {
        let Some(session) = self.session() else {
            return;
        };
        if self.stack.len() == 1 {
            return self.history_back(&session);
        }
        let pending = self
            .cdp
            .request("Page.getNavigationHistory", json!({}), Some(&session));
        let commands = self.commands.clone();
        tokio::spawn(async move {
            let Ok(history) = pending.within(PROBE_TIMEOUT).await else {
                return;
            };
            if let Some(commands) = commands.upgrade() {
                let first = history["currentIndex"] == 0;
                let _ = commands.send(Command::History { session, first });
            }
        });
    }

    /// Brings the focused field back into view after the view shrank.
    fn reveal(&self) {
        if let Some(session) = self.session() {
            self.cdp.send(
                "Runtime.evaluate",
                json!({"expression": "document.activeElement?.scrollIntoViewIfNeeded?.()"}),
                Some(&session),
            );
        }
    }

    async fn apply(&mut self, command: Command) {
        match command {
            Command::Popup { target, url } => {
                if !self.stack.iter().any(|p| p.target == target)
                    && let Err(e) = self.adopt(target, url).await
                {
                    eprintln!("{}: popup not shown: {e}", self.shared.label());
                }
            }
            Command::Destroyed(target) => {
                let top = self.session();
                let pages = self.stack.len();
                self.stack.retain(|p| p.target != target);
                if self.stack.len() == pages {
                    return;
                }
                if self.stack.is_empty() {
                    self.shared.clone().gone(self.uid);
                    return;
                }
                self.publish();
                if self.session() != top {
                    self.emulate().await;
                    self.probe(Duration::ZERO);
                }
            }
            Command::Url { target, url } => {
                let mut changed = false;
                for page in &mut self.stack {
                    if page.target == target && page.url != url {
                        page.url.clone_from(&url);
                        changed = true;
                    }
                }
                if changed {
                    self.publish();
                }
            }
            Command::Loaded { session, settled } => {
                if self.session() == Some(session) {
                    self.probe(Duration::ZERO);
                    if settled {
                        self.probe(PROBE_AGAIN);
                    }
                }
            }
            Command::Probed { session, meta } => {
                if self.session() != Some(session) || self.meta.as_ref() == Some(&meta) {
                    return;
                }
                let asks = |m: Option<&Meta>| m.map(|m| (m.cover, m.translucent));
                let resize = asks(self.meta.as_ref()) != asks(Some(&meta));
                self.meta = Some(meta);
                if resize {
                    self.emulate().await;
                }
                self.publish();
            }
            Command::Back => self.back(),
            Command::History { session, first } => {
                if self.session().as_ref() != Some(&session) {
                    return;
                }
                match self.stack.last() {
                    // `Destroyed` then returns to the opener.
                    Some(page) if first && self.stack.len() > 1 => {
                        self.cdp
                            .send("Target.closeTarget", json!({"targetId": page.target}), None)
                    }
                    _ => self.history_back(&session),
                }
            }
            Command::Watched => {
                if let Some(session) = self.session() {
                    for pending in self.screencast(&session, self.layout()) {
                        let _ = pending.within(EMULATE).await;
                    }
                }
            }
            Command::Profile {
                profile,
                standalone,
                reveal,
                custom,
            } => {
                let was = self.standalone;
                if let Some(profile) = profile {
                    if profile == ProfileId::Screen && self.profile != ProfileId::Screen {
                        self.before = self.profile;
                    }
                    self.profile = profile;
                }
                self.standalone = standalone;
                self.custom = custom.filter(|_| self.profile == ProfileId::Screen);
                self.emulate().await;
                self.publish();
                if reveal {
                    self.reveal();
                }
                // Installed apps start fresh.
                if was != self.standalone {
                    self.pwa().await;
                    if let Some(session) = self.session() {
                        self.cdp.send("Page.reload", json!({}), Some(&session));
                    }
                }
            }
            Command::Size { size, reveal } => {
                if self.size != size {
                    self.size = size;
                    self.emulate().await;
                    self.publish();
                }
                if reveal {
                    self.reveal();
                }
            }
            Command::Forward => {
                if let Some(session) = self.session() {
                    self.cdp.send(
                        "Runtime.evaluate",
                        json!({"expression": "history.forward()"}),
                        Some(&session),
                    );
                }
            }
            Command::Restore => {
                if self.profile == ProfileId::Screen {
                    self.profile = self.before;
                    self.custom = None;
                    self.emulate().await;
                    self.publish();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(cover: bool, translucent: bool) -> Meta {
        Meta {
            cover,
            translucent,
            bg: [0; 3],
            color: [0; 3],
        }
    }

    #[test]
    fn lays_out_browser_and_installed_apps() {
        let h = |profile, standalone, cover, translucent| {
            let l = layout(profile, standalone, None, Some(&meta(cover, translucent)));
            (l.w, l.h, l.rt, l.rb, l.under)
        };
        use ProfileId::{Iphone, Pixel};
        assert_eq!(h(Iphone, false, true, true), (393, 659, 0, 0, false));
        assert_eq!(h(Iphone, true, true, true), (393, 852, 0, 0, true));
        assert_eq!(h(Iphone, true, true, false), (393, 793, 59, 0, false));
        assert_eq!(h(Iphone, true, false, false), (393, 759, 59, 34, false));
        assert_eq!(h(Iphone, true, false, true), (393, 759, 59, 34, false));
        assert_eq!(h(Pixel, false, false, false), (412, 792, 0, 0, false));
        assert_eq!(h(Pixel, true, true, true), (412, 872, 52, 0, false));
        assert_eq!(h(Pixel, true, false, false), (412, 848, 52, 24, false));
    }

    #[test]
    fn clamps_a_clients_own_frame() {
        let custom = Custom::from(CustomFrame {
            w: Some(1e12),
            h: Some(-5.0),
            dpr: None,
            inset: None,
        });
        assert_eq!((custom.w, custom.h, custom.dpr), (1200, 160, 1));
        let l = layout(ProfileId::Screen, false, Some(custom), None);
        assert_eq!((l.w, l.h, l.screen), (1200, 160, (1200, 160)));
    }

    #[test]
    fn accepts_web_addresses_only() {
        let ok = |raw: &str| address(raw).unwrap();
        assert_eq!(ok("localhost:3000"), "http://localhost:3000/");
        assert_eq!(ok(" 127.0.0.1:8080/a?b=1 "), "http://127.0.0.1:8080/a?b=1");
        assert_eq!(ok("[::1]:3000"), "http://[::1]:3000/");
        assert_eq!(ok("example.com/x"), "https://example.com/x");
        assert_eq!(ok("HTTP://Example.com"), "http://example.com/");
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "chrome://settings",
            "data:text/html,x",
            "http://",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }
}
