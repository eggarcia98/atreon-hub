//! The manager against the stand-in Chrome.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

use crate::fake::Fake;
use crate::{ClientMessage, DeviceError, Manager, Outgoing, Viewer};

struct Rig {
    _tmp: TempDir,
    fake: Fake,
    manager: Manager,
}

fn rig() -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let manager = Manager::new(tmp.path().to_owned(), Arc::new(fake.clone()));
    manager.set_enabled(true).unwrap();
    Rig {
        _tmp: tmp,
        fake,
        manager,
    }
}

fn send(viewer: &Viewer, message: Value) {
    viewer.handle(serde_json::from_value::<ClientMessage>(message).unwrap());
}

async fn open(viewer: &Viewer) -> u8 {
    let ticket = viewer.reserve("a room").unwrap();
    ticket.open("iphone", "").await.unwrap()
}

async fn next(viewer: &Viewer) -> Outgoing {
    timeout(Duration::from_secs(5), viewer.next())
        .await
        .expect("nothing to send")
        .expect("detached")
}

/// Reads messages until one satisfies `found`.
async fn until(viewer: &Viewer, found: impl Fn(&Value) -> bool) -> Value {
    loop {
        if let Outgoing::Text(text) = next(viewer).await {
            let value: Value = serde_json::from_str(&text).unwrap();
            if found(&value) {
                return value;
            }
        }
    }
}

async fn frame(viewer: &Viewer) -> Vec<u8> {
    loop {
        if let Outgoing::Frame(frame) = next(viewer).await {
            return frame.to_vec();
        }
    }
}

/// No frame is offered for a moment.
async fn no_frame(viewer: &Viewer) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
    while let Ok(out) = tokio::time::timeout_at(deadline, viewer.next()).await {
        assert!(!matches!(out, Some(Outgoing::Frame(_))), "unexpected frame");
    }
}

