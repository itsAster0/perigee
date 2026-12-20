//! Unit tests for named grant sets and deny-by-default host grant policies.

#![forbid(unsafe_code)]

use perigee_sdk::{GrantPolicy, GrantSet};

#[test]
fn grant_set_validates_and_intersects() {
    let mut set = GrantSet::new();
    assert!(set.is_empty());
    assert!(set.insert("camera.use"));
    assert!(!set.insert("camera.use"));
    assert!(!set.insert(""));
    assert!(!set.insert("has space"));
    assert!(!set.insert("non\tascii"));
    assert!(!set.insert("a".repeat(129)));
    assert_eq!(set.len(), 1);
    assert!(set.contains("camera.use"));

    assert!(set.try_insert("").is_err());
    assert!(set.try_insert("bad grant").is_err());
    assert_eq!(set.try_insert("location.read"), Ok(true));

    let other = GrantSet::from_iter(["location.read", "contacts.read", "bad grant"]);
    assert_eq!(
        other.iter().collect::<Vec<_>>(),
        vec!["contacts.read", "location.read"]
    );

    let both = set.intersect(&other);
    assert_eq!(both.iter().collect::<Vec<_>>(), vec!["location.read"]);
    assert!(set.remove("camera.use"));
    assert!(!set.contains("camera.use"));
}

#[test]
fn grant_policy_denies_by_default_and_computes_three_way_intersection() {
    let empty = GrantPolicy::deny_all();
    let user = GrantSet::from_iter(["camera.use", "location.read", "storage.write"]);
    let manifest = vec!["camera.use".to_owned(), "location.read".to_owned()];

    // Unlisted pack gets nothing even if manifest and user both grant it.
    assert!(empty.allowed_for("cards").is_empty());
    assert!(empty.effective("cards", &manifest, &user).is_empty());

    let mut policy = GrantPolicy::deny_all()
        .allow("cards", ["camera.use", "storage.write"])
        .allow_grant("other", "location.read");

    // Effective grants = manifest ∩ policy(pack) ∩ user_grants.
    // manifest has {camera.use, location.read}
    // policy(cards) has {camera.use, storage.write}
    // user has {camera.use, location.read, storage.write}
    // intersection is strictly {camera.use}.
    let effective = policy.effective("cards", &manifest, &user);
    assert_eq!(effective.iter().collect::<Vec<_>>(), vec!["camera.use"]);

    // Revoking from user shrinks the effective set.
    let mut reduced_user = user.clone();
    reduced_user.remove("camera.use");
    assert!(
        policy
            .effective("cards", &manifest, &reduced_user)
            .is_empty()
    );

    // Revoking from policy shrinks the effective set.
    assert!(policy.revoke_grant("cards", "camera.use"));
    assert!(policy.effective("cards", &manifest, &user).is_empty());
    assert_eq!(
        policy.allowed_for("other").iter().collect::<Vec<_>>(),
        vec!["location.read"]
    );
    assert!(policy.revoke_pack("other"));
    assert!(policy.allowed_for("other").is_empty());
}
