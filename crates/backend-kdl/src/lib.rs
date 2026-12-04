#![feature(default_field_values)]
// `wit_bindgen`'s generated code triggers this, see the `generate!` call below
#![allow(clippy::same_length_and_capacity)]

use std::default::Default;
use std::{
    fs,
    path::{Path, PathBuf},
};

use miette::{Context, Diagnostic as MietteDiagnostic, IntoDiagnostic};

use crate::{schema::KdlConfig, spyglass::config::host::log};

mod schema;

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
    additional_type_attributes: {
        "spyglass:config/types@0.1.0/binding": [#[derive(PartialEq, Eq)]],
    },
});

fn to_wit(d: &dyn MietteDiagnostic, src: Option<(&str, &str)>, vec: &mut Vec<Diagnostic>) -> u32 {
    let mut related_indexes = Vec::new();
    if let Some(related) = d.related() {
        for dr in related {
            let inserted_index = to_wit(dr, None, vec);

            related_indexes.push(inserted_index);
        }
    }

    let new_inserted_at =
        u32::try_from(vec.len()).expect("more diagnostics than fit into a `u32` index");

    vec.push(Diagnostic {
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
                offset: u32::try_from(l.offset()).unwrap_or(u32::MAX),
                len: u32::try_from(l.len()).unwrap_or(u32::MAX),
            })
            .collect(),
        related: related_indexes,
    });

    new_inserted_at
}

fn to_wit_tree(d: &dyn MietteDiagnostic, src: Option<(&str, &str)>) -> DiagnosticTree {
    let mut diagnostics = Vec::new();
    let top_level = to_wit(d, src, &mut diagnostics);

    DiagnosticTree {
        top_level,
        diagnostics,
    }
}

fn get_config_path() -> PathBuf {
    Path::new("/config/config.kdl").to_path_buf()
}

// the real implementation is commented out below, which can fail
#[expect(clippy::unnecessary_wraps)]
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
    fn init() -> ::core::result::Result<Initial, DiagnosticTree> {
        let config_path = get_config_path();
        let name = config_path.to_string_lossy();

        let config: KdlConfig = if config_path.exists() {
            let string = fs::read_to_string(&config_path)
                .into_diagnostic()
                .wrap_err("could not read config.kdl")
                .map_err(|err| to_wit_tree(err.as_ref(), None))?;

            knus::parse(&name, &string).map_err(|err| to_wit_tree(&err, Some((&name, &string))))?
        } else {
            write_default_kdl().map_err(|err| to_wit_tree(err.as_ref(), None))?
        };

        log(&format!("{config:?}"));

        Ok(Initial {
            background: spyglass::config::types::Rgba {
                r: config.base.theme.background.r,
                g: config.base.theme.background.g,
                b: config.base.theme.background.b,
                a: config.base.theme.background.a,
            },
        })
    }

    fn tick() -> ::core::result::Result<(), _rt::String> {
        Ok(())
    }

    fn on_key_pressed(binding: Binding) -> Result<bool, spyglass::config::types::DiagnosticTree> {
        log(&format!("{binding:?}, pressed"));

        Ok(true)
    }

    fn on_key_released(binding: Binding) -> Result<bool, spyglass::config::types::DiagnosticTree> {
        log(&format!("{binding:?}, released"));

        Ok(true)
    }
}

export!(Component);
