//! Data describing modules, native host requirements and host-originated events.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::ids::OpId;
use crate::schema::{Name, Platform};
use crate::value::{Value, ValueLimits, handle_kind_hash};
use crate::version::Version;

/// Delivery semantics of an owner-bound subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamMode {
    /// Latest-value state signal. A newer complete snapshot may replace an older one.
    State,
    /// Ordered event delivery. Equal items are preserved in order through the final consumer.
    Ordered,
}

impl StreamMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Ordered => "ordered",
        }
    }
}

/// Execution and reply contract declared for a module operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OpMode {
    /// Bounded, pure, small operation returning immediately with `Reply::Ready`.
    Sync,
    /// Asynchronous work returning `Reply::Pending`.
    Async,
    /// Owner-bound subscription returning `Reply::Stream`.
    Stream(StreamMode),
}

impl OpMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Async => "async",
            Self::Stream(StreamMode::State) => "stream.state",
            Self::Stream(StreamMode::Ordered) => "stream.ordered",
        }
    }
}

/// Resource ceilings for one module's calls and subscriptions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModuleLimits {
    pub max_arg_bytes: usize,
    pub max_result_bytes: usize,
    pub max_queue_items: usize,
    pub max_queue_bytes: usize,
    pub default_timeout_ms: u64,
}

impl ModuleLimits {
    pub const DEFAULT_ARG_BYTES: usize = 64 * 1024;
    pub const DEFAULT_RESULT_BYTES: usize = 256 * 1024;
    pub const DEFAULT_QUEUE_ITEMS: usize = 64;
    pub const DEFAULT_QUEUE_BYTES: usize = 256 * 1024;
    pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

    /// Returns [`ValueLimits`] for validating arguments crossing into this module.
    pub const fn arg_value_limits(self) -> ValueLimits {
        ValueLimits::new(
            ValueLimits::SCRIPT.max_depth,
            ValueLimits::SCRIPT.max_entries,
            self.max_arg_bytes,
        )
    }

    /// Returns [`ValueLimits`] for validating results crossing out of this module.
    pub const fn result_value_limits(self) -> ValueLimits {
        let max_entries = if self.max_result_bytes > Self::DEFAULT_RESULT_BYTES {
            let scaled = self.max_result_bytes / 16;
            if scaled > ValueLimits::SCRIPT.max_entries {
                scaled
            } else {
                ValueLimits::SCRIPT.max_entries
            }
        } else {
            ValueLimits::SCRIPT.max_entries
        };
        ValueLimits::new(
            ValueLimits::SCRIPT.max_depth,
            max_entries,
            self.max_result_bytes,
        )
    }

    /// Checks that every ceiling is strictly positive.
    pub const fn validate(self) -> Result<(), &'static str> {
        if self.max_arg_bytes == 0 {
            return Err("max_arg_bytes must be positive");
        }
        if self.max_result_bytes == 0 {
            return Err("max_result_bytes must be positive");
        }
        if self.max_queue_items == 0 {
            return Err("max_queue_items must be positive");
        }
        if self.max_queue_bytes == 0 {
            return Err("max_queue_bytes must be positive");
        }
        if self.default_timeout_ms == 0 {
            return Err("default_timeout_ms must be positive");
        }
        Ok(())
    }
}

impl Default for ModuleLimits {
    fn default() -> Self {
        Self {
            max_arg_bytes: Self::DEFAULT_ARG_BYTES,
            max_result_bytes: Self::DEFAULT_RESULT_BYTES,
            max_queue_items: Self::DEFAULT_QUEUE_ITEMS,
            max_queue_bytes: Self::DEFAULT_QUEUE_BYTES,
            default_timeout_ms: Self::DEFAULT_TIMEOUT_MS,
        }
    }
}

/// Publishes an operation as a method of the handles that its module registers.
///
/// It names no provider: a module only ever adds methods to its own handles.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Receiver {
    /// The argument that takes the handle.
    pub arg: String,
    /// The kind of handle, as the module registers it.
    pub resource: String,
}

/// Static descriptor of one operation offered by a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleOpSpec {
    pub id: OpId,
    pub name: String,
    pub mode: OpMode,
    pub doc: String,
    pub grants: Vec<String>,
    pub timeout_ms: Option<u64>,
    /// Scripts may also call it as `handle:name(args)`. The engine then verifies the handle
    /// before the module sees the call, whichever way it was made.
    pub receiver: Option<Receiver>,
}

impl ModuleOpSpec {
    pub fn new(id: u16, name: impl Into<String>, mode: OpMode) -> Self {
        Self {
            id: OpId(id),
            name: name.into(),
            mode,
            doc: String::new(),
            grants: Vec::new(),
            timeout_ms: None,
            receiver: None,
        }
    }

    pub fn doc(mut self, doc: impl Into<String>) -> Self {
        self.doc = doc.into();
        self
    }

    pub fn grant(mut self, grant: impl Into<String>) -> Self {
        self.grants.push(grant.into());
        self
    }

    pub fn timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    /// Makes it a method of the module's `resource` handles, which `arg` takes.
    pub fn receiver(mut self, arg: impl Into<String>, resource: impl Into<String>) -> Self {
        self.receiver = Some(Receiver {
            arg: arg.into(),
            resource: resource.into(),
        });
        self
    }
}

