//! Per-context module host, strict import enforcement, argument/result validation and owner
//! hierarchy tracking.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use perigee_sdk::{Call, CancelFlag, ContextScope, Module, Origin, Registry, Reply};
use perigee_types::env::AppState;
use perigee_types::error::{FaultCode, Phase, safe_panic_message};
use perigee_types::{
    AttachmentId, GrantEpoch, HandleRef, LeaseId, ModuleLimits, NodeId, OpId, OpMode, OwnerId,
    Receiver, SessionGen, Value, ValueError,
};
use perigee_vm::HostError;

use crate::engine::PluginBudgets;
use crate::handles::HandleTable;
use crate::queue::weight;

/// Tracks owner scopes and parent-child nesting for one execution context so releasing an owner
/// reliably cancels tasks and streams owned by any descendant scope.
#[derive(Debug)]
pub(crate) struct OwnerTree {
    owners: BTreeMap<OwnerId, OwnerNode>,
    last_owner: OwnerId,
}

#[derive(Debug, Default)]
struct OwnerNode {
    parent: OwnerId,
    children: BTreeSet<OwnerId>,
}

impl Default for OwnerTree {
    fn default() -> Self {
        let mut owners = BTreeMap::new();
        owners.insert(OwnerId(0), OwnerNode::default());
        Self {
            owners,
            last_owner: OwnerId(0),
        }
    }
}

impl OwnerTree {
    pub fn is_alive(&self, id: OwnerId) -> bool {
        self.owners.contains_key(&id)
    }

    /// Allocates and opens a new child owner (used by headless contexts that have no UI tree).
    pub fn open(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
        if !self.is_alive(parent) {
            return Err(HostError::new(
                FaultCode::StaleHandle,
                "its scope was released",
            ));
        }
        let id = self
            .last_owner
            .0
            .checked_add(1)
            .map(OwnerId)
            .ok_or_else(|| HostError::new(FaultCode::Limit, "too many owners"))?;
        self.last_owner = id;
        self.record_open(parent, id);
        Ok(id)
    }

    /// Records a child owner opened by an external authority (`perigee_ui::Txn`).
    pub fn record_open(&mut self, parent: OwnerId, id: OwnerId) {
        if let Some(node) = self.owners.get_mut(&parent) {
            node.children.insert(id);
        }
        self.owners.insert(
            id,
            OwnerNode {
                parent,
                children: BTreeSet::new(),
            },
        );
        if id.0 > self.last_owner.0 {
            self.last_owner = id;
        }
    }

    /// Releases `id` and all nested descendants, returning every owner ID whose resources must be
    /// torn down. The root owner `OwnerId(0)` remains present after clearing its children.
    pub fn release(&mut self, id: OwnerId) -> Result<Vec<OwnerId>, HostError> {
        let Some(parent) = self.owners.get(&id).map(|node| node.parent) else {
            return Err(HostError::new(
                FaultCode::StaleHandle,
                "its scope was released",
            ));
        };
        let mut released = vec![id];
        let mut cursor = 0;
        while let Some(&current) = released.get(cursor) {
            if let Some(node) = self.owners.get(&current) {
                released.extend(node.children.iter().copied());
            }
            cursor += 1;
        }
        if id == OwnerId(0) {
            if let Some(root) = self.owners.get_mut(&OwnerId(0)) {
                root.children.clear();
            }
            for child in released.iter().skip(1) {
                self.owners.remove(child);
            }
        } else {
            if let Some(parent_node) = self.owners.get_mut(&parent) {
                parent_node.children.remove(&id);
            }
            for doomed in &released {
                self.owners.remove(doomed);
            }
        }
        Ok(released)
    }
}

/// Validated outcome of [`ModuleHost::call`], ready for the engine to return, submit or connect.
pub(crate) struct PreparedCall {
    pub reply: Reply,
    pub plugin: String,
    pub limits: ModuleLimits,
    pub arg_bytes: usize,
    pub timeout_ms: u64,
    pub session_scoped: bool,
    pub grant_epoch: GrantEpoch,
    pub required_grants: Vec<String>,
}

/// A module within one context. After a panic its state can't be trusted, so it is dropped and
/// never entered again. Another context still opens an instance of its own.
enum Instance {
    Open(Box<dyn Module>),
    Retired,
}

/// Why an instance returned nothing.
enum Stopped {
    /// It panicked just now.
    Panicked,
    /// It panicked earlier.
    Retired,
}

impl Stopped {
    fn into_error(self, phase: Phase) -> HostError {
        match self {
            Self::Panicked => HostError::new(FaultCode::Internal, safe_panic_message(phase)),
            Self::Retired => HostError::new(FaultCode::Unavailable, "module retired after panic"),
        }
    }
}

