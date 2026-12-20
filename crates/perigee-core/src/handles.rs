//! Per-context opaque handle table, owner-scoped lifetime tracking and native attachment leases.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use perigee_sdk::HandleRegistrar;
use perigee_types::error::FaultCode;
use perigee_types::{
    AttachmentId, HandleRef, LeaseId, ModuleFault, NodeId, OwnerId, PropId, handle_kind_hash,
};
use perigee_vm::HostError;

/// Resource accounting snapshot for opaque controller handles and native attachment leases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandleStats {
    pub live: usize,
    pub peak: usize,
    pub refusals: usize,
    pub active_leases: usize,
}

/// Engine-wide handle accounting and globally unique generation counter.
pub(crate) struct HandleHub {
    next_generation: AtomicU64,
    live: AtomicUsize,
    peak: AtomicUsize,
    refusals: AtomicUsize,
    active_leases: AtomicUsize,
}

impl Default for HandleHub {
    fn default() -> Self {
        Self {
            next_generation: AtomicU64::new(1),
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            refusals: AtomicUsize::new(0),
            active_leases: AtomicUsize::new(0),
        }
    }
}

impl HandleHub {
    pub fn next_generation(&self) -> Result<u64, ModuleFault> {
        self.next_generation
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                current.checked_add(1)
            })
            .map_err(|_| ModuleFault::limit("handle generations exhausted"))
    }

    fn record_live_inc(&self) {
        let now = self.live.fetch_add(1, Ordering::AcqRel) + 1;
        self.peak.fetch_max(now, Ordering::Relaxed);
    }

    fn record_live_dec(&self, count: usize) {
        if count > 0 {
            self.live.fetch_sub(count, Ordering::AcqRel);
        }
    }

    fn record_refusal(&self) {
        self.refusals.fetch_add(1, Ordering::Relaxed);
    }

    fn record_lease_inc(&self) {
        self.active_leases.fetch_add(1, Ordering::AcqRel);
    }

    fn record_lease_dec(&self, count: usize) {
        if count > 0 {
            self.active_leases.fetch_sub(count, Ordering::AcqRel);
        }
    }

    pub fn stats(&self) -> HandleStats {
        HandleStats {
            live: self.live.load(Ordering::Acquire),
            peak: self.peak.load(Ordering::Relaxed),
            refusals: self.refusals.load(Ordering::Relaxed),
            active_leases: self.active_leases.load(Ordering::Acquire),
        }
    }
}

/// One active native attachment lease authorizing a renderer node prop to reference a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActiveLease {
    pub attachment: AttachmentId,
    pub node: NodeId,
    pub prop: PropId,
}

/// Retired handle record returned so the caller can revoke leases, reset props and release once.
#[derive(Debug)]
pub(crate) struct ClosedHandle {
    pub handle: HandleRef,
    pub provider: String,
    pub leases: Vec<(LeaseId, ActiveLease)>,
    pub bound_nodes: Vec<(NodeId, PropId)>,
}

struct HandleEntry {
    handle: HandleRef,
    provider: String,
    resource: String,
    owner: OwnerId,
    required_grants: BTreeSet<String>,
    leases: BTreeMap<LeaseId, ActiveLease>,
    bound_nodes: BTreeSet<(NodeId, PropId)>,
}

/// Bounded per-context handle table. Never shared across execution contexts.
pub(crate) struct HandleTable {
    limit: usize,
    next_slot: u32,
    free_slots: Vec<u32>,
    next_lease: u64,
    entries: BTreeMap<u32, HandleEntry>,
    node_bindings: BTreeMap<(NodeId, PropId), HandleRef>,
    pending_closed: Vec<ClosedHandle>,
    stats: HandleStats,
    hub: Arc<HandleHub>,
}

impl HandleTable {
    pub fn new(limit: usize, hub: Arc<HandleHub>) -> Self {
        Self {
            limit,
            next_slot: 1,
            free_slots: Vec::new(),
            next_lease: 1,
            entries: BTreeMap::new(),
            node_bindings: BTreeMap::new(),
            pending_closed: Vec::new(),
            stats: HandleStats::default(),
            hub,
        }
    }

