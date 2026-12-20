#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/components.rs"]
pub mod components;

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

pub mod android_only;
pub mod work;

pub use android_only::{ANDROID_EVENT_RECEIVER, ANDROID_EVENTS_MODULE, AndroidOnlyPlugin};
pub use work::{
    CounterGate, DeferredCall, FakeService, StreamHandle, SubmitBehavior, WorkLatch, WorkPlugin,
};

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
