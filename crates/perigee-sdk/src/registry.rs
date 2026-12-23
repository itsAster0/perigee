//! Collects what plugins offer, applies the host's choices and reports every conflict by name.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use perigee_types::env::Metrics;
use perigee_types::pack::{ENGINE_API, Installed};
use perigee_types::schema::{
    ComponentSpec, ComponentTable, Gap, Kind, Measure, Name, Platform, ProviderSpec, Version,
    VersionRange,
};
use perigee_types::{
    HandleMethods, ModuleSpec, NativeRequirement, NativeRequirementKind, OpId, handle_kind_hash,
};

use crate::{BundleProvider, ModuleFactory, Observer, SDK_VERSION};

pub trait Plugin: Send + Sync {
    /// Qualified, such as `@acme/chips`.
    fn id(&self) -> &str;

    /// The SDK versions it works with.
    fn api(&self) -> VersionRange;

    /// Says what it offers. Starting anything here is too early, since the app may still fail to
    /// assemble.
    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError>;
}

/// Why a plugin can't register. Conflicts with other plugins are found for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginError(pub String);

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PluginError {}

/// Luau sources by the name that scripts import.
pub type Scripts = BTreeMap<String, Arc<str>>;

/// What one plugin can add to.
pub struct Registrar<'a> {
    plugin: &'a str,
    offers: &'a mut Offers,
}

#[derive(Default)]
struct Offers {
    /// With the plugin that offered each.
    components: Vec<(String, ComponentSpec)>,
    modules: Vec<(String, Arc<dyn ModuleFactory>)>,
    observers: Vec<(String, Arc<dyn Observer>)>,
    requirements: Vec<(String, NativeRequirement)>,
    bundles: Vec<(String, Arc<dyn BundleProvider>)>,
    scripts: Scripts,
    module_scripts: Vec<(String, String, Arc<str>)>,
}

impl Registrar<'_> {
    pub fn component(&mut self, spec: ComponentSpec) {
        self.offers.components.push((self.plugin.to_owned(), spec));
    }

    /// Offers a module backed by Rust or a platform proxy.
    pub fn module(&mut self, factory: Arc<dyn ModuleFactory>) {
        self.offers.modules.push((self.plugin.to_owned(), factory));
    }

    /// Offers a telemetry or diagnostic observer.
    pub fn observer(&mut self, observer: Arc<dyn Observer>) {
        self.offers
            .observers
            .push((self.plugin.to_owned(), observer));
    }

    /// Declares a native host requirement (permission, manifest entry, dependency, receiver,
    /// lifecycle hook, etc.) that the host must explicitly accept for the target platform.
    pub fn requirement(&mut self, req: NativeRequirement) {
        self.offers.requirements.push((self.plugin.to_owned(), req));
    }

    /// The generated Luau module of the plugin's components. Scripts import it by the plugin's ID.
    pub fn script(&mut self, source: &str) {
        let name = self.plugin.to_owned();
        self.offers.scripts.insert(name, source.into());
    }

    /// Registers a generated Luau client script under a specific module name owned by this plugin.
    ///
    /// Use this when one plugin exposes multiple modules (e.g. `@perigee/documents` and
    /// `@perigee/spreadsheets`). During registry assembly, `module_name` must match a module
    /// registered by the same plugin.
    pub fn module_script(&mut self, module_name: &str, source: &str) {
        self.offers.module_scripts.push((
            self.plugin.to_owned(),
            module_name.to_owned(),
            source.into(),
        ));
    }

    /// Offers a source of bundles. The host still has to choose it.
    pub fn bundle_provider(&mut self, provider: Arc<dyn BundleProvider>) {
        self.offers.bundles.push((self.plugin.to_owned(), provider));
    }
}

