//! Named grant sets and host-side grant policies.
//!
//! Access is deny-by-default: effective grants for a pack are the 3-way intersection of the
//! pack's manifest declarations, the host's per-pack policy, and the user's active grants.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use perigee_types::pack::is_valid_grant_name;

/// Returned when a grant name fails validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidGrant {
    pub why: &'static str,
}

impl fmt::Display for InvalidGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.why)
    }
}

impl std::error::Error for InvalidGrant {}

/// Validated set of named grants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantSet {
    grants: BTreeSet<String>,
}

impl GrantSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts `grant` if it is a valid grant name. Returns `false` if invalid or already present.
    pub fn insert(&mut self, grant: impl Into<String>) -> bool {
        let grant = grant.into();
        if !is_valid_grant_name(&grant) {
            return false;
        }
        self.grants.insert(grant)
    }

    /// Validates and inserts `grant`, returning an error when the name is invalid.
    pub fn try_insert(&mut self, grant: impl Into<String>) -> Result<bool, InvalidGrant> {
        let grant = grant.into();
        if grant.is_empty() {
            return Err(InvalidGrant {
                why: "grant name is empty",
            });
        }
        if !is_valid_grant_name(&grant) {
            return Err(InvalidGrant {
                why: "grant name must be printable ASCII without whitespace and at most 128 bytes",
            });
        }
        Ok(self.grants.insert(grant))
    }

    /// Builds a [`GrantSet`] from an iterator, failing on the first invalid grant name.
    pub fn try_from_iter<I, S>(iter: I) -> Result<Self, InvalidGrant>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut set = Self::new();
        for grant in iter {
            set.try_insert(grant)?;
        }
        Ok(set)
    }

    pub fn remove(&mut self, grant: &str) -> bool {
        self.grants.remove(grant)
    }

    pub fn contains(&self, grant: &str) -> bool {
        self.grants.contains(grant)
    }

    pub fn is_empty(&self) -> bool {
        self.grants.is_empty()
    }

    pub fn len(&self) -> usize {
        self.grants.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.grants.iter().map(String::as_str)
    }

    /// Returns a new [`GrantSet`] containing only grants present in both sets.
    pub fn intersect(&self, other: &Self) -> Self {
        Self {
            grants: self.grants.intersection(&other.grants).cloned().collect(),
        }
    }

    pub fn as_set(&self) -> &BTreeSet<String> {
        &self.grants
    }

    pub fn into_set(self) -> BTreeSet<String> {
        self.grants
    }
}

impl<S: Into<String>> FromIterator<S> for GrantSet {
    fn from_iter<T: IntoIterator<Item = S>>(iter: T) -> Self {
        let mut set = Self::new();
        for grant in iter {
            set.insert(grant);
        }
        set
    }
}

/// Host-side policy mapping each pack ID to the grants the host allows it to hold.
///
/// Packs not present in the policy are denied all grants by default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantPolicy {
    allowed: BTreeMap<String, GrantSet>,
}

impl GrantPolicy {
    /// Creates a policy that denies all grants to every pack.
    pub fn deny_all() -> Self {
        Self::default()
    }

    /// Allows `grants` for `pack_id`, merging with any grants already allowed for that pack.
    pub fn allow<I, S>(mut self, pack_id: impl Into<String>, grants: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let entry = self.allowed.entry(pack_id.into()).or_default();
        for grant in grants {
            entry.insert(grant);
        }
        self
    }

    /// Allows a single `grant` for `pack_id`.
    pub fn allow_grant(mut self, pack_id: impl Into<String>, grant: impl Into<String>) -> Self {
        self.allowed
            .entry(pack_id.into())
            .or_default()
            .insert(grant);
        self
    }

    /// Revokes a single `grant` from `pack_id` in this policy.
    pub fn revoke_grant(&mut self, pack_id: &str, grant: &str) -> bool {
        let Some(set) = self.allowed.get_mut(pack_id) else {
            return false;
        };
        let removed = set.remove(grant);
        if set.is_empty() {
            self.allowed.remove(pack_id);
        }
        removed
    }

    /// Revokes all policy grants for `pack_id`.
    pub fn revoke_pack(&mut self, pack_id: &str) -> bool {
        self.allowed.remove(pack_id).is_some()
    }

    /// Returns the grants allowed by host policy for `pack_id` (empty when unlisted).
    pub fn allowed_for(&self, pack_id: &str) -> GrantSet {
        self.allowed.get(pack_id).cloned().unwrap_or_default()
    }

    /// Computes effective grants as the 3-way intersection:
    /// `manifest_grants ∩ policy(pack_id) ∩ user_grants`.
    pub fn effective(
        &self,
        pack_id: &str,
        manifest_grants: &[String],
        user_grants: &GrantSet,
    ) -> GrantSet {
        let Some(policy_grants) = self.allowed.get(pack_id) else {
            return GrantSet::new();
        };
        let manifest_set: GrantSet = manifest_grants.iter().cloned().collect();
        manifest_set.intersect(policy_grants).intersect(user_grants)
    }
}
