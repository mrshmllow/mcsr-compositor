use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::spyglass::config::types::Rgba;

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
});

#[derive(Deserialize, Serialize, Debug, PartialEq, Default)]
struct Config {
    background: Background,
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
enum Background {
    Colour { r: u8, g: u8, b: u8, a: u8 },
}

impl Default for Background {
    fn default() -> Self {
        Self::Colour {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        }
    }
}

fn get_config_path() -> PathBuf {
    Path::new("/config/config.kdl").to_path_buf()
}

fn write_default_kdl() -> Result<Config, _rt::String> {
    let path = get_config_path();
    fs::create_dir_all(path.parent().unwrap())
        .map_err(|err| format!("failed to create dir for default kdl config: {err}"))?;

    let default = Config::default();
    let kdl = kdl::se::to_string(&default).unwrap();

    fs::write(path, kdl).map_err(|err| format!("failed to write default kdl: {err}"))?;

    Ok(default)
}

struct Component;

impl Guest for Component {
    fn init() -> ::core::result::Result<Initial, _rt::String> {
        let config_path = get_config_path();

        let config: Config = if config_path.exists() {
            let string = fs::read_to_string(&config_path)
                .map_err(|err| format!("could not read config.kdl: {err}"))?;

            kdl::de::from_str(&string).map_err(|err| format!("could not parse kdl: {err}"))?
        } else {
            write_default_kdl()?
        };

        let Background::Colour { r, g, b, a } = config.background;

        Ok(Initial {
            background: Rgba { r, g, b, a },
        })
    }

    fn keycode() -> ::core::result::Result<Option<u32>, _rt::String> {
        todo!()
    }

    fn tick() -> ::core::result::Result<spyglass::config::types::Scene, _rt::String> {
        Ok(spyglass::config::types::Scene {
            mirrors: Vec::new(),
        })
    }
}

export!(Component);
