//! Exports for native hosts. The only crate that may use `unsafe` or BoltFFI.
//!
//! An app's bridge builds an engine with the plugins it chose and returns a [`PerigeeEngine`]. It
//! uses the macros below, which expand to paths that start with `::boltffi`, so it needs
//! `extern crate perigee_ffi as boltffi;`. The native adapters wrap these exports. No app calls
//! them, and neither `close()` nor any error class may leave the adapter.

mod callbacks;
mod convert;

boltffi::scaffolding!();

#[doc(hidden)]
pub use boltffi::{__dart_sync_ffi, __private};
pub use boltffi::{data, error, export, scaffolding};
pub use callbacks::{PerigeeHost, PerigeeHostError, PerigeeSink, PerigeeTextPort};
pub use convert::{
    PerigeeComponent, PerigeeControl, PerigeeEntry, PerigeeError, PerigeeErrorCode, PerigeeEvent,
    PerigeeEventKind, PerigeeMount, PerigeeRenderer, PerigeeTarget, PerigeeUsage,
};

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};

use perigee_core::{
    BuildError, EngineBuilder, EngineHandle, GrantSet, InspectError, MemoryPressure, MountKind,
    MountRequest, Refused, ReloadError, SystemClock,
};
use perigee_types::pack::{Candidate, MAX_BUNDLE_BYTES};
use perigee_types::schema::Platform;
use perigee_types::wire::MAX_MESSAGE;
use perigee_types::{Env, SessionGen, SurfaceId, Value};

/// A constant, so that release builds drop the reload and inspection code itself.
const DEV_TOOLS: bool = cfg!(feature = "dev-tools");

#[cfg(not(panic = "unwind"))]
compile_error!("a panic must become an error here, so build with panic = \"unwind\"");

/// The native side of one engine.
#[derive(Clone)]
pub struct Callbacks {
    pub text: Arc<dyn PerigeeTextPort>,
    pub sink: Arc<dyn PerigeeSink>,
    pub host: Arc<dyn PerigeeHost>,
}

/// What this library was built for. A computer, where only tests run, counts as Android.
pub fn platform() -> Platform {
    if cfg!(target_os = "ios") {
        Platform::Ios
    } else {
        Platform::Android
    }
}

/// One engine and its thread. Every call returns at once, except `load_bundle` and `join`.
#[export]
pub struct PerigeeEngine {
    handle: EngineHandle,
    thread: Mutex<Option<JoinHandle<()>>>,
    id: ThreadId,
}

impl PerigeeEngine {
    /// For a bridge, which has chosen the script language, the plugins and the limits.
    pub fn start(builder: EngineBuilder, callbacks: Callbacks) -> Result<Self, PerigeeError> {
        guard(|| {
            let engine = builder
                .text_port(Arc::new(callbacks::Text(callbacks.text)))
                .batch_sink(Arc::new(callbacks::Sink(callbacks.sink)))
                .observer(Arc::new(callbacks::Host(callbacks.host)))
                .clock(Arc::new(SystemClock::new()))
                .build()
                .map_err(|error: BuildError| {
                    PerigeeError::new(PerigeeErrorCode::Invalid, &error)
                })?;
            let running = engine
                .spawn()
                .map_err(|error| PerigeeError::new(PerigeeErrorCode::Full, &error))?;
            Ok(Self {
                handle: running.handle,
                id: running.thread.thread().id(),
                thread: Mutex::new(Some(running.thread)),
            })
        })
    }
}

/// Dropping only asks the thread to end, because this may be a UI thread.
impl Drop for PerigeeEngine {
    fn drop(&mut self) {
        self.handle.stop();
    }
}

#[export]
impl PerigeeEngine {
    /// Asks the app's bundle source and checks the answer. It may read files, so never call it on
    /// a UI thread. Returns the hash of the bundle that later mounts use.
    pub fn load_bundle(&self, targeting: Vec<PerigeeEntry>) -> Result<String, PerigeeError> {
        guard(|| {
            let targeting = convert::entries(targeting);
            let bundle = self.handle.load_bundle(&targeting)?;
            Ok(bundle.hash().to_string())
        })
    }

    /// The first one has the number 1 in every message.
    pub fn components(&self) -> Result<Vec<PerigeeComponent>, PerigeeError> {
        guard(|| {
            let component = |(name, control): (&str, Option<&str>)| PerigeeComponent {
                name: name.to_owned(),
                control: control.map(str::to_owned),
            };
            Ok(self.handle.components().map(component).collect())
        })
    }

    /// `environment` and `input` are encoded `Env` and `Value`.
    pub fn mount(
        &self,
        surface: u32,
        headless: bool,
        environment: Vec<u8>,
        input: Option<Vec<u8>>,
    ) -> Result<PerigeeMount, PerigeeError> {
        guard(|| {
            let bundle = (self.handle.bundle())
                .ok_or(Refused::Invalid("load a bundle before the first mount"))?;
            let max_input = self.handle.surface_bytes().min(MAX_MESSAGE);
            if input.as_ref().is_some_and(|bytes| bytes.len() > max_input) {
                return Err(Refused::Full.into());
            }
            let mount = self.handle.mount(MountRequest {
                surface: SurfaceId(surface),
                kind: if headless {
                    MountKind::Headless
                } else {
                    MountKind::Ui
                },
                bundle,
                env: Env::decode(&environment).map_err(Refused::Wire)?,
                input: (input.map(|bytes| Value::decode(&bytes)).transpose())
                    .map_err(Refused::Wire)?,
            })?;
            Ok(mount.into())
        })
    }

