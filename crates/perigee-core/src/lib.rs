//! The engine loop. It knows neither Luau nor any platform.
//!
//! An [`EngineHandle`] takes messages from any thread and never waits. One owner thread runs the
//! scripts, the tree and the layout, and hands finished batches to a [`BatchSink`].

#![forbid(unsafe_code)]

mod engine;
mod lifecycle;
mod queue;
mod surface;
mod tick;
mod trace;

pub use engine::{
    Account, Admission, BuildError, EngineBuilder, EngineConfig, EngineHandle, LoadError,
    MountKind, MountRequest, Refused, Usage,
};
// Whoever builds an engine needs these too.
pub use perigee_layout::Recovery;
pub use perigee_sdk::Renderer;
pub use perigee_sdk::limits::Limits;

pub use lifecycle::{MountEvent, MountId, Observer};
pub use surface::{BatchSink, SinkError};
pub use tick::{Engine, Manual, Next, Running, SystemClock};
