//! Fakes for testing each layer alone. Never part of an app.

#![forbid(unsafe_code)]

mod fake_measurer;
mod fake_vm;
mod manual_clock;
mod mirror;
mod recording_host;

pub use fake_measurer::FakeMeasurer;
pub use fake_vm::{FakeFactory, Life, Script};
pub use manual_clock::ManualClock;
pub use mirror::Mirror;
pub use recording_host::{Change, RecordingHost};
