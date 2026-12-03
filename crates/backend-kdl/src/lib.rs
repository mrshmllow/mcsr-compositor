#![feature(default_field_values)]

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    schema::{Colour, KdlConfig},
    spyglass::config::types::Rgba,
};

mod schema;

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
});

fn get_config_path() -> PathBuf {
    Path::new("/config/config.kdl").to_path_buf()
}

fn write_default_kdl() -> Result<KdlConfig, _rt::String> {
    let path = get_config_path();
    fs::create_dir_all(path.parent().unwrap())
        .map_err(|err| format!("failed to create dir for default kdl config: {err}"))?;

    let default = KdlConfig {
        ..Default::default()
    };
    let kdl = kdl::se::to_string(&default).unwrap();

    fs::write(path, kdl).map_err(|err| format!("failed to write default kdl: {err}"))?;

    Ok(default)
}

struct Component;

impl Guest for Component {
    fn init() -> ::core::result::Result<Initial, _rt::String> {
        let config_path = get_config_path();

        let config: KdlConfig = if config_path.exists() {
            let string = fs::read_to_string(&config_path)
                .map_err(|err| format!("could not read config.kdl: {err}"))?;

            kdl::de::from_str(&string).map_err(|err| format!("could not parse kdl: {err}"))?
        } else {
            write_default_kdl()?
        };

        let Colour::Rgba { r, g, b, a } = config.base.theme.background;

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
