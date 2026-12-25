//! What a client of the device stream sends.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct TouchPoint {
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub id: f64,
}

/// A `profile` request's own frame, before it is clamped.
#[derive(Debug, Default, Deserialize)]
pub struct CustomFrame {
    pub(crate) w: Option<f64>,
    pub(crate) h: Option<f64>,
    pub(crate) dpr: Option<f64>,
    #[serde(default)]
    pub(crate) inset: Option<InsetFrame>,
}

#[derive(Debug, Default, Deserialize)]
pub struct InsetFrame {
    pub(crate) top: Option<f64>,
    pub(crate) bottom: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMessage {
    Auth {
        token: String,
    },
    Open {
        profile: String,
        #[serde(default)]
        url: String,
    },
    Close {
        id: u8,
    },
    Go {
        id: u8,
        url: String,
    },
    Reload {
        id: u8,
    },
    Back {
        id: u8,
    },
    Clear {
        id: u8,
    },
    Profile {
        id: u8,
        profile: String,
        #[serde(default)]
        standalone: bool,
        #[serde(default)]
        reveal: bool,
        #[serde(default)]
        custom: Option<CustomFrame>,
    },
    Touch {
        id: u8,
        kind: String,
        points: Vec<TouchPoint>,
    },
    Wheel {
        id: u8,
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Text {
        id: u8,
        text: String,
    },
    Key {
        id: u8,
        key: String,
    },
    Hit {
        id: u8,
        n: u64,
        x: f64,
        y: f64,
    },
    Dialog {
        id: u8,
        accept: bool,
        #[serde(default)]
        value: Option<String>,
    },
    Ack {
        id: u8,
    },
    Watch {
        id: Option<u8>,
    },
}