/// What the native side can draw, and what the host wants drawn by whom.
#[derive(Clone, Debug, Default)]
pub struct Renderer {
    pub controls: Vec<ProviderSpec>,
    /// Draws whatever `overrides` doesn't mention.
    pub design: Option<Name>,
    /// Component name to provider ID.
    pub overrides: BTreeMap<Name, Name>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RegistryError {
    DuplicatePlugin(String),
    UnsupportedSdk {
        plugin: String,
        supports: VersionRange,
    },
    Plugin {
        plugin: String,
        error: PluginError,
    },
    DuplicateComponent {
        name: Name,
        plugins: [String; 2],
    },
    DuplicateModule {
        name: Name,
        plugins: [String; 2],
    },
    InvalidModule {
        plugin: String,
        name: Name,
        reason: &'static str,
    },
    DuplicateObserver {
        id: String,
        plugins: [String; 2],
    },
    MissingRequirement {
        plugin: String,
        requirement: NativeRequirement,
    },
    ConflictingRequirement {
        platform: Platform,
        kind: NativeRequirementKind,
        name: String,
        values: Box<[Option<String>; 2]>,
        plugins: Box<[String; 2]>,
    },
    DuplicateBundleProvider {
        id: String,
        plugins: [String; 2],
    },
    /// With the providers that exist.
    NoBundleProvider {
        chosen: Option<String>,
        available: Vec<String>,
    },
    DuplicateControl(Name),
    UnknownControl {
        component: Name,
        provider: Name,
    },
    MissingControl(Name),
    AmbiguousControl {
        component: Name,
        providers: Vec<Name>,
    },
    IncompatibleControl {
        component: Name,
        provider: Name,
        gaps: Vec<Gap>,
    },
    NoRenderer,
    MissingMetric {
        component: Name,
        provider: Name,
        metric: String,
    },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicatePlugin(id) => write!(f, "{id} is registered twice"),
            Self::UnsupportedSdk { plugin, supports } => write!(
                f,
                "{plugin} works with SDK {supports}, but this is {SDK_VERSION}"
            ),
            Self::Plugin { plugin, error } => write!(f, "{plugin}: {error}"),
            Self::DuplicateComponent { name, plugins } => {
                write!(f, "{} and {} both define {name}", plugins[0], plugins[1])
            }
            Self::DuplicateModule { name, plugins } => {
                write!(
                    f,
                    "{} and {} both define module {name}",
                    plugins[0], plugins[1]
                )
            }
            Self::InvalidModule {
                plugin,
                name,
                reason,
            } => write!(f, "{plugin}: invalid module {name}: {reason}"),
            Self::DuplicateObserver { id, plugins } => {
                write!(
                    f,
                    "{} and {} both register observer {id}",
                    plugins[0], plugins[1]
                )
            }
            Self::MissingRequirement {
                plugin,
                requirement,
            } => write!(
                f,
                "{plugin}: host did not accept requirement `{requirement}`"
            ),
            Self::ConflictingRequirement {
                platform,
                kind,
                name,
                values,
                plugins,
            } => {
                let platform = match platform {
                    Platform::Android => "android",
                    Platform::Ios => "ios",
                };
                write!(
                    f,
                    "{} and {} disagree on {platform} {kind} {name} ({:?} vs {:?})",
                    plugins[0], plugins[1], values[0], values[1]
                )
            }
            Self::DuplicateBundleProvider { id, plugins } => {
                write!(f, "{} and {} both provide {id}", plugins[0], plugins[1])
            }
            Self::NoBundleProvider { chosen, available } => {
                match chosen {
                    Some(id) => write!(f, "no bundle provider is called {id}")?,
                    None => f.write_str("no bundle provider was chosen")?,
                }
                write!(f, ". Available: {}", available.join(", "))
            }
            Self::DuplicateControl(id) => write!(f, "two controls are called {id}"),
            Self::UnknownControl {
                component,
                provider,
            } => write!(f, "{component}: no control is called {provider}"),
            Self::MissingControl(component) => write!(f, "{component}: nothing draws it"),
            Self::AmbiguousControl {
                component,
                providers,
            } => write!(f, "{component}: choose between {}", providers.join(" and ")),
            Self::IncompatibleControl {
                component,
                provider,
                gaps,
            } => {
                let gaps: Vec<_> = gaps.iter().map(Gap::to_string).collect();
                write!(f, "{component}: {provider} {}", gaps.join(", "))
            }
            Self::NoRenderer => f.write_str("this registry has no renderer"),
            Self::MissingMetric {
                component,
                provider,
                metric,
            } => write!(
                f,
                "{component}: {provider} is missing required metric `{metric}`"
            ),
        }
    }
}

impl std::error::Error for RegistryError {}

pub struct RegistryBuilder {
    platform: Platform,
    plugins: Vec<Arc<dyn Plugin>>,
    renderer: Option<Renderer>,
    bundles: Option<String>,
    accepted_requirements: BTreeSet<NativeRequirement>,
}

