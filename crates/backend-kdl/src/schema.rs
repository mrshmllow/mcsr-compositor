use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Default, Debug, PartialEq)]
pub struct Sensitivity {
    #[serde(rename = "#0")]
    pub value: f64 = 1.0,

    pub raw: Option<f64>,
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq)]
pub struct Input {
    /// Will override the parent wayland session's value.
    pub layout: Option<String>,
    /// Will override the parent wayland session's value.
    pub repeat_rate: Option<i32>,
    /// Will override the parent wayland session's value.
    pub repeat_delay: Option<i32>,

    pub sensitivity: Sensitivity,

    /// Instead of only confining the pointer when minecraft requests, confine all of the time.
    ///
    /// Stops you from leaving the game when flicking in inventories 
    pub always_confine_pointer: bool = false
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq, Eq)]
pub enum Colour {
    #[default]
    Rgba { r: u8 = 0, g: u8 = 0, b: u8 = 0, a: u8 = 0 },
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    #[default]
    Left,
    Right,
    BottomLeft,
    BottomRight,
}

#[derive(Deserialize, Serialize, Debug, PartialEq, Eq)]
pub enum Gamestate {
    InGame,
}

#[derive(Deserialize, Serialize, Debug, PartialEq, Eq)]
pub struct Bind {
    #[serde(rename = "#0")]
    pub key: String,

    /// Only apply when game is in given state
    pub when: Option<Gamestate>,

    pub toggle_scene: Option<String>,
    #[serde(default)]
    pub toggle_floating: bool = false,
}

#[derive(Deserialize, Serialize, Debug, PartialEq, Eq)]
pub struct Remap {
    #[serde(rename = "#0")]
    pub original: String,

    #[serde(rename = "#1")]
    pub remapped: String,
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Default,
    Crosshair,
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq, Eq)]
pub struct Theme {
    pub background: Colour,
    #[serde(default)]
    pub ninb_anchor: Anchor,

    #[serde(default)]
    pub cursor_shape: CursorShape,
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq, Eq)]
pub struct Dimensions {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq, Eq)]
pub struct ColourKey {
    pub input: Colour,
    pub output: Colour,
}

#[derive(Deserialize, Serialize, Default, Debug, PartialEq, Eq)]
pub struct Mirror {
    #[serde(rename = "#0")]
    pub name: String,

    pub src: Dimensions,
    pub dst: Dimensions,

    pub colour_keys: Vec<ColourKey>,
}

#[derive(Deserialize, Serialize, Debug, PartialEq, Default)]
pub struct Scene {
    #[serde(rename = "#0")]
    pub name: String,
    pub resolution: Option<(i32, i32)>,
    pub input: Input,
    pub theme: Theme,
    #[serde(default, rename = "bind")]
    pub binds: Vec<Bind>,
    #[serde(default, rename = "remap")]
    pub remaps: Vec<Remap>,
    #[serde(default, rename = "mirror")]
    pub mirrors: Vec<Mirror>,
}

#[derive(Deserialize, Serialize, Debug, PartialEq, Default)]
pub struct Profile {
    #[serde(rename = "#0")]
    name: String,
    #[serde(default, rename = "scene")]
    pub scenes: HashMap<String, Scene>,
    #[serde(default, rename = "bind")]
    pub binds: Vec<Bind>,
}

#[derive(Deserialize, Serialize, Debug, PartialEq, Default)]
pub struct KdlConfig {
    pub base: Scene,
    #[serde(default, rename = "scene")]
    pub profiles: Vec<Profile>,
}
