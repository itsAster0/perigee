//! Read-only bundle selection for engines that can't confirm a healthy UI, such as background jobs.
//!
//! Resolving here only reads files. It never spends a trial attempt, promotes, rolls back,
//! quarantines or deletes anything, so [`crate::OtaPlugin`] stays the only owner of OTA state.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use perigee_sdk::{
    BundleProvider, BundleRequest, Plugin, PluginError, ProviderError, Registrar, SDK_VERSION,
};
use perigee_types::VersionRange;
use perigee_types::pack::{Candidate, Installed, MAX_BUNDLE_BYTES};

use crate::storage::{OtaDiskState, OtaStorage};
use crate::{BundledFallback, lock, read_verified_bundle, splice_pack_into_bundle, verify};

/// Where the bundle from a read-only resolution came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnlyBundleSource {
    Ota,
    Bundled,
}

/// What a [`ReadOnlyOtaProvider`] returned, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadOnlyResolution {
    pub source: ReadOnlyBundleSource,
    /// The pinned hash, if there was one.
    pub requested_hash: Option<String>,
    /// Hash of the returned bundle, as in `BundleSnapshot::hash`.
    pub resolved_hash: Option<String>,
    /// True when the pinned or promoted OTA bundle was unusable and the bundled pack replaced it.
    /// False when the bundled pack is the pinned one, or when nothing has been promoted.
    pub fell_back_to_bundled: bool,
    /// Why an OTA bundle was passed over.
    pub fallback_reason: Option<String>,
}

/// Offers a pinned or promoted OTA bundle without changing OTA state.
///
/// Register it as a plugin and choose [`ReadOnlyOtaProvider::PROVIDER`]. Clones share the last
/// report, so keep one and give the other to the engine.
#[derive(Clone)]
pub struct ReadOnlyOtaProvider(Arc<Inner>);

struct Inner {
    storage: Option<OtaStorage>,
    fallback: Arc<dyn BundleProvider>,
    pinned_hash: Option<String>,
    max_bundle_bytes: usize,
    last: Mutex<Option<ReadOnlyResolution>>,
}

/// A usable bundle, plus the reason if a better one was passed over.
struct Choice {
    candidate: Candidate,
    source: ReadOnlyBundleSource,
    skipped: Option<String>,
}

impl ReadOnlyOtaProvider {
    pub const PLUGIN_ID: &str = "@perigee/ota-read-only";
    pub const PROVIDER: &str = "@perigee/ota-read-only";

    /// Reads the directory an [`crate::OtaPlugin`] writes, without needing that plugin.
    ///
    /// With a `pinned_hash`, offers exactly that bundle, even while it is a staged trial. Without
    /// one, offers what the UI has promoted and ignores trials. Otherwise uses `fallback`.
    pub fn new(
        storage_dir: Option<PathBuf>,
        fallback: impl BundleProvider + 'static,
        pinned_hash: Option<String>,
    ) -> Self {
        Self::from_parts(
            storage_dir.map(OtaStorage::new),
            Arc::new(fallback),
            pinned_hash,
            MAX_BUNDLE_BYTES,
        )
    }

    /// Like [`Self::new`], with the bundled pack's bytes as the fallback.
    pub fn with_bundled_bytes(
        storage_dir: Option<PathBuf>,
        bundled_bytes: impl Into<Vec<u8>>,
        pinned_hash: Option<String>,
    ) -> Self {
        Self::new(
            storage_dir,
            BundledFallback(bundled_bytes.into()),
            pinned_hash,
        )
    }

    pub(crate) fn from_parts(
        storage: Option<OtaStorage>,
        fallback: Arc<dyn BundleProvider>,
        pinned_hash: Option<String>,
        max_bundle_bytes: usize,
    ) -> Self {
        Self(Arc::new(Inner {
            storage,
            fallback,
            pinned_hash,
            max_bundle_bytes,
            last: Mutex::new(None),
        }))
    }

    /// Reports the latest resolution. `None` before the first one and after a failed one.
    pub fn last_resolution(&self) -> Option<ReadOnlyResolution> {
        lock(&self.0.last).clone()
    }
}

