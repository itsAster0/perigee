//! Per-context module host, strict import enforcement, argument/result validation and owner
//! hierarchy tracking.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use perigee_sdk::{Call, CancelFlag, ContextScope, Module, Registry, Reply};
use perigee_types::error::{FaultCode, Phase, safe_panic_message};
use perigee_types::{
    AttachmentId, GrantEpoch, HandleRef, LeaseId, ModuleLimits, NodeId, OpId, OpMode, OwnerId,
    SessionGen, Value, ValueError,
};
use perigee_vm::HostError;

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

/// Holds the module instances opened for a single execution context.
///
/// Module instances are never shared across contexts or packs.
pub(crate) struct ModuleHost {
    scope: ContextScope,
    declared: BTreeSet<String>,
    registry: Arc<Registry>,
    instances: BTreeMap<String, Box<dyn Module>>,
}

impl ModuleHost {
    pub fn new(scope: ContextScope, declared: Vec<String>, registry: Arc<Registry>) -> Self {
        Self {
            scope,
            declared: declared.into_iter().collect(),
            registry,
            instances: BTreeMap::new(),
        }
    }

    pub fn scope(&self) -> &ContextScope {
        &self.scope
    }

    /// Checks whether a module is registered and available on this platform.
    pub fn has_module(&self, module: &str) -> bool {
        self.registry.module(module).is_some()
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
        if !self.scope.has_all_grants(&factory.spec().grants) {
            return Err(HostError::new(FaultCode::Denied, "module grant denied"));
        }
        Ok(())
    }

    /// Updates the context's session generation and notifies all opened module instances.
    pub fn on_session_change(&mut self, session: SessionGen) {
        self.scope.session = session;
        for instance in self.instances.values_mut() {
            let notify = AssertUnwindSafe(|| instance.on_session_change(session));
            if catch_unwind(notify).is_err() {
                tracing::error!("a module panicked in on_session_change");
            }
        }
    }

    /// Updates the context's effective grants and epoch, notifying all opened module instances.
    pub fn on_grants_changed(&mut self, epoch: GrantEpoch, grants: BTreeSet<String>) {
        self.scope.grant_epoch = epoch;
        self.scope.grants = grants;
        let active = &self.scope.grants;
        for instance in self.instances.values_mut() {
            let notify = AssertUnwindSafe(|| instance.on_grants_changed(epoch, active));
            if catch_unwind(notify).is_err() {
                tracing::error!("a module panicked in on_grants_changed");
            }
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
        let instance = self.instances.get_mut(provider).ok_or_else(|| {
            HostError::new(FaultCode::Unavailable, "handle provider is not active")
        })?;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            instance.authorize_lease(handle, attachment, node, lease)
        }));
        match outcome {
            Ok(Ok(())) => Ok(()),
            Ok(Err(fault)) => Err(HostError::new(fault.code, fault.detail)),
            Err(_) => Err(HostError::new(
                FaultCode::Internal,
                safe_panic_message(Phase::Renderer),
            )),
        }
    }

    /// Notifies the owning module instance that a native attachment lease has been revoked.
    pub fn revoke_lease(&mut self, provider: &str, handle: HandleRef, lease: LeaseId) {
        let Some(instance) = self.instances.get_mut(provider) else {
            return;
        };
        let call = AssertUnwindSafe(|| instance.revoke_lease(handle, lease));
        if catch_unwind(call).is_err() {
            tracing::error!("a module panicked in revoke_lease");
        }
    }

    /// Releases the underlying resource for a retired handle exactly once.
    pub fn release_handle(&mut self, provider: &str, handle: HandleRef) {
        let Some(instance) = self.instances.get_mut(provider) else {
            return;
        };
        let call = AssertUnwindSafe(|| instance.release_handle(handle));
        if catch_unwind(call).is_err() {
            tracing::error!("a module panicked in release_handle");
        }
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
        if !self.scope.has_all_grants(&required_grants) {
            return Err(HostError::new(
                FaultCode::Denied,
                "required grant not active",
            ));
        }
        let limits = spec.limits;

        // Validate arguments before opening or invoking the module (handles allowed in args).
        if let Err(err) = limits.arg_value_limits().check(&args) {
            return Err(value_error_to_host(err, "module arguments"));
        }
        let arg_bytes = weight(&args);
        let effective_timeout = timeout_ms.unwrap_or_else(|| spec.effective_timeout_ms(op_spec));
        let session_scoped = !required_grants.is_empty();
        let grant_epoch = self.scope.grant_epoch;

        // Lazily open one instance per context.
        if !self.instances.contains_key(module_name) {
            let mut open_scope = self.scope.clone();
            open_scope.limits = limits;
            let opened = catch_unwind(AssertUnwindSafe(|| factory.open(open_scope)));
            let instance = match opened {
                Ok(Ok(instance)) => instance,
                Ok(Err(fault)) => return Err(HostError::new(fault.code, fault.detail)),
                Err(_) => {
                    return Err(HostError::new(
                        FaultCode::Internal,
                        safe_panic_message(phase_for_mode(op_spec.mode)),
                    ));
                }
            };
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
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            instance.call(&mut call_cx, op_id, args)
        }));
        let reply = match outcome {
            Ok(Ok(reply)) => reply,
            Ok(Err(fault)) => return Err(HostError::new(fault.code, fault.detail)),
            Err(_) => {
                return Err(HostError::new(
                    FaultCode::Internal,
                    safe_panic_message(phase_for_mode(op_spec.mode)),
                ));
            }
        };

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
