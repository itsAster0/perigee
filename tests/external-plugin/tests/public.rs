use example_chip::{Chips, components};
use perigee_sdk::Plugin;

#[test]
fn public_chip_contract() {
    assert_eq!(Chips.id(), "@example/chips");
    assert_eq!(components::chip::NAME, "@example/chip");
    assert_eq!(components::components().len(), 1);
    assert!(components::SCRIPT.contains("on_press"));
}

#[test]
fn rejects_incompatible_renderers_before_bundle_loading() {
    use perigee_sdk::{RegistryBuilder, RegistryError, Renderer};
    use perigee_types::schema::{Platform, ProviderSpec};
    use std::sync::Arc;

    let register = |controls| {
        RegistryBuilder::new(Platform::Android)
            .plugin(Arc::new(Chips))
            .renderer(Renderer {
                controls,
                design: None,
                overrides: Default::default(),
            })
            .build()
            .err()
            .expect("no bundle provider in this fixture")
    };
    let spec = components::chip::spec();
    let good = ProviderSpec {
        id: "@example/material-chip".into(),
        design: "@perigee/material".into(),
        component: spec.name,
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors,
        variants: vec![],
    };
    assert!(matches!(register(vec![]), RegistryError::MissingControl(_)));
    assert!(matches!(
        register(vec![good.clone(), good.clone()]),
        RegistryError::DuplicateControl(_)
    ));
    let mut bad = good.clone();
    bad.fingerprint ^= 1;
    assert!(matches!(
        register(vec![bad]),
        RegistryError::IncompatibleControl { .. }
    ));
    assert!(matches!(
        register(vec![good]),
        RegistryError::NoBundleProvider { .. }
    ));
}
