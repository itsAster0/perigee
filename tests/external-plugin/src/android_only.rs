#![forbid(unsafe_code)]

use std::sync::Arc;

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply, SDK_VERSION,
};
use perigee_types::schema::Platform;
use perigee_types::{
    ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, NativeRequirement, NativeRequirementKind,
    OpId, OpMode, Value, Version, VersionRange,
};

pub const ANDROID_EVENTS_MODULE: &str = "@example/android-events";
pub const ANDROID_EVENT_RECEIVER: &str = "dev.example.chiphost.EVENT";

const ANDROID_EVENTS_SCRIPT: &str = r#"--!strict
local std = require("@perigee/std")

export type AndroidEvents = {
	read ping: (args: { read tag: string }) -> string,
}

local client: AndroidEvents = {
	ping = function(args: { read tag: string }): string
		return std.call_sync("@example/android-events", 1, args)
	end,
}

return table.freeze(client)
"#;

/// Unprivileged Android-only plugin declaring a platform-scoped module and an app-private receiver
/// requirement that hosts must explicitly accept on Android.
pub struct AndroidOnlyPlugin {
    plugin_id: String,
    module_name: Option<String>,
    requirement_value: Option<String>,
}

impl Default for AndroidOnlyPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl AndroidOnlyPlugin {
    pub fn new() -> Self {
        Self {
            plugin_id: ANDROID_EVENTS_MODULE.to_owned(),
            module_name: Some(ANDROID_EVENTS_MODULE.to_owned()),
            requirement_value: None,
        }
    }

    /// Creates a plugin claiming the same Android receiver with a distinct value, for testing
    /// requirement conflict detection.
    pub fn conflicting_receiver(plugin_id: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            module_name: None,
            requirement_value: Some(value.into()),
        }
    }

    pub fn receiver_requirement() -> NativeRequirement {
        NativeRequirement::new(
            Platform::Android,
            NativeRequirementKind::Receiver,
            ANDROID_EVENT_RECEIVER,
        )
    }
}

impl Plugin for AndroidOnlyPlugin {
    fn id(&self) -> &str {
        &self.plugin_id
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        let mut req = Self::receiver_requirement();
        if let Some(value) = &self.requirement_value {
            req = req.with_value(value.clone());
        }
        registrar.requirement(req);
        if let Some(name) = &self.module_name {
            registrar.module(Arc::new(AndroidEventsFactory::new(name.clone())));
            registrar.script(ANDROID_EVENTS_SCRIPT);
        }
        Ok(())
    }
}

struct AndroidEventsFactory {
    spec: ModuleSpec,
}

impl AndroidEventsFactory {
    fn new(name: String) -> Self {
        Self {
            spec: ModuleSpec {
                name: name.into(),
                version: Version::new(1, 0),
                doc: "Synthetic Android-only event probe.".into(),
                platforms: vec![Platform::Android],
                grants: vec![],
                ops: vec![ModuleOpSpec::new(1, "ping", OpMode::Sync)],
                limits: ModuleLimits::default(),
            },
        }
    }
}

impl ModuleFactory for AndroidEventsFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(AndroidEventsModule))
    }
}

struct AndroidEventsModule;

impl Module for AndroidEventsModule {
    fn call(&mut self, _cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        if op != OpId(1) {
            return Err(ModuleFault::invalid_argument("unknown op"));
        }
        let Value::Record(map) = args else {
            return Err(ModuleFault::invalid_argument("expected record"));
        };
        let Some(Value::Str(tag)) = map.get("tag") else {
            return Err(ModuleFault::invalid_argument("missing string `tag`"));
        };
        Ok(Reply::Ready(Value::Str(format!("android:{tag}"))))
    }
}