impl RegistryBuilder {
    /// Without a renderer this makes a headless registry, which needs no controls.
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            plugins: Vec::new(),
            renderer: None,
            bundles: None,
            accepted_requirements: BTreeSet::new(),
        }
    }

    pub fn plugin(mut self, plugin: Arc<dyn Plugin>) -> Self {
        self.plugins.push(plugin);
        self
    }

    pub fn renderer(mut self, renderer: Renderer) -> Self {
        self.renderer = Some(renderer);
        self
    }

    /// Chooses by ID. Adding another provider later never changes the choice.
    pub fn bundles_from(mut self, id: impl Into<String>) -> Self {
        self.bundles = Some(id.into());
        self
    }

    /// Explicitly accepts a native host requirement declared by a plugin for this platform.
    pub fn accept_requirement(mut self, requirement: NativeRequirement) -> Self {
        self.accepted_requirements.insert(requirement);
        self
    }

    /// Explicitly accepts multiple native host requirements.
    pub fn accept_requirements(
        mut self,
        requirements: impl IntoIterator<Item = NativeRequirement>,
    ) -> Self {
        self.accepted_requirements.extend(requirements);
        self
    }

    pub fn build(self) -> Result<Registry, RegistryError> {
        let mut offers = Offers::default();
        let mut ids = BTreeSet::new();
        for plugin in &self.plugins {
            let id = plugin.id().to_owned();
            if !ids.insert(id.clone()) {
                return Err(RegistryError::DuplicatePlugin(id));
            }
            let supports = plugin.api();
            if !supports.contains(SDK_VERSION) {
                return Err(RegistryError::UnsupportedSdk {
                    plugin: id,
                    supports,
                });
            }
            let mut registrar = Registrar {
                plugin: &id,
                offers: &mut offers,
            };
            if let Err(error) = plugin.register(&mut registrar) {
                return Err(RegistryError::Plugin { plugin: id, error });
            }
        }
        let components = components(offers.components, self.platform)?;
        let (modules, module_owners) = modules(offers.modules, self.platform)?;
        let methods = handle_methods(&modules, &module_owners)?;
        let mut scripts = offers.scripts;
        for (plugin, module_name, source) in offers.module_scripts {
            let owned = module_owners
                .get(module_name.as_str())
                .is_some_and(|owner| owner == &plugin);
            if !owned {
                return Err(RegistryError::InvalidModule {
                    plugin,
                    name: module_name.into(),
                    reason: "module script does not match a module registered by this plugin",
                });
            }
            scripts.insert(module_name, source);
        }
        let observers = observers(offers.observers)?;
        let requirements = requirements(
            offers.requirements,
            self.platform,
            &self.accepted_requirements,
        )?;
        let (catalog, selection) = match &self.renderer {
            Some(renderer) => {
                let catalog = validate_catalog(&renderer.controls)?;
                let selection = select_from_catalog(
                    &catalog,
                    &components,
                    renderer.design.as_deref(),
                    &renderer.overrides,
                )?;
                (catalog, Some(selection))
            }
            None => (Vec::new(), None),
        };
        Ok(Registry {
            platform: self.platform,
            plugins: ids,
            components: Arc::new(components),
            modules,
            module_owners,
            observers,
            requirements,
            catalog,
            selection,
            scripts: Arc::new(scripts),
            methods: Arc::new(methods),
            bundles: bundles(offers.bundles, self.bundles)?,
        })
    }
}