    pub fn stats(&self) -> HandleStats {
        self.stats
    }

    pub fn has_any(&self) -> bool {
        !self.entries.is_empty() || !self.node_bindings.is_empty()
    }

    /// Allocates the next monotonic attachment lease ID (starting at 1).
    pub fn next_lease_id(&mut self) -> Result<LeaseId, HostError> {
        let id = self.next_lease;
        self.next_lease = id
            .checked_add(1)
            .ok_or_else(|| HostError::new(FaultCode::Limit, "too many handle leases"))?;
        Ok(LeaseId(id))
    }

    /// Returns a scoped [`HandleRegistrar`] bound to one module invocation.
    pub fn registrar<'a>(
        &'a mut self,
        provider: &'a str,
        owner: OwnerId,
        active_grants: &'a BTreeSet<String>,
    ) -> ScopedHandleRegistrar<'a> {
        ScopedHandleRegistrar {
            table: self,
            provider,
            owner,
            active_grants,
        }
    }

    /// Drains any handles closed synchronously during [`Module::call`] via `close_handle`.
    pub fn take_pending_closed(&mut self) -> Vec<ClosedHandle> {
        std::mem::take(&mut self.pending_closed)
    }

    pub fn register(
        &mut self,
        provider: &str,
        owner: OwnerId,
        resource: &str,
        required_grants: &[&str],
        active_grants: &BTreeSet<String>,
    ) -> Result<HandleRef, ModuleFault> {
        if resource.is_empty() {
            self.record_refusal();
            return Err(ModuleFault::invalid_argument(
                "handle resource name must not be empty",
            ));
        }
        if !required_grants
            .iter()
            .all(|grant| active_grants.contains(*grant))
        {
            self.record_refusal();
            return Err(ModuleFault::denied("required grant not active for handle"));
        }
        if self.entries.len() >= self.limit {
            self.record_refusal();
            return Err(ModuleFault::limit("handle limit exceeded"));
        }
        let slot = if let Some(reused) = self.free_slots.pop() {
            reused
        } else {
            let slot = self.next_slot;
            self.next_slot = slot
                .checked_add(1)
                .ok_or_else(|| ModuleFault::limit("handle slots exhausted"))?;
            slot
        };
        let generation = self.hub.next_generation()?;
        let kind_hash = handle_kind_hash(provider, resource);
        let handle = HandleRef {
            slot,
            generation,
            kind_hash,
        };
        let entry = HandleEntry {
            handle,
            provider: provider.to_owned(),
            resource: resource.to_owned(),
            owner,
            required_grants: required_grants.iter().map(|g| (*g).to_owned()).collect(),
            leases: BTreeMap::new(),
            bound_nodes: BTreeSet::new(),
        };
        self.entries.insert(slot, entry);
        self.stats.live += 1;
        self.stats.peak = self.stats.peak.max(self.stats.live);
        self.hub.record_live_inc();
        Ok(handle)
    }

    pub fn verify(
        &self,
        calling_provider: &str,
        href: HandleRef,
        expected_resource: &str,
        active_grants: &BTreeSet<String>,
    ) -> Result<OwnerId, ModuleFault> {
        let Some(entry) = self.entries.get(&href.slot) else {
            return Err(ModuleFault::stale_handle("handle is closed or unknown"));
        };
        if entry.handle.generation != href.generation
            || entry.provider != calling_provider
            || entry.resource != expected_resource
            || entry.handle.kind_hash != href.kind_hash
        {
            return Err(ModuleFault::stale_handle(
                "handle is stale or does not match provider and resource",
            ));
        }
        if !entry
            .required_grants
            .iter()
            .all(|grant| active_grants.contains(grant))
        {
            return Err(ModuleFault::denied("required grant revoked for handle"));
        }
        Ok(entry.owner)
    }

    pub fn close(
        &mut self,
        calling_provider: &str,
        href: HandleRef,
    ) -> Result<ClosedHandle, ModuleFault> {
        let matches = self.entries.get(&href.slot).is_some_and(|entry| {
            entry.handle.generation == href.generation
                && entry.provider == calling_provider
                && entry.handle.kind_hash == href.kind_hash
        });
        if !matches {
            return Err(ModuleFault::stale_handle(
                "handle is closed, unknown, or owned by another provider",
            ));
        }
        Ok(self.remove_slot(href.slot).expect("verified above"))
    }

    /// Verifies `href` for binding onto a UI component prop of kind `Kind::Handle`.
    pub fn lookup_for_binding(
        &self,
        href: HandleRef,
        expected_provider: &str,
        expected_resource: &str,
        active_grants: &BTreeSet<String>,
    ) -> Result<OwnerId, HostError> {
        let Some(entry) = self.entries.get(&href.slot) else {
            return Err(HostError::new(
                FaultCode::StaleHandle,
                "handle is closed or unknown",
            ));
        };
        if entry.handle.generation != href.generation {
            return Err(HostError::new(
                FaultCode::StaleHandle,
                "handle is stale or closed",
            ));
        }
        let expected_hash = handle_kind_hash(expected_provider, expected_resource);
        if entry.provider != expected_provider
            || entry.resource != expected_resource
            || entry.handle.kind_hash != href.kind_hash
            || href.kind_hash != expected_hash
        {
            return Err(HostError::new(
                FaultCode::InvalidProp,
                "handle kind does not match component prop",
            ));
        }
        if !entry
            .required_grants
            .iter()
            .all(|grant| active_grants.contains(grant))
        {
            return Err(HostError::new(
                FaultCode::Denied,
                "required grant for handle is not active",
            ));
        }
        Ok(entry.owner)
    }

    /// Returns `(provider, handle)` if `href` is still live and all its required grants are active.
    pub fn live_handle_for_lease(
        &self,
        href: HandleRef,
        active_grants: &BTreeSet<String>,
    ) -> Option<(String, HandleRef)> {
        let entry = self.entries.get(&href.slot)?;
        if entry.handle != href {
            return None;
        }
        if !entry
            .required_grants
            .iter()
            .all(|grant| active_grants.contains(grant))
        {
            return None;
        }
        Some((entry.provider.clone(), entry.handle))
    }

    /// Returns the handle currently bound logically to `(node, prop)`, if any.
    pub fn bound_handle(&self, node: NodeId, prop: PropId) -> Option<HandleRef> {
        self.node_bindings.get(&(node, prop)).copied()
    }

    /// Records logical binding of `(node, prop)` to live handle `href` (survives detach).
    pub fn bind_node(&mut self, href: HandleRef, node: NodeId, prop: PropId) {
        if let Some(entry) = self
            .entries
            .get_mut(&href.slot)
            .filter(|entry| entry.handle == href)
        {
            entry.bound_nodes.insert((node, prop));
            self.node_bindings.insert((node, prop), href);
        }
    }

    /// Returns an existing active lease ID if `(node, prop)` already holds a lease for `href`
    /// on `attachment`.
    pub fn active_lease_for(
        &self,
        node: NodeId,
        prop: PropId,
        attachment: AttachmentId,
        href: HandleRef,
    ) -> Option<LeaseId> {
        let entry = self.entries.get(&href.slot)?;
        if entry.handle != href {
            return None;
        }
        entry
            .leases
            .iter()
            .find(|(_, lease)| {
                lease.attachment == attachment && lease.node == node && lease.prop == prop
            })
            .map(|(lease_id, _)| *lease_id)
    }

    /// Records a provider-authorized attachment lease for `href` on `(attachment, node, prop)`.
    pub fn record_lease(
        &mut self,
        href: HandleRef,
        lease_id: LeaseId,
        attachment: AttachmentId,
        node: NodeId,
        prop: PropId,
    ) {
        if let Some(entry) = self
            .entries
            .get_mut(&href.slot)
            .filter(|entry| entry.handle == href)
        {
            let inserted = entry
                .leases
                .insert(
                    lease_id,
                    ActiveLease {
                        attachment,
                        node,
                        prop,
                    },
                )
                .is_none();
            if inserted {
                self.stats.active_leases += 1;
                self.hub.record_lease_inc();
            }
            entry.bound_nodes.insert((node, prop));
            self.node_bindings.insert((node, prop), href);
        }
    }

    /// Removes one specific lease (e.g. rolling back an unsent snapshot when wire buffer is full).
    pub fn remove_specific_lease(&mut self, href: HandleRef, lease_id: LeaseId) -> bool {
        let Some(entry) = self
            .entries
            .get_mut(&href.slot)
            .filter(|entry| entry.handle == href)
        else {
            return false;
        };
        if entry.leases.remove(&lease_id).is_some() {
            self.stats.active_leases = self.stats.active_leases.saturating_sub(1);
            self.hub.record_lease_dec(1);
            true
        } else {
            false
        }
    }

    /// Unbinds `(node, prop)` and removes all active leases attached to it, returning
    /// `(provider, handle, lease_id)` for caller revocation.
    pub fn remove_node_prop_leases(
        &mut self,
        node: NodeId,
        prop: PropId,
    ) -> Vec<(String, HandleRef, LeaseId)> {
        let Some(href) = self.node_bindings.remove(&(node, prop)) else {
            return Vec::new();
        };
        let Some(entry) = self
            .entries
            .get_mut(&href.slot)
            .filter(|entry| entry.handle == href)
        else {
            return Vec::new();
        };
        entry.bound_nodes.remove(&(node, prop));
        let doomed: Vec<LeaseId> = entry
            .leases
            .iter()
            .filter(|(_, lease)| lease.node == node && lease.prop == prop)
            .map(|(lease_id, _)| *lease_id)
            .collect();
        let mut revoked = Vec::with_capacity(doomed.len());
        for lease_id in doomed {
            if entry.leases.remove(&lease_id).is_some() {
                revoked.push((entry.provider.clone(), entry.handle, lease_id));
            }
        }
        if !revoked.is_empty() {
            self.stats.active_leases = self.stats.active_leases.saturating_sub(revoked.len());
            self.hub.record_lease_dec(revoked.len());
        }
        revoked
    }

    /// Removes bindings and leases for every node no longer satisfying `keep(node)` (e.g. subtree removal).
    pub fn remove_missing_nodes(
        &mut self,
        keep: impl Fn(NodeId) -> bool,
    ) -> Vec<(String, HandleRef, LeaseId)> {
        let missing: Vec<(NodeId, PropId)> = self
            .node_bindings
            .keys()
            .copied()
            .filter(|(node, _)| !keep(*node))
            .collect();
        let mut revoked = Vec::new();
        for (node, prop) in missing {
            revoked.extend(self.remove_node_prop_leases(node, prop));
        }
        revoked
    }

    /// Revokes all active leases belonging to `attachment` while keeping every handle and its
    /// logical node bindings alive for rotation/reattach.
    pub fn revoke_attachment_leases(
        &mut self,
        attachment: AttachmentId,
    ) -> Vec<(String, HandleRef, LeaseId)> {
        let mut revoked = Vec::new();
        for entry in self.entries.values_mut() {
            let doomed: Vec<LeaseId> = entry
                .leases
                .iter()
                .filter(|(_, lease)| lease.attachment == attachment)
                .map(|(lease_id, _)| *lease_id)
                .collect();
            for lease_id in doomed {
                if entry.leases.remove(&lease_id).is_some() {
                    revoked.push((entry.provider.clone(), entry.handle, lease_id));
                }
            }
        }
        if !revoked.is_empty() {
            self.stats.active_leases = self.stats.active_leases.saturating_sub(revoked.len());
            self.hub.record_lease_dec(revoked.len());
        }
        revoked
    }

    /// Retires all handles owned by any owner in `owners` (including nested child scopes).
    pub fn retire_owners(&mut self, owners: &[OwnerId]) -> Vec<ClosedHandle> {
        let doomed: Vec<u32> = self
            .entries
            .iter()
            .filter(|(_, entry)| owners.contains(&entry.owner))
            .map(|(slot, _)| *slot)
            .collect();
        doomed
            .into_iter()
            .filter_map(|slot| self.remove_slot(slot))
            .collect()
    }

    /// Retires all handles whose `required_grants` are no longer all present in `active_grants`.
    pub fn retire_missing_grants(&mut self, active_grants: &BTreeSet<String>) -> Vec<ClosedHandle> {
        let doomed: Vec<u32> = self
            .entries
            .iter()
            .filter(|(_, entry)| {
                !entry
                    .required_grants
                    .iter()
                    .all(|grant| active_grants.contains(grant))
            })
            .map(|(slot, _)| *slot)
            .collect();
        doomed
            .into_iter()
            .filter_map(|slot| self.remove_slot(slot))
            .collect()
    }

    /// Retires every live handle in this context (teardown / session retirement).
    pub fn retire_all(&mut self) -> Vec<ClosedHandle> {
        let slots: Vec<u32> = self.entries.keys().copied().collect();
        let mut closed = std::mem::take(&mut self.pending_closed);
        for slot in slots {
            if let Some(item) = self.remove_slot(slot) {
                closed.push(item);
            }
        }
        self.node_bindings.clear();
        closed
    }

    fn record_refusal(&mut self) {
        self.stats.refusals += 1;
        self.hub.record_refusal();
    }

    fn remove_slot(&mut self, slot: u32) -> Option<ClosedHandle> {
        let entry = self.entries.remove(&slot)?;
        self.free_slots.push(slot);
        let lease_count = entry.leases.len();
        self.stats.live = self.stats.live.saturating_sub(1);
        self.stats.active_leases = self.stats.active_leases.saturating_sub(lease_count);
        self.hub.record_live_dec(1);
        self.hub.record_lease_dec(lease_count);
        for &(node, prop) in &entry.bound_nodes {
            if self.node_bindings.get(&(node, prop)) == Some(&entry.handle) {
                self.node_bindings.remove(&(node, prop));
            }
        }
        Some(ClosedHandle {
            handle: entry.handle,
            provider: entry.provider,
            leases: entry.leases.into_iter().collect(),
            bound_nodes: entry.bound_nodes.into_iter().collect(),
        })
    }
}

