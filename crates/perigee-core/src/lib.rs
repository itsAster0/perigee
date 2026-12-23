//! The engine loop. It knows neither Luau nor any platform.
//!
//! An [`EngineHandle`] takes messages from any thread and never waits. One owner thread runs the
//! scripts, the tree and the layout, and hands finished batches to a [`BatchSink`].

#![forbid(unsafe_code)]

mod background;
mod engine;
mod handles;
mod headless;
mod lifecycle;
mod measure;
mod modules;
mod observer;
mod queue;
mod sessions;
mod streams;
mod surface;
mod tick;
mod trace;
mod workers;

pub use engine::{
    Account, Admission, BuildError, EngineBuilder, EngineConfig, EngineHandle, InspectError,
    InspectedNode, InspectedProp, Inspection, LoadError, MountKind, MountRequest, PluginUsage,
    Refused, ReloadError, ReloadState, SelectDesignError, Usage,
};
pub use handles::HandleStats;
pub use headless::{HeadlessId, HeadlessRequest, HostEventStats};
pub use observer::ObserverStats;
// Whoever builds an engine needs these too.
pub use perigee_layout::Recovery;
pub use perigee_sdk::limits::{Limits, PluginLimits};
pub use perigee_sdk::{GrantPolicy, GrantSet, InvalidGrant, Renderer};
pub use perigee_types::MemoryPressure;

pub use lifecycle::{MountEvent, MountId, Observer};
pub use streams::StreamStats;
pub use surface::{BatchSink, SinkError};
pub use tick::{Engine, Manual, Next, Running, SystemClock};
pub use workers::WorkerStats;