fn validate_module_spec(plugin: &str, spec: &ModuleSpec) -> Result<(), RegistryError> {
    if spec.name.is_empty() {
        return Err(RegistryError::InvalidModule {
            plugin: plugin.to_owned(),
            name: spec.name.clone(),
            reason: "module name is empty",
        });
    }
    if let Err(reason) = spec.limits.validate() {
        return Err(RegistryError::InvalidModule {
            plugin: plugin.to_owned(),
            name: spec.name.clone(),
            reason,
        });
    }
    let mut op_ids = BTreeSet::new();
    let mut op_names = BTreeSet::new();
    for op in &spec.ops {
        if op.id == OpId(0) {
            return Err(RegistryError::InvalidModule {
                plugin: plugin.to_owned(),
                name: spec.name.clone(),
                reason: "operation ID must be 1-based",
            });
        }
        if op.name.is_empty() {
            return Err(RegistryError::InvalidModule {
                plugin: plugin.to_owned(),
                name: spec.name.clone(),
                reason: "operation name is empty",
            });
        }
        if !op_ids.insert(op.id) {
            return Err(RegistryError::InvalidModule {
                plugin: plugin.to_owned(),
                name: spec.name.clone(),
                reason: "duplicate operation ID",
            });
        }
        if !op_names.insert(op.name.as_str()) {
            return Err(RegistryError::InvalidModule {
                plugin: plugin.to_owned(),
                name: spec.name.clone(),
                reason: "duplicate operation name",
            });
        }
        if let Some(receiver) = &op.receiver {
            let named = |name: &str| {
                name.starts_with(|c: char| c.is_ascii_lowercase())
                    && name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            };
            // A colon separates the module from the resource in what identifies a kind.
            if !named(&op.name)
                || !named(&receiver.arg)
                || receiver.resource.is_empty()
                || receiver.resource.contains(':')
                || spec.name.contains(':')
            {
                return Err(RegistryError::InvalidModule {
                    plugin: plugin.to_owned(),
                    name: spec.name.clone(),
                    reason: "a handle method needs plain names for itself, its argument and its resource",
                });
            }
        }
    }
    Ok(())
}

type ActiveModules = (
    BTreeMap<Name, Arc<dyn ModuleFactory>>,
    BTreeMap<Name, String>,
);

fn modules(
    offered: Vec<(String, Arc<dyn ModuleFactory>)>,
    platform: Platform,
) -> Result<ActiveModules, RegistryError> {
    let mut owners: BTreeMap<Name, String> = BTreeMap::new();
    let mut active: BTreeMap<Name, Arc<dyn ModuleFactory>> = BTreeMap::new();
    let mut active_owners: BTreeMap<Name, String> = BTreeMap::new();
    for (plugin, factory) in offered {
        let spec = factory.spec();
        validate_module_spec(&plugin, spec)?;
        if let Some(other) = owners.insert(spec.name.clone(), plugin.clone()) {
            return Err(RegistryError::DuplicateModule {
                name: spec.name.clone(),
                plugins: [other, plugin],
            });
        }
        if spec.supports_platform(platform) {
            let name = spec.name.clone();
            active_owners.insert(name.clone(), plugin);
            active.insert(name, factory);
        }
    }
    Ok((active, active_owners))
}

/// Two kinds with one hash would share their methods, so that is refused.
fn handle_methods(
    modules: &BTreeMap<Name, Arc<dyn ModuleFactory>>,
    owners: &BTreeMap<Name, String>,
) -> Result<HandleMethods, RegistryError> {
    let mut kinds: BTreeMap<u64, (&str, &str)> = BTreeMap::new();
    for (name, factory) in modules {
        for receiver in (factory.spec().ops.iter()).filter_map(|op| op.receiver.as_ref()) {
            let kind = (name.as_ref(), receiver.resource.as_str());
            let hash = handle_kind_hash(kind.0, kind.1);
            if *kinds.entry(hash).or_insert(kind) != kind {
                return Err(RegistryError::InvalidModule {
                    plugin: owners.get(name).cloned().unwrap_or_default(),
                    name: name.clone(),
                    reason: "a handle kind can't be told from another one. Rename the resource",
                });
            }
        }
    }
    Ok(HandleMethods::new(
        modules.values().map(|factory| factory.spec()),
    ))
}

fn observers(
    offered: Vec<(String, Arc<dyn Observer>)>,
) -> Result<Vec<Arc<dyn Observer>>, RegistryError> {
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    let mut active = Vec::with_capacity(offered.len());
    for (plugin, observer) in offered {
        let id = observer.id().to_owned();
        if let Some(other) = owners.insert(id.clone(), plugin.clone()) {
            return Err(RegistryError::DuplicateObserver {
                id,
                plugins: [other, plugin],
            });
        }
        active.push(observer);
    }
    Ok(active)
}

