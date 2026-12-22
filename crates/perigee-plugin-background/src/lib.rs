//! Job management and one-use completion for a dedicated renderer-free engine.
#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;
use modules::{BackgroundAdapter, BackgroundModule, ModuleValue, Pending, background::*};
use perigee_sdk::{
    Call, ContextScope, LifecycleEvent, Module, ModuleFactory, Observer, Plugin, PluginError,
    Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};
use std::sync::{
    Arc,
    mpsc::{Receiver, SyncSender, sync_channel},
};

pub trait Scheduler: Send + Sync {
    fn register(&self, job: RegisterArgs) -> Result<bool, ModuleFault>;
    fn cancel(&self, id: String) -> Result<bool, ModuleFault>;
    fn list(&self) -> Result<ListResult, ModuleFault>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub result: &'static str,
    pub error: &'static str,
}
impl Outcome {
    pub const fn failure(error: &'static str) -> Self {
        Self {
            result: "failure",
            error,
        }
    }
    pub const fn retry(error: &'static str) -> Self {
        Self {
            result: "retry",
            error,
        }
    }
}
struct Completion(SyncSender<Outcome>);
impl Observer for Completion {
    fn id(&self) -> &str {
        "@perigee/background/lifecycle"
    }
    fn on_lifecycle(&self, event: LifecycleEvent) {
        if let LifecycleEvent::HeadlessFailed { fault, .. } = event {
            let _ = self.0.try_send(Outcome::failure(fault.code.name()));
        }
    }
}

#[derive(Clone)]
pub struct BackgroundPlugin {
    scheduler: Option<Arc<dyn Scheduler>>,
    completion: Option<Arc<Completion>>,
}
impl BackgroundPlugin {
    pub fn new(scheduler: Arc<dyn Scheduler>) -> Self {
        Self {
            scheduler: Some(scheduler),
            completion: None,
        }
    }
    /// Use once in a fresh engine owned by one OS invocation.
    pub fn invocation() -> (Self, Receiver<Outcome>) {
        let (tx, rx) = sync_channel(1);
        (
            Self {
                scheduler: None,
                completion: Some(Arc::new(Completion(tx))),
            },
            rx,
        )
    }
}
impl Plugin for BackgroundPlugin {
    fn id(&self) -> &'static str {
        "@perigee/background"
    }
    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.module(Arc::new(Factory(spec(), self.clone())));
        if let Some(c) = &self.completion {
            r.observer(c.clone())
        }
        r.script(SCRIPT);
        Ok(())
    }
}
struct Factory(ModuleSpec, BackgroundPlugin);
impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(BackgroundAdapter(self.1.clone())))
    }
}

pub fn valid_name(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn validate(a: &RegisterArgs) -> Result<(), ModuleFault> {
    if !valid_name(&a.id)
        || !valid_name(&a.handler)
        || a.input.as_ref().is_some_and(|v| v.len() > 4096)
        || a.interval_ms
            .is_some_and(|ms| !(900_000.0..=31_536_000_000.0).contains(&ms) || ms.fract() != 0.0)
        || a.delay_ms.is_some_and(|ms| {
            a.interval_ms.is_some() || !(0.0..=31_536_000_000.0).contains(&ms) || ms.fract() != 0.0
        })
    {
        return Err(ModuleFault::invalid_argument("invalid job"));
    }
    Ok(())
}
impl BackgroundPlugin {
    fn run<T: ModuleValue + 'static>(
        &self,
        f: impl FnOnce(&dyn Scheduler) -> Result<T, ModuleFault> + Send + 'static,
    ) -> Result<Pending<T>, ModuleFault> {
        let host = self
            .scheduler
            .clone()
            .ok_or(ModuleFault::unavailable("no scheduler"))?;
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("job operation cancelled"));
            }
            f(&*host)
        }))
    }
}
impl BackgroundModule for BackgroundPlugin {
    fn register(
        &mut self,
        _: &mut Call<'_>,
        a: RegisterArgs,
    ) -> Result<Pending<bool>, ModuleFault> {
        validate(&a)?;
        self.run(move |h| h.register(a))
    }
    fn cancel(&mut self, _: &mut Call<'_>, a: CancelArgs) -> Result<Pending<bool>, ModuleFault> {
        if !valid_name(&a.id) {
            return Err(ModuleFault::invalid_argument("invalid job id"));
        }
        self.run(move |h| h.cancel(a.id))
    }
    fn list(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<ListResult>, ModuleFault> {
        self.run(|h| {
            let rows = h.list()?;
            if rows.len() > 8
                || rows.iter().any(|r| {
                    !valid_name(&r.id)
                        || !valid_name(&r.handler)
                        || r.error.len() > 64
                        || r.result.len() > 16
                })
            {
                return Err(ModuleFault::limit("job records"));
            }
            Ok(rows)
        })
    }
    fn finish(&mut self, cx: &mut Call<'_>, a: FinishArgs) -> Result<bool, ModuleFault> {
        let result = match a.result.as_str() {
            "success" => "success",
            "retry" => "retry",
            "failure" => "failure",
            _ => return Err(ModuleFault::invalid_argument("invalid job result")),
        };
        let completion = self
            .completion
            .take()
            .filter(|_| cx.is_headless())
            .ok_or(ModuleFault::unavailable("no active job"))?;
        Ok(completion
            .0
            .try_send(Outcome {
                result,
                error: if result == "failure" { "handler" } else { "" },
            })
            .is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedule_bounds() {
        let mut a = RegisterArgs {
            id: "news".into(),
            handler: "fetch".into(),
            input: None,
            interval_ms: None,
            network: Some(true),
            delay_ms: None,
        };
        assert!(validate(&a).is_ok());
        a.interval_ms = Some(899999.0);
        assert!(validate(&a).is_err());
        a.interval_ms = Some(900000.0);
        assert!(validate(&a).is_ok());
        a.delay_ms = Some(0.0);
        assert!(validate(&a).is_err());
        a.interval_ms = None;
        a.input = Some("x".repeat(4097));
        assert!(validate(&a).is_err());
    }
}