impl Instance {
    /// Every entry into plugin code goes through here.
    fn enter<R>(&mut self, call: impl FnOnce(&mut dyn Module) -> R) -> Result<R, Stopped> {
        let Self::Open(module) = self else {
            return Err(Stopped::Retired);
        };
        if let Ok(result) = catch_unwind(AssertUnwindSafe(|| call(&mut **module))) {
            return Ok(result);
        }
        self.retire();
        Err(Stopped::Panicked)
    }

    /// Dropping the module also releases whatever it still holds.
    fn retire(&mut self) {
        let suspect = std::mem::replace(self, Self::Retired);
        if catch_unwind(AssertUnwindSafe(|| drop(suspect))).is_err() {
            tracing::error!("a retired module panicked when it was dropped");
        }
    }

    fn notify(&mut self, what: &'static str, call: impl FnOnce(&mut dyn Module)) {
        if let Err(Stopped::Panicked) = self.enter(call) {
            tracing::error!("a module panicked in {what}");
        }
    }
}

/// Holds the module instances opened for a single execution context.
///
/// Module instances are never shared across contexts or packs.
pub(crate) struct ModuleHost {
    scope: ContextScope,
    origin: Origin,
    declared: BTreeSet<String>,
    registry: Arc<Registry>,
    /// Knows the plugins that a worker panic retired for the whole engine.
    budgets: Arc<PluginBudgets>,
    instances: BTreeMap<String, Instance>,
    app_state: AppState,
}

impl ModuleHost {
    pub fn new(
        scope: ContextScope,
        declared: Vec<String>,
        registry: Arc<Registry>,
        budgets: Arc<PluginBudgets>,
    ) -> Self {
        let origin = Origin {
            pack: scope.pack.as_str().into(),
            context: scope.context,
        };
        Self {
            scope,
            origin,
            declared: declared.into_iter().collect(),
            registry,
            budgets,
            instances: BTreeMap::new(),
            app_state: AppState::Active,
        }
    }

    fn is_banned(&self, module: &str) -> bool {
        let plugin = self.registry.module_owner(module);
        plugin.is_some_and(|plugin| self.budgets.is_retired(plugin))
    }

    /// Drops every instance whose plugin was retired since the last entry. Comes before each
    /// callback, so that none of them reaches a banned module.
    fn drop_banned(&mut self) {
        let mut instances = std::mem::take(&mut self.instances);
        for (module, instance) in &mut instances {
            if self.is_banned(module) {
                instance.retire();
            }
        }
        self.instances = instances;
    }