fn requirements(
    offered: Vec<(String, NativeRequirement)>,
    platform: Platform,
    accepted: &BTreeSet<NativeRequirement>,
) -> Result<Vec<NativeRequirement>, RegistryError> {
    type Key = (Platform, NativeRequirementKind, String);
    let mut seen: BTreeMap<Key, (String, Option<String>)> = BTreeMap::new();
    let mut platform_reqs = Vec::new();
    for (plugin, req) in offered {
        if req.platform != platform {
            continue;
        }
        let key = (req.platform, req.kind, req.name.clone());
        if let Some((other_plugin, other_value)) = seen.get(&key) {
            if other_value != &req.value {
                return Err(RegistryError::ConflictingRequirement {
                    platform: req.platform,
                    kind: req.kind,
                    name: req.name,
                    values: Box::new([other_value.clone(), req.value]),
                    plugins: Box::new([other_plugin.clone(), plugin]),
                });
            }
        } else {
            seen.insert(key, (plugin.clone(), req.value.clone()));
        }
        platform_reqs.push((plugin, req));
    }
    let mut active = BTreeSet::new();
    for (plugin, req) in platform_reqs {
        if !accepted.contains(&req) {
            return Err(RegistryError::MissingRequirement {
                plugin,
                requirement: req,
            });
        }
        active.insert(req);
    }
    Ok(active.into_iter().collect())
}

fn components(
    offered: Vec<(String, ComponentSpec)>,
    platform: Platform,
) -> Result<ComponentTable, RegistryError> {
    let mut owners: BTreeMap<Name, String> = BTreeMap::new();
    for (plugin, spec) in &offered {
        if let Some(other) = owners.insert(spec.name.clone(), plugin.clone()) {
            return Err(RegistryError::DuplicateComponent {
                name: spec.name.clone(),
                plugins: [other, plugin.clone()],
            });
        }
    }
    let specs = offered.into_iter().map(|(_, spec)| spec);
    let here = specs.filter(|spec| spec.platforms.contains(&platform));
    Ok(ComponentTable::new(here.collect()).expect("names are unique, as checked above"))
}

fn bundles(
    offered: Vec<(String, Arc<dyn BundleProvider>)>,
    chosen: Option<String>,
) -> Result<Arc<dyn BundleProvider>, RegistryError> {
    let mut found: BTreeMap<String, (String, Arc<dyn BundleProvider>)> = BTreeMap::new();
    for (plugin, provider) in offered {
        let id = provider.id().to_owned();
        if let Some((other, _)) = found.insert(id.clone(), (plugin.clone(), provider)) {
            return Err(RegistryError::DuplicateBundleProvider {
                id,
                plugins: [other, plugin],
            });
        }
    }
    match chosen.as_ref().and_then(|id| found.remove(id)) {
        Some((_, provider)) => Ok(provider),
        None => Err(RegistryError::NoBundleProvider {
            chosen,
            available: found.into_keys().collect(),
        }),
    }
}

/// One validated, immutable selection of control providers for every required component.
#[derive(Clone, Debug, PartialEq)]
pub struct DesignSelection {
    id: u64,
    pub design: Option<Name>,
    pub overrides: BTreeMap<Name, Name>,
    pub controls: BTreeMap<Name, ProviderSpec>,
}

impl DesignSelection {
    /// Deterministic identifier of the selected provider set for measurement cache isolation.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn control(&self, component: &str) -> Option<&ProviderSpec> {
        self.controls.get(component)
    }

    /// Collects every metric key required by the components under this selection.
    pub fn required_metrics(&self, components: &ComponentTable) -> BTreeSet<String> {
        let mut metrics = BTreeSet::new();
        for (_, spec) in components.iter() {
            collect_required_metrics(spec, &mut metrics);
        }
        metrics
    }

    /// Checks that `metrics` supplies every control metric key required by this selection.
    pub fn check_metrics(
        &self,
        components: &ComponentTable,
        metrics: &Metrics,
    ) -> Result<(), RegistryError> {
        for (_, spec) in components.iter() {
            let mut required = BTreeSet::new();
            collect_required_metrics(spec, &mut required);
            if required.is_empty() {
                continue;
            }
            let provider = self
                .controls
                .get(&spec.name)
                .map(|control| control.id.clone())
                .unwrap_or_else(|| Name::from("<unassigned>"));
            for metric in required {
                if !metrics.controls.contains_key(&metric) {
                    return Err(RegistryError::MissingMetric {
                        component: spec.name.clone(),
                        provider,
                        metric,
                    });
                }
            }
        }
        Ok(())
    }
}