async fn wait(what: &str, ready: impl Fn() -> bool) {
    for _ in 0..500 {
        if ready() {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn overlapping_resizes_start_one_screencast_each() {
    let r = rig();
    let v = r.manager.attach(1);
    let id = open(&v).await;
    send(&v, json!({"t": "watch", "id": id}));
    assert_eq!(frame(&v).await, b"\x00jpeg");
    let before = r.fake.calls("Page.startScreencast").len();
    for w in [300, 310, 320, 330] {
        send(
            &v,
            json!({"t": "profile", "id": id, "profile": "screen", "standalone": false,
                   "custom": {"w": w, "h": 600, "dpr": 2, "inset": {"top": 0, "bottom": 0}}}),
        );
    }
    until(&v, |m| m["devices"][0]["w"] == 330).await;
    assert_eq!(r.fake.calls("Page.startScreencast").len(), before + 4);
    // A stop always lies between two starts.
    let mut running = false;
    for sent in r.fake.sent() {
        match sent.method.as_str() {
            "Page.startScreencast" => {
                assert!(!running, "started twice");
                running = true;
            }
            "Page.stopScreencast" => running = false,
            _ => {}
        }
    }
}

#[tokio::test]
async fn an_unanswered_probe_does_not_block_opening() {
    let r = rig();
    r.fake.mute("Runtime.evaluate");
    let v = r.manager.attach(1);
    let ticket = v.reserve("a room").unwrap();
    let opened = timeout(
        Duration::from_secs(1),
        ticket.open("pixel", "localhost:3000"),
    )
    .await;
    assert_eq!(opened.expect("opening waited").unwrap(), 0);
    let state = until(&v, |m| m["devices"][0]["profile"] == "pixel").await;
    assert_eq!(state["devices"][0]["h"], 792);
    wait("navigation", || !r.fake.calls("Page.navigate").is_empty()).await;
    assert_eq!(
        r.fake.calls("Page.navigate")[0].params["url"],
        "http://localhost:3000/"
    );
}

#[tokio::test]
async fn a_popup_returns_to_its_opener() {
    let r = rig();
    let v = r.manager.attach(1);
    let id = open(&v).await;
    send(&v, json!({"t": "watch", "id": id}));
    frame(&v).await;
    send(&v, json!({"t": "ack", "id": id}));
    let opener = r.fake.calls("Page.startScreencast")[0].session.clone();
    let context = r.fake.calls("Target.createTarget")[0].params["browserContextId"].clone();
    r.fake.emit(
        "Target.targetCreated",
        json!({"targetInfo": {"targetId": "P", "type": "page", "url": "http://popup/",
                              "browserContextId": context}}),
        "",
    );
    until(&v, |m| {
        m["devices"][0]["popup"] == true && m["devices"][0]["url"] == "http://popup/"
    })
    .await;
    wait("popup video", || {
        r.fake
            .calls("Page.startScreencast")
            .last()
            .is_some_and(|s| s.session == "S-P")
    })
    .await;
    r.fake
        .emit("Target.targetDestroyed", json!({"targetId": "P"}), "");
    until(&v, |m| m["devices"][0]["popup"] == false).await;
    wait("opener video", || {
        r.fake
            .calls("Page.startScreencast")
            .last()
            .is_some_and(|s| s.session == opener)
    })
    .await;
}

#[tokio::test]
async fn the_third_device_is_refused_across_rooms() {
    let r = rig();
    let (a, b) = (r.manager.attach(1), r.manager.attach(2));
    let (x, y) = tokio::join!(open(&a), open(&b));
    assert_ne!(x, y);
    assert_eq!(r.fake.launches(), 1);
    let error = a.reserve("a room").map(|_| ()).unwrap_err();
    assert!(matches!(error, DeviceError::Limit(2)), "{error}");

    // The other room sees that a device is taken, not what it shows.
    let state = until(&a, |m| m["in_use"] == 2).await;
    assert_eq!(state["devices"].as_array().unwrap().len(), 1);
    assert_eq!(
        state["others"],
        json!([{"id": 2, "name": "a room", "devices": 1}])
    );
    // Nor can it touch or close that device.
    for message in [
        json!({"t": "text", "id": y, "text": "x"}),
        json!({"t": "close", "id": y}),
        json!({"t": "watch", "id": y}),
    ] {
        send(&a, message);
    }
    no_frame(&a).await;
    assert!(r.fake.calls("Input.insertText").is_empty());
    assert_eq!(r.manager.rooms().len(), 2);

    r.manager.close_room(2);
    until(&a, |m| m["in_use"] == 1).await;
    send(&a, json!({"t": "close", "id": x}));
    until(&a, |m| m["in_use"] == 0).await;
    // Chrome stops with the last device and starts with the next.
    wait("Chrome to stop", || {
        !r.fake.calls("Browser.close").is_empty()
    })
    .await;
    open(&a).await;
    assert_eq!(r.fake.launches(), 2);
}

#[tokio::test]
async fn one_frame_is_in_flight_per_viewer_and_device() {
    let r = rig();
    let v = r.manager.attach(1);
    let id = open(&v).await;
    send(&v, json!({"t": "watch", "id": id}));
    frame(&v).await;
    let session = r.fake.calls("Page.startScreencast")[0].session.clone();
    for data in ["b25l", "dHdv"] {
        r.fake.emit(
            "Page.screencastFrame",
            json!({"data": data, "sessionId": 1}),
            &session,
        );
    }
    wait("frames taken", || {
        r.fake.calls("Page.screencastFrameAck").len() == 3
    })
    .await;
    no_frame(&v).await;
    send(&v, json!({"t": "ack", "id": id}));
    assert_eq!(frame(&v).await, b"\x00two", "only the newest is kept");

    // Nobody watches: the video stops.
    let stops = r.fake.calls("Page.stopScreencast").len();
    let starts = r.fake.calls("Page.startScreencast").len();
    send(&v, json!({"t": "watch", "id": null}));
    wait("video to stop", || {
        r.fake.calls("Page.stopScreencast").len() > stops
    })
    .await;
    assert_eq!(r.fake.calls("Page.startScreencast").len(), starts);
}

#[tokio::test]
async fn leaving_gives_the_device_its_frame_back() {
    let r = rig();
    let desk = r.manager.attach(1);
    let id = open(&desk).await;
    let lend = |v: &Viewer| {
        send(
            v,
            json!({"t": "profile", "id": id, "profile": "screen", "standalone": false,
                   "custom": {"w": 390, "h": 780, "dpr": 3, "inset": {"top": 0, "bottom": 0}}}),
        );
    };
    let lent = |m: &Value| m["devices"][0]["profile"] == "screen" && m["devices"][0]["h"] == 780;
    let back = |m: &Value| m["devices"][0]["profile"] == "iphone" && m["devices"][0]["h"] == 659;

    let (phone, other) = (r.manager.attach(1), r.manager.attach(1));
    lend(&phone);
    lend(&other);
    until(&desk, lent).await;
    // Another phone still lends its size.
    send(&phone, json!({"t": "watch", "id": null}));
    sleep(Duration::from_millis(100)).await;
    send(&desk, json!({"t": "reload", "id": id}));
    assert_eq!(
        r.fake
            .calls("Emulation.setDeviceMetricsOverride")
            .last()
            .unwrap()
            .params["height"],
        780
    );
    drop(other);
    until(&desk, back).await;
    lend(&phone);
    until(&desk, lent).await;
    drop(phone);
    until(&desk, back).await;
}

#[tokio::test]
async fn an_open_dialog_does_not_block_other_commands() {
    let r = rig();
    let v = r.manager.attach(1);
    let id = open(&v).await;
    let session = r.fake.calls("Page.enable")[0].session.clone();
    // As with a dialog open: the page answers nothing.
    for method in [
        "Input.insertText",
        "Runtime.evaluate",
        "Page.navigate",
        "Emulation.setDeviceMetricsOverride",
        "Page.handleJavaScriptDialog",
    ] {
        r.fake.mute(method);
    }
    r.fake.emit(
        "Page.javascriptDialogOpening",
        json!({"type": "prompt", "message": "Name?", "defaultPrompt": "me"}),
        &session,
    );
    sleep(Duration::from_millis(50)).await;
    // Told when it starts watching, too.
    send(&v, json!({"t": "watch", "id": id}));
    let dialog = until(&v, |m| m["t"] == "dialog").await;
    assert_eq!(
        (dialog["kind"].clone(), dialog["value"].clone()),
        ("prompt".into(), "me".into())
    );
    send(&v, json!({"t": "profile", "id": id, "profile": "pixel"}));
    send(&v, json!({"t": "go", "id": id, "url": "localhost:1"}));
    send(&v, json!({"t": "hit", "id": id, "n": 1, "x": 1, "y": 1}));
    send(&v, json!({"t": "text", "id": id, "text": "x"}));
    send(
        &v,
        json!({"t": "dialog", "id": id, "accept": true, "value": "you"}),
    );
    until(&v, |m| m["t"] == "dialog_closed").await;
    wait("answer", || {
        !r.fake.calls("Page.handleJavaScriptDialog").is_empty()
    })
    .await;
    assert_eq!(
        r.fake.calls("Page.handleJavaScriptDialog")[0].params["promptText"],
        "you"
    );
    assert_eq!(r.fake.calls("Input.insertText").len(), 1);
    // And the device can still be closed.
    send(&v, json!({"t": "close", "id": id}));
    until(&v, |m| m["in_use"] == 0).await;
}

#[tokio::test]
async fn a_dead_chrome_takes_its_devices_and_starts_again() {
    let r = rig();
    let v = r.manager.attach(1);
    open(&v).await;
    r.fake.die();
    let error = until(&v, |m| m["t"] == "error").await;
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .starts_with("Chrome stopped")
    );
    assert!(r.manager.rooms().is_empty());
    open(&v).await;
    assert_eq!(r.fake.launches(), 2);

    r.manager.set_enabled(false).unwrap();
    until(&v, |m| m["enabled"] == false && m["in_use"] == 0).await;
    assert!(matches!(
        v.reserve("a room").map(|_| ()),
        Err(DeviceError::Disabled)
    ));
    r.manager.shutdown().await;
}

#[tokio::test]
async fn back_closes_a_new_tab_that_has_nowhere_to_go() {
    let r = rig();
    let v = r.manager.attach(1);
    let id = open(&v).await;
    let went_back = || {
        let mut sent = r.fake.calls("Runtime.evaluate");
        sent.retain(|s| s.params["expression"] == "history.back()");
        sent
    };
    let back = json!({"t": "back", "id": id});

    // The first page is never closed.
    send(&v, back.clone());
    wait("first page back", || went_back().len() == 1).await;
    assert!(r.fake.calls("Page.getNavigationHistory").is_empty());

    let context = r.fake.calls("Target.createTarget")[0].params["browserContextId"].clone();
    r.fake.emit(
        "Target.targetCreated",
        json!({"targetInfo": {"targetId": "P", "type": "page", "url": "http://tab/",
                              "browserContextId": context}}),
        "",
    );
    until(&v, |m| m["devices"][0]["popup"] == true).await;
    r.fake.set_history_index(1);
    send(&v, back.clone());
    wait("tab back", || went_back().len() == 2).await;
    assert_eq!(went_back()[1].session, "S-P");
    assert!(r.fake.calls("Target.closeTarget").is_empty());

    r.fake.set_history_index(0);
    send(&v, back);
    until(&v, |m| m["devices"][0]["popup"] == false).await;
    let closed = r.fake.calls("Target.closeTarget");
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].params["targetId"], "P");
    assert_eq!(went_back().len(), 2);
}

