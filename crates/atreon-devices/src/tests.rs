//! The manager against the stand-in Chrome.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

use crate::fake::Fake;
use crate::{Browsers, ClientMessage, DeviceError, Manager, Outgoing, Viewer};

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
        let saved = crate::profile::load_enabled(r._tmp.path(), "device-simulator.json").unwrap();
        assert_eq!(saved, r.manager.enabled());
    }
}

struct Desk {
    tmp: TempDir,
    fake: Fake,
    browsers: Browsers,
}

fn desk() -> Desk {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let browsers = Browsers::new(tmp.path().to_owned(), Arc::new(fake.clone()));
    browsers.set_enabled(true).unwrap();
    Desk {
        tmp,
        fake,
        browsers,
    }
}

async fn browse(viewer: &Viewer) -> u8 {
    let ticket = viewer.reserve("a room").unwrap();
    ticket.open("", "").await.unwrap()
}

fn size(viewer: &Viewer, w: u32, h: u32) {
    send(
        viewer,
        json!({"t": "size", "id": 0, "w": w, "h": h, "dpr": 1.5, "reveal": false}),
    );
}

#[tokio::test]
async fn each_room_has_a_chrome_of_its_own_and_only_three_have_one() {
    let d = desk();
    let viewers: Vec<Viewer> = (1..=4).map(|room| d.browsers.attach(room)).collect();
    for (name, v) in ["one", "two", "three"].into_iter().zip(&viewers) {
        v.reserve(name).unwrap().open("iphone", "").await.unwrap();
    }
    let launched = d.fake.launched();
    let dirs: Vec<_> = launched.iter().map(|(dir, _)| dir.clone()).collect();
    let browsers = d.tmp.path().join("browsers");
    assert_eq!(dirs, ["1", "2", "3"].map(|room| browsers.join(room)));
    assert!(dirs.iter().all(|dir| dir.is_dir()));
    for (_, extra) in &launched {
        assert_eq!(
            extra,
            &[
                "--user-agent=Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
               (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36"
            ]
        );
    }

    // The fourth room is told who has them, and a room has only one.
    let error = viewers[3].reserve("four").map(|_| ()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "At most 3 rooms can have a browser open (in use by one, two, three). Close one first."
    );
    let again = d.browsers.attach(1);
    let error = again.reserve("one").map(|_| ()).unwrap_err();
    assert!(error.to_string().contains("already open"), "{error}");
    let state = until(&again, |m| m["t"] == "state").await;
    assert_eq!(state["devices"][0]["profile"], "desktop");
    assert_eq!((&state["limit"], &state["others"]), (&json!(3), &json!([])));
    assert_eq!(d.browsers.rooms().len(), 3);

    // Closing one stops its Chrome alone and frees the place.
    d.browsers.close_room(2);
    wait("its profile to go", || !dirs[1].exists()).await;
    assert!(dirs[0].is_dir() && dirs[2].is_dir());
    assert_eq!(d.fake.calls("Browser.close").len(), 1);
    browse(&viewers[3]).await;

    // The switch closes them all, and a later client finds it off.
    d.browsers.set_enabled(false).unwrap();
    until(&viewers[0], |m| {
        m["enabled"] == false && m["devices"] == json!([])
    })
    .await;
    assert!(d.browsers.rooms().is_empty());
    let late = d.browsers.attach(9);
    assert!(matches!(
        late.reserve("late").map(|_| ()),
        Err(DeviceError::BrowserDisabled)
    ));
    wait("all profiles to go", || {
        dirs.iter().all(|dir| !dir.exists())
    })
    .await;
    d.browsers.shutdown().await;
}

#[tokio::test]
async fn a_room_closed_while_its_browser_opens_launches_nothing() {
    let d = desk();
    let v = d.browsers.attach(1);
    let ticket = v.reserve("a room").unwrap();
    d.browsers.close_room(1);
    assert!(d.browsers.rooms().is_empty());
    assert!(ticket.open("", "").await.is_err());
    assert_eq!(d.fake.launches(), 0);
}

#[tokio::test]
async fn a_browser_and_the_simulator_leave_each_other_alone() {
    let r = rig();
    let browsers = Browsers::new(r._tmp.path().to_owned(), Arc::new(r.fake.clone()));
    assert!(!browsers.enabled(), "the switches are apart");
    browsers.set_enabled(true).unwrap();
    let (phone, one, two) = (r.manager.attach(1), browsers.attach(1), browsers.attach(2));
    open(&phone).await;
    browse(&one).await;
    browse(&two).await;
    assert_eq!(r.fake.launches(), 3);

    browsers.close_room(1);
    until(&one, |m| m["devices"] == json!([])).await;
    assert_eq!((r.manager.rooms().len(), browsers.rooms().len()), (1, 1));
    r.manager.set_enabled(false).unwrap();
    assert!(browsers.enabled());
    assert_eq!(browsers.rooms()[0].id, 2);
    browsers.shutdown().await;
    assert!(!r._tmp.path().join("browsers/2").exists());
}

#[tokio::test]
async fn a_desktop_page_gets_no_phone_emulation_and_the_size_of_a_watcher() {
    let d = desk();
    let first = d.browsers.attach(1);
    let id = browse(&first).await;
    for method in [
        "Emulation.setTouchEmulationEnabled",
        "Emulation.setUserAgentOverride",
        "Emulation.setSafeAreaInsetsOverride",
        "Runtime.enable",
    ] {
        assert!(d.fake.calls(method).is_empty(), "{method}");
    }
    let metrics = || {
        let params = d.fake.calls("Emulation.setDeviceMetricsOverride");
        params.last().unwrap().params.clone()
    };
    assert_eq!(
        metrics(),
        json!({"width": 1280, "height": 800, "deviceScaleFactor": 1.0, "mobile": false})
    );
    let script = d.fake.calls("Page.addScriptToEvaluateOnNewDocument");
    assert!(
        script[0].params["source"]
            .as_str()
            .unwrap()
            .contains("base-select")
    );

    send(&first, json!({"t": "watch", "id": id}));
    let second = d.browsers.attach(1);
    send(&second, json!({"t": "watch", "id": id}));
    size(&first, 5000, 10);
    until(&first, |m| m["devices"][0]["w"] == 1920).await;
    assert_eq!(metrics()["height"], 200);
    size(&second, 800, 600);
    until(&first, |m| m["devices"][0]["w"] == 800).await;
    let changes = d.fake.calls("Emulation.setDeviceMetricsOverride").len();
    size(&second, 800, 600);
    // The phone's messages are not the browser's.
    send(
        &second,
        json!({"t": "profile", "id": id, "profile": "iphone"}),
    );

    // The one whose size it had stops watching.
    send(&second, json!({"t": "watch", "id": null}));
    until(&first, |m| m["devices"][0]["w"] == 1920).await;
    assert_eq!(
        d.fake.calls("Emulation.setDeviceMetricsOverride").len(),
        changes + 1,
        "an unchanged size is not applied again"
    );
    send(&second, json!({"t": "watch", "id": id}));
    size(&second, 640, 480);
    until(&first, |m| m["devices"][0]["w"] == 640).await;
    drop(second);
    until(&first, |m| m["devices"][0]["w"] == 1920).await;
}

#[tokio::test]
async fn mouse_keys_and_copy_reach_the_page() {
    let d = desk();
    let (v, other) = (d.browsers.attach(1), d.browsers.attach(1));
    let id = browse(&v).await;

    send(
        &v,
        json!({"t": "mouse", "id": id, "kind": "down", "x": 10, "y": 20, "button": "right",
               "buttons": 2, "clicks": 9, "mods": 255}),
    );
    send(
        &v,
        json!({"t": "wheel", "id": id, "x": 1, "y": 2, "dx": 3, "dy": 4, "mods": 2}),
    );
    let stroke = |down: bool, key: &str, mods: u32, text: Value| {
        send(
            &v,
            json!({"t": "stroke", "id": id, "down": down, "key": key, "code": "KeyZ",
                   "vk": 90, "mods": mods, "repeat": false, "location": 0, "text": text}),
        );
    };
    stroke(true, "z", 0, "z".into());
    stroke(false, "z", 0, "z".into());
    stroke(true, "Z", 10, Value::Null);
    stroke(true, "Enter", 0, Value::Null);
    stroke(true, "Enter", 2, Value::Null);
    stroke(true, "a", 2, Value::Null);
    send(&v, json!({"t": "forward", "id": id}));

    wait("keys", || d.fake.calls("Input.dispatchKeyEvent").len() == 6).await;
    let mouse = d.fake.calls("Input.dispatchMouseEvent");
    assert_eq!(
        mouse[0].params,
        json!({"type": "mousePressed", "x": 10.0, "y": 20.0, "button": "right",
               "buttons": 2, "clickCount": 3, "modifiers": 15})
    );
    assert_eq!(mouse[1].params["modifiers"], 2);
    let keys: Vec<Value> = d
        .fake
        .calls("Input.dispatchKeyEvent")
        .into_iter()
        .map(|s| s.params)
        .collect();
    let kinds: Vec<&str> = keys.iter().map(|k| k["type"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        [
            "keyDown",
            "keyUp",
            "rawKeyDown",
            "keyDown",
            "rawKeyDown",
            "rawKeyDown"
        ]
    );
    assert_eq!(
        (&keys[0]["text"], &keys[1]["text"]),
        (&json!("z"), &Value::Null)
    );
    assert_eq!(keys[2]["commands"], json!(["redo"]));
    assert_eq!(keys[3]["text"], "\r");
    assert_eq!(keys[5]["commands"], json!(["selectAll"]));
    wait("forward", || {
        d.fake
            .calls("Runtime.evaluate")
            .iter()
            .any(|s| s.params["expression"] == "history.forward()")
    })
    .await;

    // Only known kinds and buttons, and short keys.
    for message in [
        json!({"t": "mouse", "id": id, "kind": "drag", "x": 1, "y": 1, "button": "left"}),
        json!({"t": "mouse", "id": id, "kind": "down", "x": 1, "y": 1, "button": "back"}),
        json!({"t": "stroke", "id": id, "down": true, "key": "x".repeat(65), "code": "",
               "vk": 0}),
    ] {
        send(&v, message);
        until(&v, |m| m["t"] == "error").await;
    }
    assert_eq!(d.fake.calls("Input.dispatchMouseEvent").len(), 2);
    assert_eq!(d.fake.calls("Input.dispatchKeyEvent").len(), 6);

    d.fake.set_evaluation("é".repeat(600_000).into());
    send(&v, json!({"t": "copy", "id": id}));
    let copied = until(&v, |m| m["t"] == "copied").await;
    assert_eq!(copied["text"].as_str().unwrap().len(), 1024 * 1024);
    // Nobody else is told.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
    while let Ok(Some(out)) = tokio::time::timeout_at(deadline, other.next()).await {
        if let Outgoing::Text(text) = out {
            assert!(!text.contains("copied"), "{}", &text[..80]);
        }
    }
}

#[tokio::test]
async fn the_simulator_ignores_a_browsers_messages() {
    let r = rig();
    let v = r.manager.attach(1);
    let ticket = v.reserve("a room").unwrap();
    let id = ticket.open("desktop", "").await.unwrap();
    until(&v, |m| m["devices"][0]["profile"] == "iphone").await;
    let metrics = r.fake.calls("Emulation.setDeviceMetricsOverride").len();
    for message in [
        json!({"t": "size", "id": id, "w": 800, "h": 600, "dpr": 1}),
        json!({"t": "mouse", "id": id, "kind": "down", "x": 1, "y": 1, "button": "left"}),
        json!({"t": "stroke", "id": id, "down": true, "key": "a", "code": "KeyA", "vk": 65}),
        json!({"t": "forward", "id": id}),
        json!({"t": "copy", "id": id}),
    ] {
        send(&v, message);
    }
    send(
        &v,
        json!({"t": "wheel", "id": id, "x": 1, "y": 2, "dx": 3, "dy": 4, "mods": 2}),
    );
    wait("wheel", || {
        !r.fake.calls("Input.dispatchMouseEvent").is_empty()
    })
    .await;
    sleep(Duration::from_millis(50)).await;
    let inputs: Vec<_> = r
        .fake
        .sent()
        .into_iter()
        .filter(|s| s.method.starts_with("Input."))
        .collect();
    assert_eq!(inputs.len(), 1, "{inputs:?}");
    assert_eq!(inputs[0].params["modifiers"], Value::Null);
    assert_eq!(
        r.fake.calls("Emulation.setDeviceMetricsOverride").len(),
        metrics
    );
    assert!(r.fake.calls("Runtime.evaluate").iter().all(|s| {
        let script = s.params["expression"].as_str().unwrap_or_default();
        script != "history.forward()" && !script.contains("toWellFormed")
    }));
    assert_eq!(r.fake.launched()[0].1, ["--hide-scrollbars"]);
}

#[tokio::test]
async fn keys_after_a_copy_wait_for_the_selection() {
    let d = desk();
    let v = d.browsers.attach(1);
    let id = browse(&v).await;
    d.fake.mute("Runtime.evaluate");
    send(&v, json!({"t": "copy", "id": id}));
    send(
        &v,
        json!({"t": "stroke", "id": id, "down": true, "key": "x", "code": "KeyX",
               "vk": 88, "mods": 2}),
    );
    send(&v, json!({"t": "text", "id": id, "text": "later"}));
    sleep(Duration::from_millis(100)).await;
    assert!(d.fake.calls("Input.dispatchKeyEvent").is_empty());
    assert!(d.fake.calls("Input.insertText").is_empty());
    // A page that never answers holds them only so long.
    until(&v, |m| m["t"] == "error").await;
    wait("held keys", || !d.fake.calls("Input.insertText").is_empty()).await;
    let order: Vec<String> = d
        .fake
        .sent()
        .into_iter()
        .map(|s| s.method)
        .filter(|m| m.starts_with("Input."))
        .collect();
    assert_eq!(order, ["Input.dispatchKeyEvent", "Input.insertText"]);
}