    pub fn scope(&self) -> &ContextScope {
        &self.scope
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// `@acme/marks.fetch`, if there is such an operation.
    pub fn op_name(&self, module: &str, op: OpId) -> Option<String> {
        let spec = self.registry.module(module)?.spec();
        Some(format!("{module}.{}", spec.op(op)?.name))
    }

    /// Checks whether a module is registered and available on this platform.
    pub fn has_module(&self, module: &str) -> bool {
        self.registry.module(module).is_some()
    }

    /// Returns the argument value limits declared by `module`, never narrower than
    /// `ValueLimits::SCRIPT` so tighter per-module ceilings are enforced by `ContextModules::call`
    /// with `FaultCode::Limit`.
    pub fn module_arg_limits(&self, module: &str) -> perigee_types::ValueLimits {
        let base = perigee_types::ValueLimits::SCRIPT;
        let Some(factory) = self.registry.module(module) else {
            return base;
        };
        let declared = factory.spec().limits.arg_value_limits();
        perigee_types::ValueLimits::new(
            base.max_depth.max(declared.max_depth),
            base.max_entries.max(declared.max_entries),
            base.max_bytes.max(declared.max_bytes),
        )
    }

    /// Checks whether this execution context holds `grant`.
    pub fn has_grant(&self, grant: &str) -> bool {
        self.scope.has_grant(grant)
    }

    /// Returns the context's active effective grants.
    pub fn active_grants(&self) -> &BTreeSet<String> {
        &self.scope.grants
    }

    /// Enforces manifest declaration, platform registration and module-level grants at `require`.
    pub fn check_module_access(&self, module_name: &str) -> Result<(), HostError> {
        if !self.declared.contains(module_name) {
            return Err(HostError::new(
                FaultCode::Denied,
                "module is not declared in the pack manifest",
            ));
        }
        let factory = self
            .registry
            .module(module_name)
            .ok_or_else(|| HostError::new(FaultCode::Unavailable, "module is unavailable"))?;
        self.check_grants(&factory.spec().grants)?;
        let retired = matches!(self.instances.get(module_name), Some(Instance::Retired));
        if retired || self.is_banned(module_name) {
            return Err(Stopped::Retired.into_error(Phase::Task));
        }
        Ok(())
    }

    /// Names each missing grant, so that a refusal can be fixed from its message.
    fn check_grants(&self, required: &[String]) -> Result<(), HostError> {
        let missing: Vec<_> = (required.iter())
            .filter(|grant| !self.has_grant(grant))
            .map(|grant| format!("`{grant}`"))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let message = format!("missing grant {}", missing.join(", "));
        Err(HostError::new(FaultCode::Denied, message))
    }

    /// A published operation only ever runs on a live handle of the kind it was published on.
    fn check_receiver(
        &self,
        module: &str,
        receiver: &Receiver,
        args: &Value,
        handles: &HandleTable,
    ) -> Result<(), HostError> {
        let given = match args {
            Value::Record(fields) => fields.get(&receiver.arg),
            _ => None,
        };
        let Some(Value::Handle(handle)) = given else {
            return Err(HostError::new(
                FaultCode::InvalidArgument,
                format!("`{}` must be a handle", receiver.arg),
            ));
        };
        let grants = &self.scope.grants;
        match handles.verify(module, *handle, &receiver.resource, grants) {
            Ok(_) => Ok(()),
            Err(fault) => {
                let (safe, _) = perigee_types::Fault::from_module(fault, Phase::Task);
                Err(HostError::new(safe.code, safe.safe_message()))
            }
        }
    }

    /// Updates the context's session generation and notifies all opened module instances.
    pub fn on_session_change(&mut self, session: SessionGen) {
        self.scope.session = session;
        self.drop_banned();
        for instance in self.instances.values_mut() {
            instance.notify("on_session_change", |module| {
                module.on_session_change(session);
            });
        }
    }

    /// Tells all opened module instances. One that opens later hears it then.
    pub fn on_app_state_change(&mut self, state: AppState) {
        if self.app_state == state {
            return;
        }
        self.app_state = state;
        self.drop_banned();
        for instance in self.instances.values_mut() {
            instance.notify("on_app_state_change", |module| {
                module.on_app_state_change(state);
            });
        }
    }

    /// Updates the context's effective grants and epoch, notifying all opened module instances.
    pub fn on_grants_changed(&mut self, epoch: GrantEpoch, grants: BTreeSet<String>) {
        self.scope.grant_epoch = epoch;
        self.scope.grants = grants;
        self.drop_banned();
        let active = &self.scope.grants;
        for instance in self.instances.values_mut() {
            instance.notify("on_grants_changed", |module| {
                module.on_grants_changed(epoch, active);
            });
        }
    }

    /// Asks the owning module instance to authorize binding `handle` onto `(attachment, node)`.
    pub fn authorize_lease(
        &mut self,
        provider: &str,
        handle: HandleRef,
        attachment: AttachmentId,
        node: NodeId,
        lease: LeaseId,
    ) -> Result<(), HostError> {
        self.drop_banned();
        let instance = self.instances.get_mut(provider).ok_or_else(|| {
            HostError::new(FaultCode::Unavailable, "handle provider is not active")
        })?;
        instance
            .enter(|module| module.authorize_lease(handle, attachment, node, lease))
            .map_err(|stopped| stopped.into_error(Phase::Renderer))?
            .map_err(|fault| HostError::new(fault.code, fault.detail))
    }

    /// Notifies the owning module instance that a native attachment lease has been revoked.
    pub fn revoke_lease(&mut self, provider: &str, handle: HandleRef, lease: LeaseId) {
        self.drop_banned();
        let Some(instance) = self.instances.get_mut(provider) else {
            return;
        };
        instance.notify("revoke_lease", |module| module.revoke_lease(handle, lease));
    }

    /// Releases the underlying resource for a retired handle exactly once.
    pub fn release_handle(&mut self, provider: &str, handle: HandleRef) {
        self.drop_banned();
        let Some(instance) = self.instances.get_mut(provider) else {
            return;
        };
        instance.notify("release_handle", |module| module.release_handle(handle));
    }

    /// Enforces declared imports, grants, arguments & results and checks `Reply` vs `OpMode`.
    #[allow(clippy::too_many_arguments)]
    pub fn call(
        &mut self,
        owner: OwnerId,
        module_name: &str,
        op_id: OpId,
        args: Value,
        timeout_ms: Option<u64>,
        cancel: CancelFlag,
        handles: &mut HandleTable,
    ) -> Result<PreparedCall, HostError> {
        if !self.declared.contains(module_name) {
            return Err(HostError::new(
                FaultCode::Denied,
                "module is not declared in the pack manifest",
            ));
        }
        let factory = self
            .registry
            .module(module_name)
            .ok_or_else(|| HostError::new(FaultCode::Unavailable, "module is unavailable"))?
            .clone();
        let plugin = self
            .registry
            .module_owner(module_name)
            .ok_or_else(|| HostError::new(FaultCode::Unavailable, "module is unavailable"))?
            .to_owned();
        let spec = factory.spec();
        let op_spec = spec.op(op_id).ok_or_else(|| {
            HostError::new(FaultCode::InvalidArgument, "unknown module operation")
        })?;
        let required_grants: Vec<String> =
            spec.required_grants(op_spec).map(str::to_owned).collect();
        self.check_grants(&required_grants)?;
        let limits = spec.limits;

        // Validate arguments before opening or invoking the module (handles allowed in args).
        if let Err(err) = limits.arg_value_limits().check(&args) {
            return Err(value_error_to_host(err, "module arguments"));
        }
        if let Some(receiver) = &op_spec.receiver {
            self.check_receiver(module_name, receiver, &args, handles)?;
        }
        let arg_bytes = weight(&args);
        let effective_timeout = timeout_ms.unwrap_or_else(|| spec.effective_timeout_ms(op_spec));
        let session_scoped = !required_grants.is_empty();
        let grant_epoch = self.scope.grant_epoch;

        self.drop_banned();
        if self.is_banned(module_name) {
            return Err(Stopped::Retired.into_error(phase_for_mode(op_spec.mode)));
        }

        // Lazily open one instance per context.
        if !self.instances.contains_key(module_name) {
            let mut open_scope = self.scope.clone();
            open_scope.limits = limits;
            let opened = catch_unwind(AssertUnwindSafe(|| factory.open(open_scope)));
            let instance = match opened {
                Ok(Ok(instance)) => instance,
                Ok(Err(fault)) => {
                    let (safe, _diag) =
                        perigee_types::Fault::from_module(fault, phase_for_mode(op_spec.mode));
                    return Err(HostError::new(safe.code, safe.safe_message()));
                }
                Err(_) => {
                    self.instances
                        .insert(module_name.to_owned(), Instance::Retired);
                    return Err(Stopped::Panicked.into_error(phase_for_mode(op_spec.mode)));
                }
            };
            let mut instance = Instance::Open(instance);
            if self.app_state != AppState::Active {
                let state = self.app_state;
                instance.notify("on_app_state_change", |module| {
                    module.on_app_state_change(state);
                });
            }
            self.instances.insert(module_name.to_owned(), instance);
        }

        let mut call_scope = self.scope.clone();
        call_scope.limits = limits;
        let active_grants = self.scope.grants.clone();
        let mut registrar = handles.registrar(module_name, owner, &active_grants);
        let mut call_cx = Call {
            owner,
            scope: &call_scope,
            op: op_id,
            timeout_ms: effective_timeout,
            cancel,
            handles: &mut registrar,
        };
        let instance = self.instances.get_mut(module_name).expect("inserted above");
        let reply = instance
            .enter(|module| module.call(&mut call_cx, op_id, args))
            .map_err(|stopped| stopped.into_error(phase_for_mode(op_spec.mode)))?
            .map_err(|fault| {
                let (safe, _diag) =
                    perigee_types::Fault::from_module(fault, phase_for_mode(op_spec.mode));
                HostError::new(safe.code, safe.safe_message())
            })?;

        if !reply.matches_mode(op_spec.mode) {
            return Err(HostError::new(
                FaultCode::Internal,
                "module reply disagrees with declared operation mode",
            ));
        }

        // Validate any synchronous or initial values crossing back to scripts (handles allowed).
        match &reply {
            Reply::Ready(value) => {
                if let Err(err) = limits.result_value_limits().check(value) {
                    return Err(value_error_to_host(err, "module result"));
                }
            }
            Reply::Stream(sub) => {
                if let Some((_, value)) = &sub.initial
                    && let Err(err) = limits.result_value_limits().check(value)
                {
                    return Err(value_error_to_host(err, "stream initial snapshot"));
                }
            }
            Reply::Pending(_) => {}
        }

        Ok(PreparedCall {
            reply,
            plugin,
            limits,
            arg_bytes,
            timeout_ms: effective_timeout,
            session_scoped,
            grant_epoch,
            required_grants,
        })
    }
}

pub(crate) fn value_error_to_host(err: ValueError, what: &'static str) -> HostError {
    match err {
        ValueError::NotFinite | ValueError::HandleNotAllowed => {
            HostError::new(FaultCode::InvalidArgument, format!("{what}: {err}"))
        }
        ValueError::TooDeep | ValueError::TooManyEntries | ValueError::TooLarge => {
            HostError::new(FaultCode::Limit, format!("{what}: {err}"))
        }
    }
}

const fn phase_for_mode(mode: OpMode) -> Phase {
    match mode {
        OpMode::Sync | OpMode::Async => Phase::Task,
        OpMode::Stream(_) => Phase::Subscription,
    }
}
