//! Data shared by every layer: IDs, geometry, environment, events and wire records.

#![forbid(unsafe_code)]

pub mod clock;
pub mod env;
pub mod error;
pub mod geometry;
pub mod ids;
pub mod module;
pub mod pack;
pub mod schema;
pub mod shared;
pub mod text;
pub mod value;
pub mod version;
pub mod wire;

pub use clock::{
    Clock, HOST_TIMEZONE_ID_KEY, HOST_UTC_OFFSET_MINUTES_KEY, clear_host_utc_offset_minutes,
    host_utc_offset_minutes, set_host_utc_offset_minutes,
};
pub use env::Env;
pub use error::{Fault, ModuleFault};
pub use geometry::PxRect;
pub use ids::*;
pub use module::{
    HandleMethod, HandleMethods, HostEvent, MemoryPressure, ModuleLimits, ModuleOpSpec, ModuleSpec,
    NativeRequirement, NativeRequirementKind, OpMode, Receiver, StreamMode,
};
pub use value::{
    HandleLease, HandleRef, PropValue, Value, ValueBudget, ValueError, ValueLimits,
    handle_kind_hash,
};
pub use version::{Version, VersionRange};
