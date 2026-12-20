//! Data shared by every layer: IDs, geometry, environment, events and wire records.

#![forbid(unsafe_code)]

pub mod clock;
pub mod env;
pub mod error;
pub mod geometry;
pub mod ids;
pub mod pack;
pub mod schema;
pub mod shared;
pub mod text;
pub mod value;
pub mod version;
pub mod wire;

pub use clock::Clock;
pub use env::Env;
pub use error::Fault;
pub use geometry::PxRect;
pub use ids::*;
pub use value::{PropValue, Value, ValueBudget, ValueError, ValueLimits};
pub use version::{Version, VersionRange};