fn collect_required_metrics(spec: &ComponentSpec, out: &mut BTreeSet<String>) {
    match &spec.measure {
        Measure::Fixed(metric)
        | Measure::FixedBy { metric, .. }
        | Measure::FixedProp { metric, .. } => {
            out.insert(metric.to_string());
        }
        Measure::FramedContainer(frame) => match frame.by {
            None => {
                out.insert(frame.metric.to_string());
            }
            Some(prop_id) => match spec.prop(prop_id) {
                Some(prop) => match &prop.kind {
                    Kind::Choice(names) => {
                        for name in names {
                            out.insert(format!("{}.{}", frame.metric, name));
                        }
                    }
                    Kind::Bool => {
                        out.insert(frame.metric.to_string());
                        out.insert(format!("{}.{}", frame.metric, prop.name));
                    }
                    _ => {
                        out.insert(frame.metric.to_string());
                    }
                },
                None => {
                    out.insert(frame.metric.to_string());
                }
            },
        },
        Measure::Text(recipe) => {
            if let Some(frame) = &recipe.frame {
                match frame.by {
                    None => {
                        out.insert(frame.metric.to_string());
                    }
                    Some(prop_id) => {
                        if let Some(Kind::Choice(names)) = spec.prop(prop_id).map(|p| &p.kind) {
                            for name in names {
                                out.insert(format!("{}.{}", frame.metric, name));
                            }
                        }
                    }
                }
            }
        }
        Measure::Container | Measure::Overlay | Measure::Scroll { .. } | Measure::Island(_) => {}
    }
}

fn validate_catalog(controls: &[ProviderSpec]) -> Result<Vec<ProviderSpec>, RegistryError> {
    let mut ids = BTreeSet::new();
    if let Some(twice) = controls.iter().find(|c| !ids.insert(c.id.clone())) {
        return Err(RegistryError::DuplicateControl(twice.id.clone()));
    }
    Ok(controls.to_vec())
}

fn selection_fingerprint(controls: &BTreeMap<Name, ProviderSpec>) -> u64 {
    // FNV-1a 64-bit over canonical sorted component -> provider identity tuples.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    };
    for (component, provider) in controls {
        mix(component.as_bytes());
        mix(provider.id.as_bytes());
        mix(provider.design.as_bytes());
        mix(&provider.fingerprint.to_le_bytes());
    }
    hash
}

fn select_from_catalog(
    catalog: &[ProviderSpec],
    components: &ComponentTable,
    design: Option<&str>,
    overrides: &BTreeMap<Name, Name>,
) -> Result<DesignSelection, RegistryError> {
    for (component, provider) in overrides {
        if components.find(component).is_none() {
            return Err(RegistryError::UnknownControl {
                component: component.clone(),
                provider: provider.clone(),
            });
        }
    }
    let mut selected = BTreeMap::new();
    for (_, spec) in components.iter() {
        let control = control_for(catalog, design, overrides, spec)?;
        let gaps = control.gaps(spec);
        if !gaps.is_empty() {
            return Err(RegistryError::IncompatibleControl {
                component: spec.name.clone(),
                provider: control.id.clone(),
                gaps,
            });
        }
        selected.insert(spec.name.clone(), control.clone());
    }
    let id = selection_fingerprint(&selected);
    Ok(DesignSelection {
        id,
        design: design.map(|name| Name::from(name.to_owned())),
        overrides: overrides.clone(),
        controls: selected,
    })
}

fn control_for<'a>(
    catalog: &'a [ProviderSpec],
    design: Option<&str>,
    overrides: &BTreeMap<Name, Name>,
    spec: &ComponentSpec,
) -> Result<&'a ProviderSpec, RegistryError> {
    if let Some(id) = overrides.get(&spec.name) {
        let named = catalog.iter().find(|control| control.id == *id);
        return named.ok_or_else(|| RegistryError::UnknownControl {
            component: spec.name.clone(),
            provider: id.clone(),
        });
    }
    let all: Vec<_> = (catalog.iter())
        .filter(|control| control.component == spec.name)
        .collect();
    let preferred: Vec<_> = (all.iter().copied())
        .filter(|control| design.is_some_and(|d| control.design.as_ref() == d))
        .collect();
    match (preferred.as_slice(), all.as_slice()) {
        // A design system need not cover everything, as long as the rest is unambiguous.
        ([only], _) | ([], [only]) => Ok(only),
        ([], []) => Err(RegistryError::MissingControl(spec.name.clone())),
        _ => {
            let mut providers: Vec<_> = all.iter().map(|control| control.id.clone()).collect();
            providers.sort();
            Err(RegistryError::AmbiguousControl {
                component: spec.name.clone(),
                providers,
            })
        }
    }
}

