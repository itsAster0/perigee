use example_chip::{Chips, PlayerPlugin, components};
use perigee_sdk::Plugin;

#[test]
fn public_chip_contract() {
    assert_eq!(Chips.id(), "@example/chips");
    assert_eq!(PlayerPlugin::default().id(), "@example/player");
    assert_eq!(components::chip::NAME, "@example/chip");
    assert_eq!(components::island_box::NAME, "@example/island-box");
    assert_eq!(components::player_view::NAME, "@example/player-view");
    assert_eq!(components::components().len(), 3);
    assert!(components::SCRIPT.contains("on_press"));
    assert!(components::SCRIPT.contains("IslandBox"));
    assert!(components::SCRIPT.contains("PlayerView"));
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
            .expect_err("no bundle provider in this fixture")
    };
    let chip_spec = components::chip::spec();
    let good_chip = ProviderSpec {
        id: "@example/material-chip".into(),
        design: "@perigee/material".into(),
        component: chip_spec.name,
        fingerprint: chip_spec.fingerprint,
        behaviors: chip_spec.behaviors,
        variants: vec![],
    };
    let island_spec = components::island_box::spec();
    let good_island = ProviderSpec {
        id: "@example/material-island-box".into(),
        design: "@perigee/material".into(),
        component: island_spec.name,
        fingerprint: island_spec.fingerprint,
        behaviors: island_spec.behaviors,
        variants: vec![],
    };
    assert!(matches!(register(vec![]), RegistryError::MissingControl(_)));
    assert!(matches!(
        register(vec![
            good_chip.clone(),
            good_chip.clone(),
            good_island.clone()
        ]),
        RegistryError::DuplicateControl(_)
    ));
    let mut bad = good_chip.clone();
    bad.fingerprint ^= 1;
    assert!(matches!(
        register(vec![bad, good_island.clone()]),
        RegistryError::IncompatibleControl { .. }
    ));
    assert!(matches!(
        register(vec![good_chip, good_island]),
        RegistryError::NoBundleProvider { .. }
    ));
}