impl Inner {
    fn choose(&self, request: &BundleRequest<'_>) -> Result<Choice, ProviderError> {
        let Some(storage) = &self.storage else {
            let why = self.pinned_hash.as_ref();
            let why = why.map(|_| "OTA storage is not configured".to_owned());
            return self.bundled(request, why);
        };
        let state = storage.load_state();
        let Some(pin) = &self.pinned_hash else {
            return self.promoted(storage, &state, request);
        };
        let why = match self.load(storage, &state, pin, request.installed) {
            Ok(candidate) => {
                return Ok(Choice {
                    candidate,
                    source: ReadOnlyBundleSource::Ota,
                    skipped: None,
                });
            }
            Err(why) => why,
        };
        // With packs promoted separately, the UI runs a composite that has no file of its own.
        if state.packs.values().any(|slot| slot.active.is_some()) {
            let promoted = self.promoted(storage, &state, request)?;
            if hash_of(&promoted.candidate) == *pin {
                return Ok(Choice {
                    skipped: None,
                    ..promoted
                });
            }
        }
        self.bundled(request, Some(why))
    }

    /// The promoted bundle with its promoted packs, which is what the UI runs without a trial.
    fn promoted(
        &self,
        storage: &OtaStorage,
        state: &OtaDiskState,
        request: &BundleRequest<'_>,
    ) -> Result<Choice, ProviderError> {
        let base = match &state.active {
            None => self.bundled(request, None)?,
            Some(active) => match self.load(storage, state, &active.hash, request.installed) {
                Ok(candidate) => Choice {
                    candidate,
                    source: ReadOnlyBundleSource::Ota,
                    skipped: None,
                },
                Err(why) => self.bundled(request, Some(why))?,
            },
        };
        match self.with_promoted_packs(storage, state, &base.candidate, request.installed) {
            Ok(None) => Ok(base),
            Ok(Some(candidate)) => Ok(Choice {
                candidate,
                source: ReadOnlyBundleSource::Ota,
                ..base
            }),
            Err(why) => Ok(Choice {
                skipped: Some(why),
                ..base
            }),
        }
    }

    fn with_promoted_packs(
        &self,
        storage: &OtaStorage,
        state: &OtaDiskState,
        base: &Candidate,
        installed: &Installed,
    ) -> Result<Option<Candidate>, String> {
        let mut composed = None;
        for (id, slot) in &state.packs {
            let Some(active) = &slot.active else { continue };
            let overlay = self.load(storage, state, &active.hash, installed)?;
            let next = splice_pack_into_bundle(composed.as_ref().unwrap_or(base), id, &overlay);
            composed = Some(next.ok_or_else(|| format!("bundle {} lacks {id}", active.hash))?);
        }
        if let Some(composed) = &composed {
            verify::verify_candidate(composed, self.max_bundle_bytes, Some(installed))
                .map_err(|err| format!("promoted packs: {err}"))?;
        }
        Ok(composed)
    }

    fn load(
        &self,
        storage: &OtaStorage,
        state: &OtaDiskState,
        hash: &str,
        installed: &Installed,
    ) -> Result<Candidate, String> {
        if state.is_quarantined(hash) {
            return Err(format!("bundle {hash} is quarantined"));
        }
        read_verified_bundle(storage, hash, self.max_bundle_bytes, installed)
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("bundle {hash} is not in OTA storage"))
    }

    fn bundled(
        &self,
        request: &BundleRequest<'_>,
        skipped: Option<String>,
    ) -> Result<Choice, ProviderError> {
        let candidate = self.fallback.resolve(request)?;
        let is_pin = (self.pinned_hash.as_ref()).is_some_and(|pin| *pin == hash_of(&candidate));
        Ok(Choice {
            candidate,
            source: ReadOnlyBundleSource::Bundled,
            skipped: skipped.filter(|_| !is_pin),
        })
    }
}

fn hash_of(candidate: &Candidate) -> String {
    verify::content_hash(&candidate.manifest).to_string()
}

impl BundleProvider for ReadOnlyOtaProvider {
    fn id(&self) -> &str {
        Self::PROVIDER
    }

    fn resolve(&self, request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        let choice = self.0.choose(request);
        *lock(&self.0.last) = choice.as_ref().ok().map(|choice| ReadOnlyResolution {
            source: choice.source,
            requested_hash: self.0.pinned_hash.clone(),
            resolved_hash: Some(hash_of(&choice.candidate)),
            fell_back_to_bundled: choice.source == ReadOnlyBundleSource::Bundled
                && choice.skipped.is_some(),
            fallback_reason: choice.skipped.clone(),
        });
        choice.map(|choice| choice.candidate)
    }
}

impl Plugin for ReadOnlyOtaProvider {
    fn id(&self) -> &str {
        Self::PLUGIN_ID
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.bundle_provider(Arc::new(self.clone()));
        Ok(())
    }
}
