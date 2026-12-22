//! Local notifications. The selected host owns authorization and delivery.
#![forbid(unsafe_code)]
#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

use modules::{ModuleValue, NotificationsAdapter, NotificationsModule, Pending, notifications::*};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};
use std::sync::Arc;

pub trait Notifications: Send + Sync {
    fn permission(&self, prompt: bool) -> Result<String, ModuleFault>;
    fn channel(&self, args: ChannelArgs) -> Result<bool, ModuleFault>;
    fn post(&self, args: PostArgs) -> Result<bool, ModuleFault>;
    fn cancel(&self, id: String) -> Result<bool, ModuleFault>;
}

#[derive(Clone)]
pub struct NotificationsPlugin(Arc<dyn Notifications>);
impl NotificationsPlugin {
    pub fn new(host: Arc<dyn Notifications>) -> Self {
        Self(host)
    }
}
impl Plugin for NotificationsPlugin {
    fn id(&self) -> &'static str {
        "@perigee/notifications"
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
struct Factory(ModuleSpec, Arc<dyn Notifications>);
impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(NotificationsAdapter(Instance {
            host: self.1.clone(),
            headless: scope.is_headless(),
        })))
    }
}

struct Instance {
    host: Arc<dyn Notifications>,
    headless: bool,
}
impl Instance {
    fn run<T: ModuleValue + 'static>(
        &self,
        f: impl FnOnce(&dyn Notifications) -> Result<T, ModuleFault> + Send + 'static,
    ) -> Pending<T> {
        let host = self.host.clone();
        Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("notification cancelled"));
            }
            f(&*host)
        })
    }
}
fn valid_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn check(ok: bool) -> Result<(), ModuleFault> {
    ok.then_some(())
        .ok_or(ModuleFault::invalid_argument("invalid notification"))
}
fn validate(a: &PostArgs) -> Result<(), ModuleFault> {
    check(
        valid_id(&a.id)
            && valid_id(&a.channel)
            && (1..=256).contains(&a.title.len())
            && a.body.len() <= 2048
            && a.at_ms
                .is_none_or(|t| (0.0..=253402300799999.0).contains(&t) && t.fract() == 0.0)
            && a.route.as_deref().is_none_or(|s| {
                !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
            })
            && a.params.as_ref().is_none_or(|p| {
                a.route.is_some()
                    && p.len() <= 16
                    && p.iter().all(|(k, v)| valid_id(k) && v.len() <= 256)
                    && p.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() <= 1024
            }),
    )
}

impl NotificationsModule for Instance {
    fn status(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<String>, ModuleFault> {
        Ok(self.run(|h| h.permission(false)))
    }
    fn request(&mut self, _: &mut Call<'_>, _: ()) -> Result<Pending<String>, ModuleFault> {
        if self.headless {
            return Err(ModuleFault::unavailable("permission prompt requires UI"));
        }
        Ok(self.run(|h| h.permission(true)))
    }
    fn channel(
        &mut self,
        _: &mut Call<'_>,
        args: ChannelArgs,
    ) -> Result<Pending<bool>, ModuleFault> {
        check(valid_id(&args.id) && (1..=128).contains(&args.name.len()))?;
        Ok(self.run(move |h| h.channel(args)))
    }
    fn post(&mut self, _: &mut Call<'_>, args: PostArgs) -> Result<Pending<bool>, ModuleFault> {
        validate(&args)?;
        Ok(self.run(move |h| h.post(args)))
    }
    fn cancel(&mut self, _: &mut Call<'_>, args: CancelArgs) -> Result<Pending<bool>, ModuleFault> {
        check(valid_id(&args.id))?;
        Ok(self.run(move |h| h.cancel(args.id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds() {
        let mut a = PostArgs {
            id: "inbox".into(),
            channel: "news".into(),
            title: "News".into(),
            body: String::new(),
            at_ms: None,
            route: None,
            params: None,
        };
        assert!(validate(&a).is_ok());
        a.params = Some([("id".into(), "42".into())].into());
        assert!(validate(&a).is_err());
        a.route = Some("inbox".into());
        assert!(validate(&a).is_ok());
        a.at_ms = Some(f64::NAN);
        assert!(validate(&a).is_err());
        a.at_ms = None;
        a.params = Some((0..17).map(|n| (n.to_string(), "x".into())).collect());
        assert!(validate(&a).is_err());
        assert!(!valid_id(&"x".repeat(65)));
    }
}
