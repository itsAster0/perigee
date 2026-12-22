//! One app-owned Do Not Disturb rule. The selected host stores its schedule and keeps it on time.
#![forbid(unsafe_code)]
#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;
pub mod testing;
mod validate;

use modules::{DndAdapter, DndModule, ModuleValue, Pending, dnd::*};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};
use std::sync::Arc;

/// Windows in one schedule.
pub const MAX_WINDOWS: usize = 256;

/// The plugin calls the other three only while `status` reports `supported`.
pub trait DndActions: Send + Sync {
    fn status(&self) -> Result<StatusResult, ModuleFault>;
    fn open_access_settings(&self) -> Result<bool, ModuleFault>;
    /// Replaces the whole schedule or nothing. The arguments are already validated.
    fn set_rule(&self, args: SetRuleArgs) -> Result<bool, ModuleFault>;
    fn remove_rule(&self) -> Result<bool, ModuleFault>;
}

#[derive(Clone)]
pub struct DndPlugin(Arc<dyn DndActions>);
impl DndPlugin {
    pub fn new(host: Arc<dyn DndActions>) -> Self {
        Self(host)
    }
}
impl Plugin for DndPlugin {
    fn id(&self) -> &'static str {
        "@perigee/dnd"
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
struct Factory(ModuleSpec, Arc<dyn DndActions>);
impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(DndAdapter(Instance {
            host: self.1.clone(),
            headless: scope.is_headless(),
        })))
    }
}

struct Instance {
    host: Arc<dyn DndActions>,
    headless: bool,
}
impl Instance {
    fn run<T: ModuleValue + 'static>(
        &self,
        f: impl FnOnce(&dyn DndActions) -> Result<T, ModuleFault> + Send + 'static,
    ) -> Pending<T> {
        let host = self.host.clone();
        Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("Do Not Disturb call cancelled"));
            }
            f(&*host)
        })
    }
    fn act(
        &self,
        f: impl FnOnce(&dyn DndActions) -> Result<bool, ModuleFault> + Send + 'static,
    ) -> Pending<bool> {
        self.run(|h| {
            if !h.status()?.supported {
                return Err(ModuleFault::unsupported("no Do Not Disturb rules here"));
            }
            f(h)
        })
    }
}
impl DndModule for Instance {
    fn status(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<StatusResult>, ModuleFault> {
        Ok(self.run(|h| h.status()))
    }
    fn open_access_settings(
        &mut self,
        _: &mut Call<'_>,
        _: (),
    ) -> Result<Pending<bool>, ModuleFault> {
        if self.headless {
            return Err(ModuleFault::unavailable("access settings require UI"));
        }
        Ok(self.act(|h| h.open_access_settings()))
    }
    fn set_rule(
        &mut self,
        _: &mut Call<'_>,
        args: SetRuleArgs,
    ) -> Result<Pending<bool>, ModuleFault> {
        validate::rule(&args)?;
        Ok(self.act(move |h| h.set_rule(args)))
    }
    fn remove_rule(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<bool>, ModuleFault> {
        Ok(self.act(|h| h.remove_rule()))
    }
}
