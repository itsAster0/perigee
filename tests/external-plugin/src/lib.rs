#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/components.rs"]
pub mod components;

use perigee_sdk::{Plugin, PluginError, Registrar, SDK_VERSION};
use perigee_types::VersionRange;

pub struct Chips;

impl Plugin for Chips {
    fn id(&self) -> &str {
        "@example/chips"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        for spec in components::components() {
            registrar.component(spec);
        }
        registrar.script(components::SCRIPT);
        Ok(())
    }
}
