//! Registration finds every conflict, and only explicit choices decide anything.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use perigee_sdk::*;
use perigee_types::pack::Candidate;
use perigee_types::schema::*;
use perigee_types::{PropId, VersionRange};

fn component(name: &'static str, platforms: &[Platform]) -> ComponentSpec {
    ComponentSpec {
        name: name.into(),
        version: Version::new(1, 0),
        fingerprint: 5,
        groups: vec![],
        props: vec![PropSpec::new(
            1,
            "look",
            Kind::Choice(vec!["plain".into(), "glass".into()]),
        )],
        events: vec![],
        children: ChildRule::None,
        measure: Measure::Container,
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: platforms.to_vec(),
        behaviors: vec!["press".into()],
        variants: Some(Variants {
            prop: PropId(1),
            fallbacks: vec![("glass".into(), "plain".into())],
        }),
        grants: vec![],
    }
}

struct Source(&'static str, Result<u8, ProviderError>);

impl BundleProvider for Source {
    fn id(&self) -> &str {
        self.0
    }

    fn resolve(&self, _request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        self.1.clone().map(|byte| Candidate {
            manifest: vec![byte],
            packs: vec![],
        })
    }
}

/// Asks the first, and the second only if the first has nothing.
struct Fallback(Source, Source);

impl BundleProvider for Fallback {
    fn id(&self) -> &str {
        "@acme/fallback"
    }

    fn resolve(&self, request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        match self.0.resolve(request) {
            Err(ProviderError::Unavailable(_)) => self.1.resolve(request),
            found => found,
        }
    }
}

struct Test {
    id: &'static str,
    api: VersionRange,
    components: Vec<ComponentSpec>,
    bundles: Vec<Arc<dyn BundleProvider>>,
    error: Option<&'static str>,
}

impl Plugin for Test {
    fn id(&self) -> &str {
        self.id
    }

    fn api(&self) -> VersionRange {
        self.api
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        for spec in &self.components {
            registrar.component(spec.clone());
        }
        if !self.components.is_empty() {
            registrar.script(self.id);
        }
        for provider in &self.bundles {
            registrar.bundle_provider(provider.clone());
        }
        match self.error {
            Some(error) => Err(PluginError(error.to_owned())),
            None => Ok(()),
        }
    }
}

const BOTH: &[Platform] = &[Platform::Android, Platform::Ios];

fn plugin(id: &'static str) -> Test {
    Test {
        id,
        api: VersionRange::compatible(SDK_VERSION),
        components: vec![],
        bundles: vec![],
        error: None,
    }
}

fn with_source(id: &'static str, source: &'static str, byte: u8) -> Test {
    Test {
        bundles: vec![Arc::new(Source(source, Ok(byte)))],
        ..plugin(id)
    }
}

fn card() -> Test {
    Test {
        components: vec![component("@acme/card", BOTH)],
        ..with_source("@acme/cards", "@acme/local", 1)
    }
}

fn builder(plugins: Vec<Test>) -> RegistryBuilder {
    let builder = RegistryBuilder::new(Platform::Android).bundles_from("@acme/local");
    let add = |builder: RegistryBuilder, plugin| builder.plugin(Arc::new(plugin));
    plugins.into_iter().fold(builder, add)
}

fn control(id: &'static str, design: &'static str) -> ProviderSpec {
    ProviderSpec {
        id: id.into(),
        design: design.into(),
        component: "@acme/card".into(),
        fingerprint: 5,
        behaviors: vec!["press".into()],
        variants: vec!["plain".into()],
    }
}

fn select(renderer: Renderer) -> Result<String, String> {
    let registry = builder(vec![card()]).renderer(renderer).build();
    registry
        .map(|registry| {
            let control = registry.control("@acme/card").expect("a selected control");
            control.id.to_string()
        })
        .map_err(|error| error.to_string())
}

fn both(design: Option<&'static str>) -> Renderer {
    Renderer {
        controls: vec![
            control("@acme/flat-card", "@acme/flat"),
            control("@acme/round-card", "@acme/round"),
        ],
        design: design.map(Name::from),
        overrides: BTreeMap::new(),
    }
}

#[test]
fn duplicates_name_both_plugins() {
    let twice = builder(vec![card(), card()])
        .build()
        .expect_err("one plugin twice");
    assert_eq!(
        twice,
        RegistryError::DuplicatePlugin("@acme/cards".to_owned())
    );

    let other = Test {
        components: vec![component("@acme/card", BOTH)],
        ..plugin("@acme/other")
    };
    let error = builder(vec![card(), other])
        .build()
        .expect_err("one component twice");
    assert_eq!(
        error.to_string(),
        "@acme/cards and @acme/other both define @acme/card"
    );

    let other = with_source("@acme/other", "@acme/local", 2);
    let error = builder(vec![card(), other])
        .build()
        .expect_err("one provider twice");
    assert_eq!(
        error.to_string(),
        "@acme/cards and @acme/other both provide @acme/local"
    );
}

#[test]
fn unsupported_sdk_ranges_are_refused() {
    let next = Version::new(SDK_VERSION.major, SDK_VERSION.minor + 1);
    let future = Test {
        api: VersionRange::new(next, Version::new(9, 0)).expect("a range"),
        // It would fail to register too, but it never gets that far.
        error: Some("ran"),
        ..plugin("@acme/future")
    };
    let error = builder(vec![card(), future])
        .build()
        .expect_err("a newer SDK");
    assert_eq!(
        error.to_string(),
        "@acme/future works with SDK 0.2..9.0, but this is 0.1"
    );
}

#[test]
fn a_plugin_that_fails_is_named() {
    let broken = Test {
        error: Some("no license key"),
        ..plugin("@acme/broken")
    };
    let error = builder(vec![broken]).build().expect_err("a failure");
    assert_eq!(error.to_string(), "@acme/broken: no license key");
}

fn resolve(registry: &Registry) -> Result<u8, ProviderError> {
    let installed = registry.installed(Version::new(1, 0));
    let request = BundleRequest {
        installed: &installed,
        targeting: &BTreeMap::new(),
        current: None,
    };
    let candidate = registry.bundles().resolve(&request)?;
    Ok(candidate.manifest[0])
}

#[test]
fn bundle_providers_are_chosen_by_name_alone() {
    let plugins = |reverse: bool| {
        let mut plugins = vec![card(), with_source("@acme/other", "@acme/remote", 2)];
        if reverse {
            plugins.reverse();
        }
        plugins
    };
    for reverse in [false, true] {
        let local = builder(plugins(reverse)).build().expect("the first choice");
        assert_eq!(resolve(&local), Ok(1));
        let remote = builder(plugins(reverse))
            .bundles_from("@acme/remote")
            .build();
        assert_eq!(resolve(&remote.expect("the other choice")), Ok(2));
    }
    let error = builder(plugins(false)).bundles_from("@acme/none").build();
    assert_eq!(
        error.expect_err("an unknown choice").to_string(),
        "no bundle provider is called @acme/none. Available: @acme/local, @acme/remote"
    );
    let silent = RegistryBuilder::new(Platform::Android)
        .plugin(Arc::new(card()))
        .build();
    assert!(matches!(
        silent,
        Err(RegistryError::NoBundleProvider { chosen: None, .. })
    ));
}

#[test]
fn a_wrapper_falls_back_only_when_nothing_is_available() {
    let wrapped = |first| {
        let fallback = Fallback(Source("@acme/first", first), Source("@acme/second", Ok(2)));
        let plugin = Test {
            bundles: vec![Arc::new(fallback)],
            ..plugin("@acme/wrapper")
        };
        let registry = builder(vec![plugin]).bundles_from("@acme/fallback").build();
        resolve(&registry.expect("a registry"))
    };
    assert_eq!(wrapped(Ok(1)), Ok(1));
    assert_eq!(
        wrapped(Err(ProviderError::Unavailable("offline".into()))),
        Ok(2)
    );
    let broken = ProviderError::Failed("half a file".into());
    assert_eq!(wrapped(Err(broken.clone())), Err(broken));
}

#[test]
fn controls_follow_the_design_then_the_override() {
    assert_eq!(
        select(both(Some("@acme/flat"))).as_deref(),
        Ok("@acme/flat-card")
    );
    for reverse in [false, true] {
        let mut renderer = both(Some("@acme/flat"));
        renderer.overrides = [("@acme/card".into(), "@acme/round-card".into())].into();
        if reverse {
            renderer.controls.reverse();
        }
        assert_eq!(select(renderer).as_deref(), Ok("@acme/round-card"));
    }
    // One candidate needs no choice.
    let mut only = both(None);
    only.controls.pop();
    assert_eq!(select(only).as_deref(), Ok("@acme/flat-card"));
}

#[test]
fn control_problems_name_component_provider_and_gap() {
    assert_eq!(
        select(both(None)),
        Err("@acme/card: choose between @acme/flat-card and @acme/round-card".to_owned())
    );
    assert_eq!(
        select(Renderer::default()),
        Err("@acme/card: nothing draws it".to_owned())
    );
    let mut twice = both(Some("@acme/flat"));
    twice
        .controls
        .push(control("@acme/flat-card", "@acme/flat"));
    assert_eq!(
        select(twice),
        Err("two controls are called @acme/flat-card".to_owned())
    );

    let mut unknown = both(Some("@acme/flat"));
    unknown.overrides = [("@acme/card".into(), "@acme/none".into())].into();
    assert_eq!(
        select(unknown),
        Err("@acme/card: no control is called @acme/none".to_owned())
    );

    let mut weak = both(Some("@acme/flat"));
    weak.controls[0].behaviors.clear();
    weak.controls[0].variants = vec!["glass".into()];
    assert_eq!(
        select(weak),
        Err(
            "@acme/card: @acme/flat-card lacks the behavior `press`, lacks the variant `plain`"
                .to_owned()
        )
    );
}

/// An override that fails isn't replaced by the design's own control.
#[test]
fn a_failing_override_is_not_replaced() {
    let mut renderer = both(Some("@acme/flat"));
    renderer.overrides = [("@acme/card".into(), "@acme/round-card".into())].into();
    renderer.controls[1].fingerprint = 6;
    let error = select(renderer).expect_err("an old control");
    assert!(
        error.contains("@acme/round-card was built from a different descriptor"),
        "{error}"
    );
}

#[test]
fn missing_looks_use_the_declared_fallback() {
    let registry = builder(vec![card()])
        .renderer(both(Some("@acme/flat")))
        .build();
    let registry = registry.expect("glass has a fallback");
    let (_, spec) = registry.components().find("@acme/card").expect("the card");
    let control = registry.control("@acme/card").expect("its control");
    let variants = spec.variants.as_ref().expect("variants");
    let look = |name: &str| {
        let name = Name::from(name.to_owned());
        control
            .resolve_variant(variants, &name)
            .map(Name::to_string)
    };
    assert_eq!(look("glass").as_deref(), Some("plain"));
    assert_eq!(look("shiny"), None);
}

#[test]
fn other_platforms_components_are_left_out() {
    let plugin = Test {
        components: vec![
            component("@acme/card", BOTH),
            component("@acme/glass", &[Platform::Ios]),
        ],
        ..with_source("@acme/cards", "@acme/local", 1)
    };
    let registry = builder(vec![plugin])
        .renderer(both(Some("@acme/flat")))
        .build();
    let installed = registry
        .expect("nothing draws glass, and nothing has to")
        .installed(Version::new(1, 0));
    assert_eq!(
        installed.components.keys().collect::<Vec<_>>(),
        ["@acme/card"]
    );
}

#[test]
fn select_design_retains_catalog_and_validates_live_switches() {
    let mut editor = component("@acme/editor", BOTH);
    editor.behaviors = vec!["edit".into(), "focus".into(), "accessible_name".into()];
    editor.measure = Measure::Fixed("editor.field".into());
    let plugin = Test {
        components: vec![component("@acme/card", BOTH), editor],
        ..with_source("@acme/ui", "@acme/local", 1)
    };
    let renderer = Renderer {
        controls: vec![
            control("@acme/flat-card", "@acme/flat"),
            control("@acme/round-card", "@acme/round"),
            ProviderSpec {
                id: "@acme/flat-editor".into(),
                design: "@acme/flat".into(),
                component: "@acme/editor".into(),
                fingerprint: 5,
                behaviors: vec!["edit".into(), "focus".into(), "accessible_name".into()],
                variants: vec!["plain".into()],
            },
            ProviderSpec {
                id: "@acme/round-editor".into(),
                design: "@acme/round".into(),
                component: "@acme/editor".into(),
                fingerprint: 5,
                behaviors: vec!["edit".into(), "focus".into(), "accessible_name".into()],
                variants: vec!["plain".into()],
            },
            // Display-only label masquerading as an editor without `edit` behavior.
            ProviderSpec {
                id: "@acme/display-label".into(),
                design: "@acme/minimal".into(),
                component: "@acme/editor".into(),
                fingerprint: 5,
                behaviors: vec!["accessible_name".into()],
                variants: vec!["plain".into()],
            },
            // Wrong fingerprint.
            ProviderSpec {
                id: "@acme/stale-card".into(),
                design: "@acme/old".into(),
                component: "@acme/card".into(),
                fingerprint: 99,
                behaviors: vec!["press".into()],
                variants: vec!["plain".into()],
            },
        ],
        design: Some("@acme/flat".into()),
        overrides: BTreeMap::new(),
    };
    let registry = builder(vec![plugin])
        .renderer(renderer)
        .build()
        .expect("initial selection valid");

    // Full catalog is retained, not just the initial selection.
    assert_eq!(registry.catalog().len(), 6);
    let initial = registry.selection().expect("has renderer");
    assert_eq!(
        initial.control("@acme/card").map(|c| &*c.id),
        Some("@acme/flat-card")
    );

    // Switching design resolves every component to the new design with a distinct selection ID.
    let round = registry
        .select_design(Some("@acme/round"), &BTreeMap::new())
        .expect("round design complete");
    assert_eq!(
        round.control("@acme/card").map(|c| &*c.id),
        Some("@acme/round-card")
    );
    assert_eq!(
        round.control("@acme/editor").map(|c| &*c.id),
        Some("@acme/round-editor")
    );
    assert_ne!(initial.id(), round.id());

    // Explicit per-control override works on top of a design.
    let mixed = registry
        .select_design(
            Some("@acme/flat"),
            &[("@acme/card".into(), "@acme/round-card".into())].into(),
        )
        .expect("override valid");
    assert_eq!(
        mixed.control("@acme/card").map(|c| &*c.id),
        Some("@acme/round-card")
    );
    assert_eq!(
        mixed.control("@acme/editor").map(|c| &*c.id),
        Some("@acme/flat-editor")
    );
    assert_ne!(mixed.id(), initial.id());
    assert_ne!(mixed.id(), round.id());

    // Reject a display label offered as an editor (missing required behaviors).
    let label_err = registry
        .select_design(
            Some("@acme/flat"),
            &[("@acme/editor".into(), "@acme/display-label".into())].into(),
        )
        .expect_err("label cannot replace editor");
    assert_eq!(
        label_err,
        RegistryError::IncompatibleControl {
            component: "@acme/editor".into(),
            provider: "@acme/display-label".into(),
            gaps: vec![Gap::Behavior("edit".into()), Gap::Behavior("focus".into())],
        }
    );

    // Reject a card offered for an editor (wrong component).
    let wrong_comp = registry
        .select_design(
            Some("@acme/flat"),
            &[("@acme/editor".into(), "@acme/flat-card".into())].into(),
        )
        .expect_err("card cannot replace editor");
    assert_eq!(
        wrong_comp,
        RegistryError::IncompatibleControl {
            component: "@acme/editor".into(),
            provider: "@acme/flat-card".into(),
            gaps: vec![Gap::Component],
        }
    );

    // Reject wrong fingerprint.
    let stale_err = registry
        .select_design(
            Some("@acme/flat"),
            &[("@acme/card".into(), "@acme/stale-card".into())].into(),
        )
        .expect_err("stale fingerprint rejected");
    assert_eq!(
        stale_err,
        RegistryError::IncompatibleControl {
            component: "@acme/card".into(),
            provider: "@acme/stale-card".into(),
            gaps: vec![Gap::Fingerprint],
        }
    );

    // Reject ambiguous design when neither design nor overrides disambiguate.
    let ambig = registry
        .select_design(None, &BTreeMap::new())
        .expect_err("ambiguous without design");
    assert!(matches!(ambig, RegistryError::AmbiguousControl { .. }));

    // Validate required metric keys.
    let empty_metrics = perigee_types::env::Metrics::default();
    let missing_metric = registry
        .select_design_with_metrics(Some("@acme/round"), &BTreeMap::new(), &empty_metrics)
        .expect_err("missing editor.field metric");
    assert_eq!(
        missing_metric,
        RegistryError::MissingMetric {
            component: "@acme/editor".into(),
            provider: "@acme/round-editor".into(),
            metric: "editor.field".to_owned(),
        }
    );
    let good_metrics = perigee_types::env::Metrics {
        generation: 1,
        controls: [(
            "editor.field".to_owned(),
            perigee_types::env::ControlMetrics::default(),
        )]
        .into(),
    };
    assert_eq!(
        registry.select_design_with_metrics(Some("@acme/round"), &BTreeMap::new(), &good_metrics),
        Ok(round)
    );
}

#[test]
fn headless_registry_refuses_select_design() {
    let registry = builder(vec![card()]).build().expect("headless registry");
    assert_eq!(
        registry.select_design(None, &BTreeMap::new()),
        Err(RegistryError::NoRenderer)
    );
}