    /// One encoded `ToEngine`.
    pub fn receive(&self, message: Vec<u8>) -> Result<(), PerigeeError> {
        guard(|| Ok(self.handle.receive(&message)?))
    }

    /// Validate the providers and preserve accepted events for the next attachment.
    pub fn prepare_design(
        &self,
        mount: PerigeeMount,
        design: Option<String>,
        overrides: Vec<PerigeeEntry>,
    ) -> Result<(), PerigeeError> {
        guard(|| {
            let providers = convert::entries(overrides)
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect();
            self.handle
                .prepare_design(mount.into(), design.as_deref(), &providers)
                .map_err(|error| match error {
                    perigee_core::SelectDesignError::Refused(reason) => reason.into(),
                    other => PerigeeError::new(PerigeeErrorCode::Invalid, &other),
                })
        })
    }

    /// One encoded `Value`. It replaces the last one that the scripts haven't seen.
    pub fn update_input(&self, mount: PerigeeMount, value: Vec<u8>) -> Result<(), PerigeeError> {
        guard(|| {
            if value.len() > self.handle.surface_bytes().min(MAX_MESSAGE) {
                return Err(Refused::Full.into());
            }
            let value = Value::decode(&value).map_err(Refused::Wire)?;
            Ok(self.handle.update_input(mount.into(), value)?)
        })
    }

    pub fn dispose(&self, mount: PerigeeMount) -> Result<(), PerigeeError> {
        guard(|| Ok(self.handle.dispose(mount.into())?))
    }

    /// Replaces user grants for the active mount on `surface`.
    pub fn set_surface_grants(
        &self,
        surface: u32,
        grants: Vec<String>,
    ) -> Result<(), PerigeeError> {
        guard(|| {
            let grants = GrantSet::try_from_iter(grants)
                .map_err(|err| PerigeeError::new(PerigeeErrorCode::Invalid, &err))?;
            Ok(self.handle.set_surface_grants(SurfaceId(surface), grants)?)
        })
    }

    /// Revokes `grant` across all active and pending mounts and headless contexts.
    pub fn revoke_grant(&self, grant: String) -> Result<(), PerigeeError> {
        guard(|| Ok(self.handle.revoke_grant(&grant)?))
    }

    /// Retires `session`, cancelling all tasks/streams, releasing handles/leases and unmounting
    /// surfaces bound to that session.
    pub fn retire_session(&self, session: u64) -> Result<(), PerigeeError> {
        guard(|| Ok(self.handle.retire_session(SessionGen(session))?))
    }

    /// Signals host memory pressure (`1 = Moderate`, `2 = Critical`) to trim reconstructible caches.
    pub fn memory_pressure(&self, level: u8) -> Result<(), PerigeeError> {
        guard(|| {
            let pressure = match level {
                1 => MemoryPressure::Moderate,
                2 => MemoryPressure::Critical,
                _ => return Err(Refused::Invalid("unknown memory pressure level").into()),
            };
            Ok(self.handle.memory_pressure(pressure)?)
        })
    }

    pub fn usage(&self) -> Result<PerigeeUsage, PerigeeError> {
        guard(|| Ok(self.handle.usage().into()))
    }

    /// Debug-only hot reload of an encoded `Candidate` bundle. Returns the accepted bundle hash.
    pub fn reload_candidate(&self, candidate: Vec<u8>) -> Result<String, PerigeeError> {
        guard(|| {
            if !DEV_TOOLS {
                return Err(ReloadError::Unavailable("built without dev-tools").into());
            }
            if candidate.len() > MAX_BUNDLE_BYTES {
                return Err(Refused::Full.into());
            }
            let candidate = Candidate::decode(&candidate).map_err(Refused::Wire)?;
            let hash = self.handle.reload_candidate(candidate)?;
            Ok(hash.to_string())
        })
    }

    /// Debug-only structural inspection of a live surface encoded as safe JSON.
    pub fn inspect(&self, surface: u32) -> Result<String, PerigeeError> {
        guard(|| {
            if !DEV_TOOLS {
                return Err(InspectError::Unavailable.into());
            }
            let inspection = self.handle.inspect(SurfaceId(surface))?;
            Ok(convert::inspection_json(&inspection))
        })
    }

    /// Disposes every mount and ends the thread soon.
    pub fn stop(&self) -> Result<(), PerigeeError> {
        guard(|| {
            self.handle.stop();
            Ok(())
        })
    }

    /// Stops and waits until everything is released. Never call it on a UI thread or from a
    /// callback.
    pub fn join(&self) -> Result<(), PerigeeError> {
        guard(|| {
            self.handle.stop();
            if self.id == thread::current().id() {
                return Err(Refused::Invalid("the engine can't wait for itself").into());
            }
            // The lock ends here. A callback that asks meanwhile must get its answer.
            let thread = (self.thread.lock().unwrap_or_else(PoisonError::into_inner)).take();
            if thread.is_some_and(|thread| thread.join().is_err()) {
                let why = "the engine thread panicked";
                return Err(PerigeeError::new(PerigeeErrorCode::Panicked, &why));
            }
            Ok(())
        })
    }
}

/// Turns a panic into an error before it reaches the generated code, which would end the process.
/// A bridge wraps its own exports in it.
pub fn guard<T>(work: impl FnOnce() -> Result<T, PerigeeError>) -> Result<T, PerigeeError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let text = (panic.downcast_ref::<String>().map(String::as_str))
            .or_else(|| panic.downcast_ref::<&str>().copied());
        let why = text.unwrap_or("no message");
        Err(PerigeeError::new(PerigeeErrorCode::Panicked, &why))
    })
}
