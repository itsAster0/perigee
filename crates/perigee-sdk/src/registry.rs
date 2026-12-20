//! Collects what plugins offer, applies the host's choices and reports every conflict by name.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use perigee_types::pack::{ENGINE_API, Installed};
use perigee_types::schema::{
    ComponentSpec, ComponentTable, Gap, Name, Platform, ProviderSpec, Version, VersionRange,
};

use crate::{BundleProvider, SDK_VERSION};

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
    bundles: Vec<(String, Arc<dyn BundleProvider>)>,
    scripts: Scripts,
}

impl Registrar<'_> {
    pub fn component(&mut self, spec: ComponentSpec) {
        self.offers.components.push((self.plugin.to_owned(), spec));
    }

    /// The generated Luau module of the plugin's components. Scripts import it by the plugin's ID.
    pub fn script(&mut self, source: &str) {
        let name = self.plugin.to_owned();
        self.offers.scripts.insert(name, source.into());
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
        }
    }
}

impl std::error::Error for RegistryError {}

pub struct RegistryBuilder {
    platform: Platform,
    plugins: Vec<Arc<dyn Plugin>>,
    renderer: Option<Renderer>,
    bundles: Option<String>,
}

impl RegistryBuilder {
    /// Without a renderer this makes a headless registry, which needs no controls.
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            plugins: Vec::new(),
            renderer: None,
            bundles: None,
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
        let controls = match &self.renderer {
            Some(renderer) => renderer.select(&components)?,
            None => BTreeMap::new(),
        };
        Ok(Registry {
            platform: self.platform,
            components: Arc::new(components),
            controls,
            scripts: Arc::new(offers.scripts),
            bundles: bundles(offers.bundles, self.bundles)?,
        })
    }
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

impl Renderer {
    /// One control for each component, whatever the order they were declared in.
    fn select(
        &self,
        components: &ComponentTable,
    ) -> Result<BTreeMap<Name, ProviderSpec>, RegistryError> {
        let mut ids = BTreeSet::new();
        if let Some(twice) = self.controls.iter().find(|c| !ids.insert(c.id.clone())) {
            return Err(RegistryError::DuplicateControl(twice.id.clone()));
        }
        for (component, provider) in &self.overrides {
            if components.find(component).is_none() {
                return Err(RegistryError::UnknownControl {
                    component: component.clone(),
                    provider: provider.clone(),
                });
            }
        }
        let mut selected = BTreeMap::new();
        for (_, spec) in components.iter() {
            let control = self.control_for(spec)?;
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
        Ok(selected)
    }

    fn control_for(&self, spec: &ComponentSpec) -> Result<&ProviderSpec, RegistryError> {
        if let Some(id) = self.overrides.get(&spec.name) {
            let named = self.controls.iter().find(|control| control.id == *id);
            return named.ok_or_else(|| RegistryError::UnknownControl {
                component: spec.name.clone(),
                provider: id.clone(),
            });
        }
        let all: Vec<_> = (self.controls.iter())
            .filter(|control| control.component == spec.name)
            .collect();
        let preferred: Vec<_> = (all.iter().copied())
            .filter(|control| Some(&control.design) == self.design.as_ref())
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
}

/// Everything an engine may use, with each choice already made.
pub struct Registry {
    platform: Platform,
    components: Arc<ComponentTable>,
    controls: BTreeMap<Name, ProviderSpec>,
    bundles: Arc<dyn BundleProvider>,
    scripts: Arc<Scripts>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry")
            .field("platform", &self.platform)
            .field("controls", &self.controls)
            .field("bundles", &self.bundles.id())
            .finish_non_exhaustive()
    }
}

impl Registry {
    pub fn components(&self) -> &Arc<ComponentTable> {
        &self.components
    }

    /// The Luau modules of every plugin.
    pub fn scripts(&self) -> &Arc<Scripts> {
        &self.scripts
    }

    /// `None` without a renderer.
    pub fn control(&self, component: &str) -> Option<&ProviderSpec> {
        self.controls.get(component)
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
            modules: BTreeMap::new(),
        }
    }
}