impl Drop for HandleTable {
    fn drop(&mut self) {
        self.hub.record_live_dec(self.stats.live);
        self.hub.record_lease_dec(self.stats.active_leases);
        self.stats.live = 0;
        self.stats.active_leases = 0;
    }
}

/// Scoped [`HandleRegistrar`] passed into [`perigee_sdk::Module::call`].
pub(crate) struct ScopedHandleRegistrar<'a> {
    table: &'a mut HandleTable,
    provider: &'a str,
    owner: OwnerId,
    active_grants: &'a BTreeSet<String>,
}

impl HandleRegistrar for ScopedHandleRegistrar<'_> {
    fn register(
        &mut self,
        resource: &str,
        required_grants: &[&str],
    ) -> Result<HandleRef, ModuleFault> {
        self.table.register(
            self.provider,
            self.owner,
            resource,
            required_grants,
            self.active_grants,
        )
    }

    fn verify(&self, handle: HandleRef, expected_resource: &str) -> Result<OwnerId, ModuleFault> {
        self.table
            .verify(self.provider, handle, expected_resource, self.active_grants)
    }

    fn verify_foreign(
        &self,
        handle: HandleRef,
        expected_provider: &str,
        expected_resource: &str,
    ) -> Result<OwnerId, ModuleFault> {
        self.table.verify(
            expected_provider,
            handle,
            expected_resource,
            self.active_grants,
        )
    }

    fn close(&mut self, handle: HandleRef) -> Result<(), ModuleFault> {
        let closed = self.table.close(self.provider, handle)?;
        self.table.pending_closed.push(closed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grants(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn register_enforces_grants_limit_and_provider_isolation() {
        let hub = Arc::new(HandleHub::default());
        let mut table = HandleTable::new(2, hub.clone());
        let active = grants(&["camera"]);

        // Missing grant is denied and counted as a refusal.
        let err = table
            .register("@acme/cam", OwnerId(0), "session", &["mic"], &active)
            .expect_err("denied");
        assert_eq!(err.code, FaultCode::Denied);
        assert_eq!(table.stats().refusals, 1);

        let h1 = table
            .register("@acme/cam", OwnerId(1), "session", &["camera"], &active)
            .expect("h1");
        let h2 = table
            .register("@acme/cam", OwnerId(2), "session", &[], &active)
            .expect("h2");
        assert_eq!(table.stats().live, 2);
        assert_eq!(table.stats().peak, 2);

        // Hitting handles_per_context limit returns Limit.
        let err = table
            .register("@acme/cam", OwnerId(2), "session", &[], &active)
            .expect_err("limit");
        assert_eq!(err.code, FaultCode::Limit);
        assert_eq!(table.stats().refusals, 2);

        // Wrong provider cannot verify or close h1.
        assert_eq!(
            table
                .verify("@other/mod", h1, "session", &active)
                .expect_err("wrong provider")
                .code,
            FaultCode::StaleHandle
        );
        assert_eq!(
            table
                .close("@other/mod", h1)
                .expect_err("wrong provider")
                .code,
            FaultCode::StaleHandle
        );

        // Correct provider verifies cleanly; revoked grant yields Denied.
        assert_eq!(
            table.verify("@acme/cam", h1, "session", &active),
            Ok(OwnerId(1))
        );
        assert_eq!(
            table
                .verify("@acme/cam", h1, "session", &BTreeSet::new())
                .expect_err("revoked")
                .code,
            FaultCode::Denied
        );

        // Closing reuses slot with a strictly newer generation so old handle remains stale.
        let closed = table.close("@acme/cam", h1).expect("close h1");
        assert_eq!(closed.handle, h1);
        let h3 = table
            .register("@acme/cam", OwnerId(1), "session", &[], &active)
            .expect("h3");
        assert_eq!(h3.slot, h1.slot);
        assert!(h3.generation > h1.generation);
        assert_eq!(
            table
                .verify("@acme/cam", h1, "session", &active)
                .expect_err("old gen")
                .code,
            FaultCode::StaleHandle
        );

        let retired = table.retire_all();
        assert_eq!(retired.len(), 2);
        assert!(retired.iter().any(|c| c.handle == h2));
        assert!(retired.iter().any(|c| c.handle == h3));
        assert_eq!(hub.stats().live, 0);
        assert_eq!(hub.stats().peak, 2);
    }

    #[test]
    fn leases_detach_without_releasing_handle_and_retire_on_grant_revocation() {
        let hub = Arc::new(HandleHub::default());
        let mut table = HandleTable::new(8, hub.clone());
        let active = grants(&["camera"]);
        let href = table
            .register("@acme/cam", OwnerId(1), "preview", &["camera"], &active)
            .expect("handle");
        let lease1 = table.next_lease_id().expect("lease1");
        assert_eq!(lease1, LeaseId(1));
        table.record_lease(href, lease1, AttachmentId(10), NodeId(5), PropId(2));
        assert_eq!(table.stats().active_leases, 1);
        assert_eq!(hub.stats().active_leases, 1);

        // Detach revokes lease but keeps handle and logical node binding alive.
        let revoked = table.revoke_attachment_leases(AttachmentId(10));
        assert_eq!(revoked, vec![("@acme/cam".to_owned(), href, lease1)]);
        assert_eq!(table.stats().active_leases, 0);
        assert_eq!(table.stats().live, 1);
        assert_eq!(table.bound_handle(NodeId(5), PropId(2)), Some(href));

        // Reattach issues lease 2 on attachment 11.
        let lease2 = table.next_lease_id().expect("lease2");
        assert_eq!(lease2, LeaseId(2));
        table.record_lease(href, lease2, AttachmentId(11), NodeId(5), PropId(2));
        assert_eq!(table.stats().active_leases, 1);

        // Revoking grant retires handle, returns lease2 and bound node.
        let retired = table.retire_missing_grants(&BTreeSet::new());
        assert_eq!(retired.len(), 1);
        assert_eq!(retired[0].leases.len(), 1);
        assert_eq!(retired[0].leases[0].0, lease2);
        assert_eq!(retired[0].bound_nodes, vec![(NodeId(5), PropId(2))]);
        assert_eq!(table.stats().live, 0);
        assert_eq!(table.stats().active_leases, 0);
        assert_eq!(hub.stats().live, 0);
        assert_eq!(hub.stats().active_leases, 0);
    }
}