/// Static descriptor of a module offered by a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleSpec {
    pub name: Name,
    pub version: Version,
    pub doc: String,
    /// Empty means the module is portable across all platforms.
    pub platforms: Vec<Platform>,
    /// Module-level grants required at `require` and every operation call.
    pub grants: Vec<String>,
    pub ops: Vec<ModuleOpSpec>,
    pub limits: ModuleLimits,
}

impl ModuleSpec {
    pub fn op(&self, id: OpId) -> Option<&ModuleOpSpec> {
        self.ops.iter().find(|op| op.id == id)
    }

    pub fn op_named(&self, name: &str) -> Option<&ModuleOpSpec> {
        self.ops.iter().find(|op| op.name == name)
    }

    /// Empty `platforms` means every platform is supported.
    pub fn supports_platform(&self, platform: Platform) -> bool {
        self.platforms.is_empty() || self.platforms.contains(&platform)
    }

    pub fn effective_timeout_ms(&self, op: &ModuleOpSpec) -> u64 {
        op.timeout_ms.unwrap_or(self.limits.default_timeout_ms)
    }

    /// Deduplicated union of module-level and operation-level grants.
    pub fn required_grants<'a>(&'a self, op: &'a ModuleOpSpec) -> impl Iterator<Item = &'a str> {
        let mut seen = BTreeSet::new();
        self.grants
            .iter()
            .chain(op.grants.iter())
            .map(String::as_str)
            .filter(move |grant| seen.insert(*grant))
    }
}

/// One operation that scripts can call on a handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandleMethod {
    pub module: Name,
    pub op: OpId,
    pub mode: OpMode,
    /// The argument that takes the handle.
    pub arg: String,
}

/// What modules publish on their handles, by [`handle_kind_hash`] and then by name. Scripts can
/// read it only through a handle, and nothing can add to it later.
///
/// [`handle_kind_hash`]: crate::handle_kind_hash
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HandleMethods(BTreeMap<u64, BTreeMap<String, HandleMethod>>);

impl HandleMethods {
    pub fn new<'a>(modules: impl IntoIterator<Item = &'a ModuleSpec>) -> Self {
        let mut kinds: BTreeMap<u64, BTreeMap<String, HandleMethod>> = BTreeMap::new();
        for module in modules {
            for op in &module.ops {
                let Some(receiver) = &op.receiver else {
                    continue;
                };
                let kind = handle_kind_hash(&module.name, &receiver.resource);
                let method = HandleMethod {
                    module: module.name.clone(),
                    op: op.id,
                    mode: op.mode,
                    arg: receiver.arg.clone(),
                };
                kinds
                    .entry(kind)
                    .or_default()
                    .insert(op.name.clone(), method);
            }
        }
        Self(kinds)
    }

    /// The methods of one kind of handle, or nothing if its module publishes none.
    pub fn of(&self, kind_hash: u64) -> Option<&BTreeMap<String, HandleMethod>> {
        self.0.get(&kind_hash)
    }
}

/// Host memory pressure signal used to shed reconstructible caches and inactive state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemoryPressure {
    Moderate = 1,
    Critical = 2,
}

/// Category of host configuration that a native plugin requires on a platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NativeRequirementKind {
    Permission,
    ManifestEntry,
    Dependency,
    Receiver,
    Lifecycle,
    UsageDescription,
    Entitlement,
}

impl NativeRequirementKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::ManifestEntry => "manifest_entry",
            Self::Dependency => "dependency",
            Self::Receiver => "receiver",
            Self::Lifecycle => "lifecycle",
            Self::UsageDescription => "usage_description",
            Self::Entitlement => "entitlement",
        }
    }
}

impl fmt::Display for NativeRequirementKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One platform build or wiring requirement declared by a plugin and accepted by the host.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NativeRequirement {
    pub platform: Platform,
    pub kind: NativeRequirementKind,
    pub name: String,
    pub value: Option<String>,
}

impl NativeRequirement {
    pub fn new(platform: Platform, kind: NativeRequirementKind, name: impl Into<String>) -> Self {
        Self {
            platform,
            kind,
            name: name.into(),
            value: None,
        }
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }
}

impl fmt::Display for NativeRequirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let platform = match self.platform {
            Platform::Android => "android",
            Platform::Ios => "ios",
        };
        match &self.value {
            Some(value) => write!(f, "{platform} {} {}={value}", self.kind, self.name),
            None => write!(f, "{platform} {} {}", self.kind, self.name),
        }
    }
}

/// A validated host or OS event routed to a live subscription or headless context.
#[derive(Clone, Debug, PartialEq)]
pub struct HostEvent {
    pub channel: String,
    pub payload: Value,
    pub expires_at_ms: Option<u64>,
}

impl HostEvent {
    pub fn new(channel: impl Into<String>, payload: Value) -> Self {
        Self {
            channel: channel.into(),
            payload,
            expires_at_ms: None,
        }
    }

    pub fn expires_at(mut self, expires_at_ms: u64) -> Self {
        self.expires_at_ms = Some(expires_at_ms);
        self
    }

    pub fn is_expired(&self, now_ms: u64) -> bool {
        self.expires_at_ms
            .is_some_and(|deadline| now_ms >= deadline)
    }
}
