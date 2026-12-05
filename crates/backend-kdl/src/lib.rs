#![feature(default_field_values)]
#![feature(try_blocks)]
// `wit_bindgen`'s generated code triggers this, see the `generate!` call below

use crate::spyglass::config::host::log;
use exports::spyglass::config::plugin::Guest;
use std::cell::RefCell;
use std::collections::HashMap;
use std::default::Default;
use std::fs;
use std::path::{Path, PathBuf};

use miette::{Context, Diagnostic as MietteDiagnostic, IntoDiagnostic};

use crate::schema::{Bind, KdlConfig};
use crate::spyglass::config::types::{
    Binding, BindingId, Diagnostic, DiagnosticTree, Disposition, Initial, Label, Severity,
};

mod schema;

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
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
}

struct EngineImpl {
    config: RefCell<KdlConfig>,

    action_callbacks: HashMap<BindingId, Bind>,
}

impl exports::spyglass::config::plugin::GuestEngine for EngineImpl {
    fn new() -> Result<Self, DiagnosticTree> {
        let config_path = get_config_path();
        let name = config_path.to_string_lossy();

        let config = try {
            if config_path.exists() {
                let string = fs::read_to_string(&config_path)
                    .into_diagnostic()
                    .wrap_err("could not read config.kdl")
                    .map_err(|err| to_wit_tree(err.as_ref(), None))?;

                knus::parse(&name, &string)
                    .map_err(|err| to_wit_tree(&err, Some((&name, &string))))?
            } else {
                write_default_kdl().map_err(|err| to_wit_tree(err.as_ref(), None))?
            }
        }?;

        log(&format!("{config:?}"));

        let actions = (0u32..).zip(config.base.binds.clone()).collect();

        Ok(Self {
            config: config.into(),
            action_callbacks: actions,
        })
    }

    fn init(&self) -> ::core::result::Result<Initial, DiagnosticTree> {
        let config = self.config.borrow();

        Ok(Initial {
            background: spyglass::config::types::Rgba {
                r: config.base.theme.background.r,
                g: config.base.theme.background.g,
                b: config.base.theme.background.b,
                a: config.base.theme.background.a,
            },
        })
    }

    fn tick(&self) -> ::core::result::Result<(), DiagnosticTree> {
        Ok(())
    }

    fn get_remap_table(
        &self,
    ) -> ::core::result::Result<_rt::Vec<(String, String)>, DiagnosticTree> {
        let config = self.config.borrow();

        Ok(config
            .base
            .remaps
            .iter()
            .map(|x| (x.original.clone(), x.remapped.clone()))
            .collect())
    }

    fn get_resolution(&self) -> ::core::option::Option<(u32, u32)> {
        let config = self.config.borrow();

        config.base.resolution.as_ref().map(|x| (x.0, x.1))
    }

    fn get_actions(&self) -> ::core::result::Result<_rt::Vec<Binding>, DiagnosticTree> {
        Ok(self
            .action_callbacks
            .iter()
            .map(|(id, bind)| Binding {
                id: *id,
                combo: bind.key.clone(),
            })
            .collect())
    }

    fn action_callback(
        &self,
        id: BindingId,
    ) -> ::core::result::Result<Disposition, DiagnosticTree> {
        let Some(bind) = self.action_callbacks.get(&id) else {
            log(&format!("suspicious action_callback, id {id:?} not found?"));
            return Ok(Disposition::PassThrough);
        };

        log(&format!("got action! {bind:?}, id {id:?}"));

        Ok(Disposition::PassThrough)
    }
}

struct Component;

impl Guest for Component {
    type Engine = EngineImpl;
}

export!(Component);
