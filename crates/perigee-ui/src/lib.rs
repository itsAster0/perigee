//! The retained tree. It knows which changes are valid, and nothing about scripts, layout or
//! native controls.
//!
//! All changes go through a [`Txn`]. Committing one yields the shortest list of operations that
//! brings a renderer from the last committed tree to this one.

#![forbid(unsafe_code)]

mod ops;
mod owner;
mod snapshot;
mod transaction;
mod tree;

pub use transaction::Txn;
pub use tree::{Binding, SURFACE, Tree, UiFault, UiLimits};
