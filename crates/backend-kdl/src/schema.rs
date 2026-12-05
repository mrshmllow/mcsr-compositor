use hex_color::HexColor;

#[derive(Default, Debug, PartialEq, knus::Decode)]
pub struct Sensitivity {
    #[knus(argument, default = 1.0)]
    pub value: f64,

    #[knus(property, default)]
    pub raw: Option<f64>,
}

#[derive(Default, Debug, PartialEq, knus::Decode)]
pub struct Input {
    /// Will override the parent wayland session's value.
    #[knus(child, unwrap(argument))]
    pub layout: Option<String>,
    /// Will override the parent wayland session's value.
    #[knus(child, unwrap(argument))]
    pub repeat_rate: Option<i32>,
    /// Will override the parent wayland session's value.
    #[knus(child, unwrap(argument))]
    pub repeat_delay: Option<i32>,

    #[knus(child, default)]
    pub sensitivity: Sensitivity,

    /// Instead of only confining the pointer when minecraft requests, confine all of the time.
    ///
    /// Stops you from leaving the game when flicking in inventories
    #[knus(child)]
    pub always_confine_pointer: bool,
}

#[derive(Default, Debug, PartialEq, Eq, knus::DecodeScalar)]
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

#[derive(Debug, Default, PartialEq, Eq, knus::DecodeScalar, Clone)]
pub enum Gamestate {
    #[default]
    Always,
    InGame,
}

#[derive(Debug, PartialEq, Eq, knus::Decode, Clone)]
pub struct Bind {
    #[knus(argument)]
    pub key: String,

    /// Only apply when game is in given state
    #[knus(argument, default)]
    pub when: Gamestate,

    #[knus(argument)]
    pub toggle_scene: Option<String>,
    #[knus(argument, default)]
    pub toggle_floating: bool,
}

#[derive(Debug, PartialEq, Eq, knus::Decode)]
pub struct Remap {
    #[knus(argument, str)]
    pub original: String,
    #[knus(argument, str)]
    pub remapped: String,
}

#[derive(Default, Debug, PartialEq, Eq, knus::DecodeScalar)]
pub enum CursorShapeValue {
    #[default]
    Default,
    Crosshair,
}

#[derive(Default, Debug, PartialEq, Eq, knus::Decode)]
pub struct NinbAnchor {
    #[knus(argument, default)]
    pub anchor: Anchor,
}

#[derive(Default, Debug, PartialEq, Eq, knus::Decode)]
pub struct CursorShape {
    #[knus(argument, default)]
    pub shape: CursorShapeValue,
}

#[derive(Default, Debug, PartialEq, Eq, knus::Decode)]
pub struct Theme {
    #[knus(property, str)]
    pub background: HexColor,

    #[knus(child)]
    pub ninb_anchor: NinbAnchor,

    #[knus(child)]
    pub cursor_shape: CursorShape,
}

#[derive(Default, Debug, PartialEq, Eq, knus::Decode)]
pub struct Dimensions {
    #[knus(property)]
    pub x: i32,
    #[knus(property)]
    pub y: i32,
    #[knus(property)]
    pub w: i32,
    #[knus(property)]
    pub h: i32,
}

#[derive(Default, Debug, PartialEq, Eq, knus::Decode)]
pub struct ColourKey {
    #[knus(argument, str)]
    pub input: HexColor,
    #[knus(argument, str)]
    pub output: HexColor,
}

#[derive(Default, Debug, PartialEq, Eq, knus::Decode)]
pub struct Mirror {
    #[knus(argument)]
    pub name: String,

    #[knus(child)]
    pub src: Dimensions,
    #[knus(child)]
    pub dst: Dimensions,

    #[knus(children(name = "colour-key"))]
    pub colour_keys: Vec<ColourKey>,
}

#[derive(Debug, PartialEq, Eq, Default, knus::Decode)]
pub struct Resolution(#[knus(argument)] pub u32, #[knus(argument)] pub u32);

#[derive(Debug, PartialEq, Default, knus::Decode)]
pub struct Scene {
    #[knus(argument)]
    pub name: String,

    #[knus(child)]
    pub resolution: Option<Resolution>,

    #[knus(child)]
    pub input: Input,
    #[knus(child)]
    pub theme: Theme,

    #[knus(children(name = "bind"))]
    pub binds: Vec<Bind>,
    #[knus(children(name = "remap"))]
    pub remaps: Vec<Remap>,
    #[knus(children(name = "mirror"))]
    pub mirrors: Vec<Mirror>,
}

#[derive(Debug, PartialEq, Default, knus::Decode)]
pub struct Profile {
    #[knus(argument)]
    pub name: String,
    #[knus(children(name = "scene"))]
    pub scenes: Vec<Scene>,
    #[knus(children(name = "remap"))]
    pub remap: Vec<Remap>,
    #[knus(children(name = "bind"))]
    pub binds: Vec<Bind>,
}

#[derive(Debug, PartialEq, Default, knus::Decode)]
pub struct KdlConfig {
    #[knus(child)]
    pub base: Scene,
    #[knus(children(name = "profile"))]
    pub profiles: Vec<Profile>,
}

// mod binding {
//     use serde::{Deserialize, Deserializer, Serializer};
//
//     use crate::Binding;
//
//     #[expect(clippy::trivially_copy_pass_by_ref)]
//     pub fn serialize<S>(val: &Binding, serializer: S) -> Result<S::Ok, S::Error>
//     where
//         S: Serializer,
//     {
//         let str = crate::spyglass::config::host::serialize_binding(*val);
//         serializer.serialize_str(&str)
//     }
//
//     pub fn deserialize<'de, D>(deserializer: D) -> Result<Binding, D::Error>
//     where
//         D: Deserializer<'de>,
//     {
//         let s = String::deserialize(deserializer)?;
//         crate::spyglass::config::host::deserialize_binding(&s).map_err(serde::de::Error::custom)
//     }
// }
