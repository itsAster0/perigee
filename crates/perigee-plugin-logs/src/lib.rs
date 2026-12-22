//! Lets a pack read what the host and its plugins log.
//!
//! The host names the targets that packs may read. Lines of other targets are never stored. What
//! is stored has passed [`scrub`] first, and it stays in memory only.
#![forbid(unsafe_code)]

mod book;
mod capture;
#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;
mod scrub;

pub use book::{LogBook, LogBookBuilder};
pub use capture::LogSubscriber;
pub use scrub::scrub;
/// For hosts that don't depend on `tracing` themselves.
pub use tracing::{Level, level_filters::LevelFilter, subscriber::SetGlobalDefaultError};

use modules::{LogsAdapter, LogsModule, Stream, logs::*};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};
use std::sync::Arc;

/// Lines in one answer.
pub const MAX_READ: usize = 200;

#[derive(Clone, Debug)]
pub struct LogsPlugin(LogBook);

impl LogsPlugin {
    pub fn new(book: LogBook) -> Self {
        Self(book)
    }
}

impl Plugin for LogsPlugin {
    fn id(&self) -> &'static str {
        "@perigee/logs"
    }
    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.module(Arc::new(Factory(spec(), self.0.clone())));
        r.script(SCRIPT);
        Ok(())
    }
}

struct Factory(ModuleSpec, LogBook);

impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(LogsAdapter(Instance(self.1.clone()))))
    }
}

struct Instance(LogBook);

impl LogsModule for Instance {
    fn read(&mut self, _: &mut Call<'_>, args: ReadArgs) -> Result<ReadResult, ModuleFault> {
        let whole = |value: Option<i64>| match value.map(u64::try_from) {
            None => Ok(None),
            Some(Ok(value)) => Ok(Some(value)),
            Some(Err(_)) => Err(ModuleFault::invalid_argument("logs.read: negative number")),
        };
        let limit = match whole(args.limit)? {
            Some(0) => return Err(ModuleFault::invalid_argument("logs.read: limit is 0")),
            Some(limit) => usize::try_from(limit).unwrap_or(MAX_READ).min(MAX_READ),
            None => MAX_READ,
        };
        let (after, call) = (whole(args.after)?, whole(args.call)?);
        Ok(self.0.read(after.unwrap_or(0), call, limit))
    }

    fn watch(&mut self, _: &mut Call<'_>, _: ()) -> Result<Stream<WatchResult>, ModuleFault> {
        Ok(self.0.watch())
    }
}
