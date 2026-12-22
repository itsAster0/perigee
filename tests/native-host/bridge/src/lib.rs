#![forbid(unsafe_code)]
extern crate perigee_ffi as boltffi;
perigee_ffi::scaffolding!();
perigee_ffi::platform_notifications!();
perigee_ffi::platform_background!();

use perigee_builtins::{BundledAssets, Components};
use perigee_core::{Admission, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits};
use perigee_ffi::{PerigeeError, PerigeeErrorCode, export, guard};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_notifications::NotificationsPlugin;
use perigee_sdk::SDK_VERSION;
use perigee_types::{
    Version, VersionRange,
    pack::{Candidate, PackKind, PackManifest},
};
use platform_background::{JobOutcome, PlatformJobControl, ScheduledJob};
use platform_notifications::{HostNotifications, PlatformNotifications};
use std::sync::{Arc, OnceLock};

const PACK: &str = "@test/jobs";
const GRANTS: [&str; 2] = ["background.use", "notifications.use"];

fn sample() -> Candidate {
    let manifest = PackManifest {
        id: PACK.into(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("job.luau".into()),
        api: "0.1..1.0".parse().unwrap(),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: "0.1..1.0".parse().unwrap(),
        components: Default::default(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: ["@perigee/background", "@perigee/notifications"]
            .into_iter()
            .map(|name| (name.into(), VersionRange::compatible(Version::new(1, 0))))
            .collect(),
        optional: Default::default(),
        grants: GRANTS.map(String::from).to_vec(),
        codegen: Default::default(),
        files: vec![],
    };
    bundle(
        PACK,
        vec![PackSource {
            manifest,
            files: vec![(
                "job.luau".into(),
                include_bytes!("../../lua/job.luau").to_vec(),
            )],
        }],
    )
}
#[export]
pub fn job_hash() -> Result<String, PerigeeError> {
    guard(|| Ok(perigee_pack::hash(&sample().manifest).to_string()))
}

#[export]
pub fn run_job(
    job: ScheduledJob,
    hash: String,
    control: Arc<dyn PlatformJobControl>,
    notifications: Arc<dyn PlatformNotifications>,
) -> Result<JobOutcome, PerigeeError> {
    guard(|| {
        static HOST: OnceLock<Admission> = OnceLock::new();
        let admission = HOST
            .get_or_init(|| Admission::new(Limits::default()).expect("valid defaults"))
            .clone();
        let builder = EngineBuilder::new(EngineConfig {
            admission,
            platform: perigee_ffi::platform(),
            renderer: None,
            debug: false,
        })
        .grant_policy(GrantPolicy::deny_all().allow(PACK, GRANTS))
        .vm_factory(LuauFactory::new())
        .plugin(Components)
        .plugin(BundledAssets::new(sample().encode()))
        .provider(BundledAssets::PROVIDER)
        .plugin(NotificationsPlugin::new(Arc::new(HostNotifications(
            notifications,
        ))));
        let grants = GrantSet::try_from_iter(GRANTS)
            .map_err(|e| PerigeeError::new(PerigeeErrorCode::Invalid, &e))?;
        Ok(platform_background::run(
            builder, job, &hash, grants, 20_000, &*control,
        ))
    })
}
