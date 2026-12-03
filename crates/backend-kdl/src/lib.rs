#![feature(default_field_values)]

use std::default::Default;
use std::{
    fs,
    path::{Path, PathBuf},
};

use miette::{Context, Diagnostic as MietteDiagnostic, IntoDiagnostic};

use crate::{
    schema::{Colour, KdlConfig},
    spyglass::config::host::log,
};

mod schema;

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
    additional_type_attributes: {
        "spyglass:config/types@0.1.0/binding": [#[derive(PartialEq, Eq)]],
    },
});

fn to_wit(d: &dyn MietteDiagnostic, src: Option<(&str, &str)>) -> Diagnostic {
    Diagnostic {
        message: d.to_string(),
        code: d.code().map(|c| c.to_string()),
        help: d.help().map(|h| h.to_string()),
        url: d.url().map(|u| u.to_string()),
        severity: d.severity().map(|sev| match sev {
            miette::Severity::Error => Severity::Error,
            miette::Severity::Advice => Severity::Advice,
            miette::Severity::Warning => Severity::Warning,
        }),
        source_name: src.map(|(n, _)| n.to_owned()),
        source_text: src.map(|(_, t)| t.to_owned()),
        labels: d
            .labels()
            .into_iter()
            .flatten()
            .map(|l| Label {
                text: l.label().map(str::to_owned),
                offset: l.offset() as u32,
                len: l.len() as u32,
            })
            .collect(),
    }
}

fn get_config_path() -> PathBuf {
    Path::new("/config/config.kdl").to_path_buf()
}

fn write_default_kdl() -> miette::Result<KdlConfig> {
    Ok(KdlConfig::default())
    // let path = get_config_path();
    // fs::create_dir_all(path.parent().unwrap())
    //     .map_err(|err| format!("failed to create dir for default kdl config: {err}"))?;
    //
    // let scene = Scene::default();
    // let profile = Profile {
    //     scenes: vec![scene],
    //     ..Default::default()
    // };
    //
    // let default = KdlConfig {
    //     profiles: vec![profile],
    //     ..Default::default()
    // };
    //
    // let kdl = kdl::se::to_string(&default).unwrap();
    //
    // fs::write(path, kdl).map_err(|err| format!("failed to write default kdl: {err}"))?;
    //
    // Ok(default)
}

struct Component;

impl Guest for Component {
    fn init() -> ::core::result::Result<Initial, Diagnostic> {
        Self::init().map_err(|err| to_wit(err.as_ref(), None))
    }

    fn tick() -> ::core::result::Result<(), _rt::String> {
        Ok(())
    }

    fn on_keycode(binding: Binding) -> bool {
        todo!()
    }
}

impl Component {
    fn init() -> miette::Result<Initial> {
        let config_path = get_config_path();

        let config: KdlConfig = if config_path.exists() {
            let string = fs::read_to_string(&config_path)
                .into_diagnostic()
                .wrap_err("could not read config.kdl")?;

            knus::parse(config_path.to_str().unwrap(), &string)?
        } else {
            write_default_kdl()?
        };

        log(&format!("{config:?}"));

        let Colour::Rgba { r, g, b, a } = config.base.theme.background;

        Ok(Initial {
            background: spyglass::config::types::Rgba { r, g, b, a },
        })
    }
}

export!(Component);
