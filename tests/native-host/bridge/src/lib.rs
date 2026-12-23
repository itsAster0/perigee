#![forbid(unsafe_code)]
extern crate perigee_ffi as boltffi;
perigee_ffi::scaffolding!();
perigee_ffi::platform_notifications!();
perigee_ffi::platform_push!();
perigee_ffi::platform_background!();
perigee_ffi::platform_websocket!();

use perigee_builtins::{BundledAssets, Components};
use perigee_core::{Admission, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits};
use perigee_ffi::{PerigeeError, PerigeeErrorCode, export, guard};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_notifications::NotificationsPlugin;
use perigee_plugin_websocket::{PlatformTransport, WebSocketPlugin};
use perigee_sdk::{AfterClose, SDK_VERSION, SocketEvent, SocketMessage, SocketRequest, WebSockets};
use perigee_types::{
    Version, VersionRange,
    pack::{Candidate, PackKind, PackManifest},
};
use platform_background::{JobOutcome, PlatformJobControl, ScheduledJob};
use platform_notifications::{HostNotifications, PlatformNotifications};
use platform_push::{HostPush, PlatformPush};
use platform_websocket::{HostSockets, PlatformSockets};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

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
    push: Arc<dyn PlatformPush>,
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
        .plugin(
            NotificationsPlugin::new(Arc::new(HostNotifications(notifications)))
                .with_push(Arc::new(HostPush(push))),
        );
        let grants = GrantSet::try_from_iter(GRANTS)
            .map_err(|e| PerigeeError::new(PerigeeErrorCode::Invalid, &e))?;
        Ok(platform_background::run(
            builder, job, &hash, grants, 20_000, &*control,
        ))
    })
}

/// Talks to an echo server over the host's own sockets, as another plugin would. Returns what
/// happened, one line per event.
#[export]
pub fn echo(url: String, sockets: Arc<dyn PlatformSockets>) -> Result<String, PerigeeError> {
    guard(|| {
        let failed =
            |error: &dyn std::fmt::Display| PerigeeError::new(PerigeeErrorCode::Invalid, error);
        let transport = Arc::new(PlatformTransport::new(Arc::new(HostSockets(sockets))));
        let clock = Arc::new(perigee_core::SystemClock::new());
        let plugin = WebSocketPlugin::builder(transport, clock)
            .allow_any_host()
            .allow_ws_localhost(true)
            .build();
        let (send, events) = mpsc::channel();
        let deliver = Box::new(move |event| drop(send.send(event)));
        let request = SocketRequest {
            ping_interval_ms: Some(200),
            ..SocketRequest::new(url)
        };
        let socket = (plugin.client().connect(request, deliver)).map_err(|error| failed(&error))?;
        let large: Vec<u8> = (0..1024 * 1024).map(|n| (n % 251) as u8).collect();
        let mut lines = Vec::new();
        loop {
            // Longer than the pause between pings, so the server has to answer some.
            let quiet = Duration::from_secs(if lines.is_empty() { 30 } else { 2 });
            let Ok(event) = events.recv_timeout(quiet) else {
                if lines.last().is_some_and(|line| line == "quiet") {
                    break;
                }
                lines.push("quiet".to_owned());
                socket.close(4000, "done").map_err(|error| failed(&error))?;
                continue;
            };
            let mut send = |message| {
                if socket.send(message) != Ok(true) {
                    lines.push("not sent".to_owned());
                }
            };
            match event {
                SocketEvent::Open { .. } => {
                    send(SocketMessage::Text("héllo".into()));
                    send(SocketMessage::Binary(large.clone()));
                    lines.push("open".into());
                }
                SocketEvent::Message(SocketMessage::Text(text)) => lines.push(text),
                SocketEvent::Message(SocketMessage::Binary(bytes)) => {
                    lines.push(format!("{} {}", bytes.len(), bytes == large));
                }
                SocketEvent::Error(error) => lines.push(error.to_string()),
                SocketEvent::Closed { code, reason, next } => {
                    lines.push(format!("closed {code} {reason}"));
                    if next == AfterClose::End {
                        break;
                    }
                }
            }
        }
        Ok(lines.join("\n"))
    })
}