/// Everything an engine may use, with each choice already made and the full provider catalog retained.
pub struct Registry {
    platform: Platform,
    plugins: BTreeSet<String>,
    components: Arc<ComponentTable>,
    modules: BTreeMap<Name, Arc<dyn ModuleFactory>>,
    module_owners: BTreeMap<Name, String>,
    observers: Vec<Arc<dyn Observer>>,
    requirements: Vec<NativeRequirement>,
    catalog: Vec<ProviderSpec>,
    selection: Option<DesignSelection>,
    bundles: Arc<dyn BundleProvider>,
    scripts: Arc<Scripts>,
    methods: Arc<HandleMethods>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry")
            .field("platform", &self.platform)
            .field("modules", &self.modules.keys().collect::<Vec<_>>())
            .field(
                "observers",
                &self.observers.iter().map(|o| o.id()).collect::<Vec<_>>(),
            )
            .field("requirements", &self.requirements)
            .field("catalog", &self.catalog)
            .field("selection", &self.selection)
            .field("bundles", &self.bundles.id())
            .finish_non_exhaustive()
    }
}

impl Registry {
    pub fn platform(&self) -> Platform {
        self.platform
    }

    pub fn components(&self) -> &Arc<ComponentTable> {
        &self.components
    }

    /// Qualified IDs of every registered plugin.
    pub fn plugins(&self) -> &BTreeSet<String> {
        &self.plugins
    }

    /// All modules available on this platform, keyed by qualified name.
    pub fn modules(&self) -> &BTreeMap<Name, Arc<dyn ModuleFactory>> {
        &self.modules
    }

    /// Looks up one active module factory by qualified name.
    pub fn module(&self, name: &str) -> Option<&Arc<dyn ModuleFactory>> {
        self.modules.get(name)
    }

    /// Owning plugin ID for an active module.
    pub fn module_owner(&self, name: &str) -> Option<&str> {
        self.module_owners.get(name).map(String::as_str)
    }

    /// All registered diagnostic and lifecycle observers.
    pub fn observers(&self) -> &[Arc<dyn Observer>] {
        &self.observers
    }

    /// All native host requirements accepted for this platform.
    pub fn requirements(&self) -> &[NativeRequirement] {
        &self.requirements
    }

    /// The Luau modules of every plugin.
    pub fn scripts(&self) -> &Arc<Scripts> {
        &self.scripts
    }

    /// What the active modules publish on their handles.
    pub fn handle_methods(&self) -> &Arc<HandleMethods> {
        &self.methods
    }

    /// Full validated catalog of control providers offered by the renderer.
    pub fn catalog(&self) -> &[ProviderSpec] {
        &self.catalog
    }

    /// Initial resolved provider selection. `None` without a renderer.
    pub fn selection(&self) -> Option<&DesignSelection> {
        self.selection.as_ref()
    }

    /// `None` without a renderer.
    pub fn control(&self, component: &str) -> Option<&ProviderSpec> {
        self.selection.as_ref()?.control(component)
    }

    /// Resolves and validates a complete control selection from the retained catalog without
    /// modifying any live surface.
    pub fn select_design(
        &self,
        design: Option<&str>,
        overrides: &BTreeMap<Name, Name>,
    ) -> Result<DesignSelection, RegistryError> {
        if self.selection.is_none() {
            return Err(RegistryError::NoRenderer);
        }
        select_from_catalog(&self.catalog, &self.components, design, overrides)
    }

    /// Resolves a selection and additionally verifies that `metrics` supplies every required key.
    pub fn select_design_with_metrics(
        &self,
        design: Option<&str>,
        overrides: &BTreeMap<Name, Name>,
        metrics: &Metrics,
    ) -> Result<DesignSelection, RegistryError> {
        let selection = self.select_design(design, overrides)?;
        selection.check_metrics(&self.components, metrics)?;
        Ok(selection)
    }

    pub fn bundles(&self) -> &Arc<dyn BundleProvider> {
        &self.bundles
    }

    /// What packs can require. `std` is the version of the scripts that ship with the engine.
    pub fn installed(&self, std: Version) -> Installed {
        let components = self.components.iter();
        Installed {
            api: ENGINE_API,
            sdk: SDK_VERSION,
            std,
            platform: self.platform,
            components: components
                .map(|(_, spec)| (spec.name.to_string(), spec.version))
                .collect(),
            modules: self
                .modules
                .iter()
                .map(|(name, factory)| (name.to_string(), factory.spec().version))
                .collect(),
        }
    }
}
