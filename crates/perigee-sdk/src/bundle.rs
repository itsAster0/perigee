//! Where bundles come from.

use std::collections::BTreeMap;
use std::fmt;

use perigee_types::pack::{Candidate, Hash, Installed};

/// What a provider may use to choose.
pub struct BundleRequest<'a> {
    pub installed: &'a Installed,
    /// Whatever the app decided to share. Perigee never reads it.
    pub targeting: &'a BTreeMap<String, String>,
    /// The bundle in use, if there is one.
    pub current: Option<Hash>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderError {
    /// Nothing to offer right now. A wrapper may ask someone else.
    Unavailable(String),
    /// Something to offer that turned out to be broken. Falling back would hide it.
    Failed(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) => write!(f, "no bundle available: {why}"),
            Self::Failed(why) => write!(f, "broken bundle: {why}"),
        }
    }
}

impl std::error::Error for ProviderError {}

/// Finds a bundle that is already on the device. The engine checks whatever it returns, so a
/// provider can't vouch for anything.
pub trait BundleProvider: Send + Sync {
    /// Qualified, such as `@perigee/bundled`.
    fn id(&self) -> &str;

    /// Runs outside the engine loop and may read files. It must not wait for a network.
    fn resolve(&self, request: &BundleRequest<'_>) -> Result<Candidate, ProviderError>;
}
