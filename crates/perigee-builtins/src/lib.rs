//! The built-in components, registered through the same public API as any other plugin.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/components.rs"]
pub mod components;

use std::sync::Arc;

use perigee_sdk::{
    BundleProvider, BundleRequest, Plugin, PluginError, ProviderError, Registrar, SDK_VERSION,
};
use perigee_types::VersionRange;
use perigee_types::pack::Candidate;

/// Built-in UI components registered through the public plugin API.
pub struct Components;

impl Plugin for Components {
    fn id(&self) -> &str {
        "@perigee/builtins"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        components::components()
            .into_iter()
            .for_each(|spec| registrar.component(spec));
        registrar.script(components::SCRIPT);
        Ok(())
    }
}

/// Offers the bundle that ships inside the app.
pub struct BundledAssets {
    bundle: Arc<Bundle>,
}

struct Bundle(Vec<u8>);

impl BundledAssets {
    pub const PROVIDER: &str = "@perigee/bundled";

    /// Takes the file that `perigee pack build` writes.
    pub fn new(bundle: impl Into<Vec<u8>>) -> Self {
        Self {
            bundle: Arc::new(Bundle(bundle.into())),
        }
    }
}

impl Plugin for BundledAssets {
    fn id(&self) -> &str {
        "@perigee/bundled-assets"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.bundle_provider(self.bundle.clone());
        Ok(())
    }
}

impl BundleProvider for BundledAssets {
    fn id(&self) -> &str {
        BundledAssets::PROVIDER
    }

    fn resolve(&self, request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        self.bundle.resolve(request)
    }
}

impl BundleProvider for Bundle {
    fn id(&self) -> &str {
        BundledAssets::PROVIDER
    }

    fn resolve(&self, _request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        Candidate::decode(&self.0).map_err(|error| ProviderError::Failed(error.to_string()))
    }
}