#[tokio::test]
async fn a_chrome_replaced_before_it_was_noticed_takes_its_devices() {
    let r = rig();
    let v = r.manager.attach(1);
    let old = open(&v).await;
    let other = open(&v).await;
    // Disposing of `other` holds the browser, so the next open queues for it
    // before the dead Chrome's own cleanup does.
    r.fake.mute("Target.disposeBrowserContext");
    send(&v, json!({"t": "close", "id": other}));
    wait("disposal", || {
        !r.fake.calls("Target.disposeBrowserContext").is_empty()
    })
    .await;
    let ticket = v.reserve("a room").unwrap();
    let opening = tokio::spawn(ticket.open("pixel", ""));
    sleep(Duration::from_millis(50)).await;
    r.fake.die();
    let new = opening.await.unwrap().unwrap();
    assert_ne!(new, old);
    assert_eq!(r.fake.launches(), 2);
    let error = until(&v, |m| m["t"] == "error").await;
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .starts_with("Chrome stopped")
    );
    assert_eq!(r.manager.rooms()[0].devices, 1);
}

#[tokio::test]
async fn a_replaced_navigation_is_not_an_error() {
    let r = rig();
    let v = r.manager.attach(1);
    let id = open(&v).await;
    for (error, url) in [
        ("net::ERR_ABORTED", "one.test"),
        ("net::ERR_FAILED", "two.test"),
    ] {
        r.fake.fail_navigation(error);
        let before = r.fake.calls("Page.navigate").len();
        send(&v, json!({"t": "go", "id": id, "url": url}));
        wait("navigation", || {
            r.fake.calls("Page.navigate").len() > before
        })
        .await;
        sleep(Duration::from_millis(50)).await;
    }
    let error = until(&v, |m| m["t"] == "error").await;
    assert_eq!(error["message"], "https://two.test/: net::ERR_FAILED");
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_switches_leave_file_and_memory_agreeing() {
    let r = rig();
    for _ in 0..10 {
        let switches: Vec<_> = [true, false, true, false]
            .into_iter()
            .map(|on| {
                let manager = r.manager.clone();
                tokio::task::spawn_blocking(move || manager.set_enabled(on).unwrap())
            })
            .collect();
        for switch in switches {
            switch.await.unwrap();
        }
        let saved = crate::profile::load_enabled(r._tmp.path()).unwrap();
        assert_eq!(saved, r.manager.enabled());
    }
}
