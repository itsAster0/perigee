//! A plugin's manifest, its components, its modules and the files generated from them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use perigee_types::schema::Version;
use serde::Deserialize;

use crate::descriptor::{self, Component, Module, PlatformJson, RequirementJson, qualified};
use crate::outputs::{Mode, Outputs, read};
use crate::{Result, emit};

pub struct Plugin {
    pub root: PathBuf,
    /// Also the name of its Luau module.
    pub id: String,
    pub version: Version,
    /// Empty means portable across all platforms.
    pub platforms: Vec<PlatformJson>,
    pub manifest: Manifest,
    pub components: Vec<Component>,
    pub modules: Vec<Module>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    id: String,
    version: String,
    #[serde(default)]
    platforms: Vec<PlatformJson>,
    /// The value that registers the plugin, as a Rust path.
    pub rust: String,
    /// Other plugins that this one can't work without.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Alias for `requires`: required plugin IDs.
    #[serde(default)]
    pub requires_plugins: Vec<String>,
    /// Platform build or wiring requirements that the host must accept.
    #[serde(default)]
    pub requirements: Vec<RequirementJson>,
    pub android: Option<Android>,
}

impl Manifest {
    /// Every plugin ID required by this plugin (`requires` and `requires_plugins`, deduplicated).
    pub fn required_plugins(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for id in self.requires.iter().chain(&self.requires_plugins) {
            if seen.insert(id.as_str()) {
                out.push(id.as_str());
            }
        }
        out
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Android {
    /// Of the generated Kotlin.
    pub package: String,
    /// Renderer to the class that registers the plugin's controls with it.
    #[serde(default)]
    pub providers: BTreeMap<String, String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub keep: Vec<String>,
    #[serde(default)]
    pub resources: Vec<String>,
    /// Work that has to run when the app starts.
    #[serde(default)]
    pub startup: Vec<String>,
}

impl Android {
    fn validate(&self) -> Result<()> {
        for (renderer, class) in &self.providers {
            qualified(renderer)?;
            let mut parts = class.split('.');
            let valid = class.contains('.')
                && parts.all(|part| {
                    !part.starts_with(|c: char| c.is_ascii_digit())
                        && !part.is_empty()
                        && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                });
            if !valid {
                return Err(format!(
                    "`{class}` isn't a class with its package, such as `acme.chip.ChipPlugin`"
                ));
            }
        }
        Ok(())
    }
}

impl Plugin {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("plugin.json");
        let manifest: Manifest = serde_json::from_str(&read(&path)?)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        qualified(&manifest.id).map_err(|error| format!("{}: {error}", path.display()))?;
        for req in &manifest.requirements {
            req.validate()
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
        if let Some(android) = &manifest.android {
            (android.validate()).map_err(|error| format!("{}: {error}", path.display()))?;
        }
        let platforms = manifest.platforms.clone();
        let mut plugin = Self {
            root: root.to_owned(),
            id: manifest.id.clone(),
            version: manifest.version.parse()?,
            components: Vec::new(),
            modules: Vec::new(),
            platforms,
            manifest,
        };
        plugin.components = plugin.load_components()?;
        plugin.modules = plugin.load_modules()?;
        if !plugin.components.is_empty()
            && plugin.platforms.contains(&PlatformJson::Android)
            && (plugin.manifest.android.as_ref()).is_none_or(|android| android.providers.is_empty())
        {
            let path = path.display();
            return Err(format!(
                "{path}: lists Android but has no `providers` in its `android` part"
            ));
        }
        if plugin.has_component_outputs() {
            for module in &plugin.modules {
                if module.short_name() == plugin.short_name() {
                    return Err(format!(
                        "{}: module `{}` shares Luau name `{}` with plugin components",
                        path.display(),
                        module.spec.name,
                        plugin.short_name()
                    ));
                }
            }
        }
        Ok(plugin)
    }

    /// `builtins` in `@perigee/builtins`.
    pub fn short_name(&self) -> &str {
        self.id.split('/').next_back().unwrap_or_default()
    }

    pub fn supports_platform(&self, target: PlatformJson) -> bool {
        self.platforms.is_empty() || self.platforms.contains(&target)
    }

    /// The class that registers the plugin's controls with an Android renderer.
    pub fn android_provider(&self, renderer: &str) -> Option<&str> {
        let android = self.manifest.android.as_ref()?;
        android.providers.get(renderer).map(String::as_str)
    }

    /// True when component outputs should be emitted (any component plugin or legacy empty plugin).
    pub fn has_component_outputs(&self) -> bool {
        !self.components.is_empty() || self.modules.is_empty()
    }

    fn scope(&self) -> &str {
        self.id.split('/').next().unwrap_or_default()
    }

    fn json_files(folder: &Path) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        if folder.exists() {
            let entries = fs::read_dir(folder).map_err(|error| error.to_string())?;
            for entry in entries {
                let entry = entry.map_err(|error| error.to_string())?;
                let path = entry.path();
                if path.is_file() && path.extension().is_some_and(|ext| ext == "json") {
                    files.push(path);
                }
            }
        }
        files.sort();
        Ok(files)
    }

    fn load_components(&self) -> Result<Vec<Component>> {
        let files = Self::json_files(&self.root.join("schema/components"))?;
        let mut names: BTreeMap<String, PathBuf> = BTreeMap::new();
        let mut components = Vec::new();
        for file in files {
            let component = descriptor::parse(&read(&file)?, self.scope(), &self.platforms)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            for name in [component.spec.name.to_string(), component.luau.clone()] {
                if let Some(other) = names.insert(name.clone(), file.clone()) {
                    let (one, two) = (other.display(), file.display());
                    return Err(format!("{one} and {two} both define `{name}`"));
                }
            }
            components.push(component);
        }
        components.sort_by(|a, b| a.spec.name.cmp(&b.spec.name));
        Ok(components)
    }

    fn load_modules(&self) -> Result<Vec<Module>> {
        let files = Self::json_files(&self.root.join("schema/modules"))?;
        let mut names: BTreeMap<String, PathBuf> = BTreeMap::new();
        let mut rust_names: BTreeMap<String, PathBuf> = BTreeMap::new();
        let mut modules = Vec::new();
        for file in files {
            let module = descriptor::parse_module(&read(&file)?, self.scope())
                .map_err(|error| format!("{}: {error}", file.display()))?;
            let qualified_name = module.spec.name.to_string();
            if let Some(other) = names.insert(qualified_name.clone(), file.clone()) {
                let (one, two) = (other.display(), file.display());
                return Err(format!("{one} and {two} both define `{qualified_name}`"));
            }
            let rust_ident = module.short_name().replace('-', "_");
            if let Some(other) = rust_names.insert(rust_ident.clone(), file.clone()) {
                let (one, two) = (other.display(), file.display());
                return Err(format!(
                    "{one} and {two} both map to Rust module `{rust_ident}`"
                ));
            }
            modules.push(module);
        }
        modules.sort_by(|a, b| a.spec.name.cmp(&b.spec.name));
        Ok(modules)
    }

    fn outputs(&self) -> Outputs {
        let mut outputs = Outputs::default();
        if self.has_component_outputs() {
            outputs.add("rust/components.rs", emit::rust(self));
            outputs.add(format!("luau/{}.luau", self.short_name()), emit::luau(self));
            outputs.add("fixtures/providers.json", emit::provider_fixtures(self));
            if let Some(android) = &self.manifest.android {
                outputs.add("kotlin/Components.kt", emit::kotlin(self, &android.package));
            }
            outputs.add("swift/Components.swift", emit::emit_swift(self));
        }
        if !self.modules.is_empty() {
            outputs.add("rust/modules.rs", emit::rust_modules(self));
            for module in &self.modules {
                outputs.add(
                    format!("luau/{}.luau", module.short_name()),
                    emit::luau_module(module),
                );
            }
        }
        outputs
    }
}

pub fn generate(root: &Path, out: Option<&Path>, mode: Mode) -> Result<()> {
    let out = out.map_or_else(|| root.join("generated"), Path::to_owned);
    Plugin::load(root)?.outputs().apply(&out, mode)
}
