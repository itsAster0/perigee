//! Public contracts for plugins. Extensions depend on this crate and `perigee-types` only.
//!
//! The built-in components and the bundled assets use nothing else, so anything they can do, an
//! outside plugin can do too.

#![forbid(unsafe_code)]

mod bundle;
pub mod limits;
mod registry;

pub use bundle::{BundleProvider, BundleRequest, ProviderError};
pub use registry::{
    Plugin, PluginError, Registrar, Registry, RegistryBuilder, RegistryError, Renderer, Scripts,
};

use perigee_types::Version;

/// What plugins can rely on. A plugin states the range it was written for.
pub const SDK_VERSION: Version = Version::new(0, 1);
