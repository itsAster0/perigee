//! Release native bridge for the Course & Attendance Tracker sample app.

#![forbid(unsafe_code)]

// The export macros expand to `::boltffi::…`.
extern crate perigee_ffi as boltffi;

perigee_ffi::scaffolding!();

use std::sync::Arc;

use perigee_builtins::{BundledAssets, Components};
use perigee_core::{Admission, EngineBuilder, EngineConfig, GrantPolicy, Limits};
use perigee_ffi::{
    Callbacks, PerigeeEngine, PerigeeError, PerigeeErrorCode, PerigeeHost, PerigeeHostConfig,
    PerigeeRenderer, PerigeeSink, PerigeeTextPort, export, guard, platform,
};
use perigee_luau::LuauFactory;
use tracker_repo::TrackerRepoPlugin;

/// `bundle` is the file that `perigee pack build` wrote into the app's assets.
#[export]
pub fn perigee_engine(
    renderer: PerigeeRenderer,
    bundle: Vec<u8>,
    debug: bool,
    _host_config: PerigeeHostConfig,
    text: Arc<dyn PerigeeTextPort>,
    sink: Arc<dyn PerigeeSink>,
    host: Arc<dyn PerigeeHost>,
) -> Result<PerigeeEngine, PerigeeError> {
    guard(|| {
        let admission = Admission::new(Limits::default())
            .map_err(|error| PerigeeError::new(PerigeeErrorCode::Invalid, &error))?;
        let policy =
            GrantPolicy::deny_all().allow("@tracker/app", ["tracker.read", "tracker.write"]);
        let builder = EngineBuilder::new(EngineConfig {
            admission,
            platform: platform(),
            renderer: Some(renderer.into()),
            debug,
        })
        .grant_policy(policy)
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(TrackerRepoPlugin::default())
        .plugin(BundledAssets::new(bundle))
        .provider(BundledAssets::PROVIDER);
        PerigeeEngine::start_with_host_config(
            builder,
            Callbacks { text, sink, host },
            &_host_config,
        )
    })
}
