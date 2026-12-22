//! One app-owned device calendar. The selected host stores it and writes only what changed.
#![forbid(unsafe_code)]
#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;
pub mod testing;
mod validate;

use modules::{CalendarAdapter, CalendarModule, ModuleValue, Pending, calendar::*};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};
use std::sync::Arc;

/// Events in one `sync`.
pub const MAX_EVENTS: usize = 1024;

/// The plugin calls `sync` and `remove` only while `status` is `Granted`, and `request` only on
/// a host that has app-owned calendars.
pub trait CalendarActions: Send + Sync {
    fn status(&self) -> Result<StatusResult, ModuleFault>;
    fn request(&self) -> Result<RequestResult, ModuleFault>;
    /// The arguments are already validated. Events that ended before `from_ms` stay untouched.
    fn sync(&self, args: SyncArgs) -> Result<SyncResult, ModuleFault>;
    fn remove(&self) -> Result<bool, ModuleFault>;
}

#[derive(Clone)]
pub struct CalendarPlugin(Arc<dyn CalendarActions>);
impl CalendarPlugin {
    pub fn new(host: Arc<dyn CalendarActions>) -> Self {
        Self(host)
    }
}
impl Plugin for CalendarPlugin {
    fn id(&self) -> &'static str {
        "@perigee/calendar"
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
struct Factory(ModuleSpec, Arc<dyn CalendarActions>);
impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(CalendarAdapter(Instance {
            host: self.1.clone(),
            headless: scope.is_headless(),
        })))
    }
}

struct Instance {
    host: Arc<dyn CalendarActions>,
    headless: bool,
}
impl Instance {
    fn run<T: ModuleValue + 'static>(
        &self,
        f: impl FnOnce(&dyn CalendarActions) -> Result<T, ModuleFault> + Send + 'static,
    ) -> Pending<T> {
        let host = self.host.clone();
        Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("calendar call cancelled"));
            }
            f(&*host)
        })
    }
    fn change<T: ModuleValue + 'static>(
        &self,
        f: impl FnOnce(&dyn CalendarActions) -> Result<T, ModuleFault> + Send + 'static,
    ) -> Pending<T> {
        self.run(|h| match h.status()? {
            StatusResult::Granted => f(h),
            StatusResult::Unsupported => Err(unsupported()),
            _ => Err(ModuleFault::denied("no calendar access")),
        })
    }
}
fn unsupported() -> ModuleFault {
    ModuleFault::unsupported("no app-owned calendars here")
}
impl CalendarModule for Instance {
    fn status(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<StatusResult>, ModuleFault> {
        Ok(self.run(|h| h.status()))
    }
    fn request(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<RequestResult>, ModuleFault> {
        if self.headless {
            return Err(ModuleFault::unavailable("permission prompt requires UI"));
        }
        Ok(self.run(|h| match h.status()? {
            StatusResult::Unsupported => Err(unsupported()),
            _ => h.request(),
        }))
    }
    fn sync(
        &mut self,
        _: &mut Call<'_>,
        args: SyncArgs,
    ) -> Result<Pending<SyncResult>, ModuleFault> {
        validate::sync(&args)?;
        Ok(self.change(move |h| h.sync(args)))
    }
    fn remove(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<bool>, ModuleFault> {
        Ok(self.change(|h| h.remove()))
    }
}
