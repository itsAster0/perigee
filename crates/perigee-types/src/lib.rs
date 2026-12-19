//! Data shared by every layer: IDs, geometry, environment, events and wire records.

#![forbid(unsafe_code)]

pub mod clock;
pub mod env;
pub mod error;
pub mod geometry;
pub mod ids;
pub mod schema;
pub mod shared;
pub mod value;
pub mod wire;

pub use clock::Clock;
pub use env::Env;
pub use error::Fault;
pub use geometry::PxRect;
pub use ids::*;
pub use value::{PropValue, Value};
