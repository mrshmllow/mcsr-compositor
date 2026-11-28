use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
});

#[derive(Deserialize, Debug, PartialEq)]
struct Config {}

struct Component;

impl Guest for Component {
    fn init() -> ::core::result::Result<Initial, _rt::String> {
        Ok(Initial {
            background: (50, 168, 82, 255),
        })
    }

    fn keycode() -> ::core::result::Result<Option<u32>, _rt::String> {
        todo!()
    }

    fn tick() -> ::core::result::Result<comp::config::types::Scene, _rt::String> {
        Ok(comp::config::types::Scene {
            mirrors: Vec::new(),
        })
    }
}

export!(Component);
