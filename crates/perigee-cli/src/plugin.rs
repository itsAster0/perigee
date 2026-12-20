//! A plugin's manifest, its components and the files generated from them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use perigee_types::schema::{Platform, Version};
use serde::Deserialize;

use crate::descriptor::{self, Component, PlatformJson, qualified};
use crate::outputs::{Mode, Outputs, read};
use crate::{Result, emit};

pub struct Plugin {
    pub root: PathBuf,
    /// Also the name of its Luau module.
    pub id: String,
    pub version: Version,
    pub platforms: Vec<Platform>,
    pub manifest: Manifest,
    pub components: Vec<Component>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    id: String,
    version: String,
    platforms: Vec<PlatformJson>,
    /// The value that registers the plugin, as a Rust path.
    pub rust: String,
    /// Other plugins that this one can't work without.
    #[serde(default)]
    pub requires: Vec<String>,
    pub android: Option<Android>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Android {
    /// Of the generated Kotlin.
    pub package: String,
    /// The class that registers the platform half.
    pub plugin: String,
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

impl Plugin {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("plugin.json");
        let manifest: Manifest = serde_json::from_str(&read(&path)?)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        qualified(&manifest.id).map_err(|error| format!("{}: {error}", path.display()))?;
        let platforms: Vec<_> = (manifest.platforms.iter().copied())
            .map(Platform::from)
            .collect();
        if platforms.contains(&Platform::Android) && manifest.android.is_none() {
            let path = path.display();
            return Err(format!("{path}: lists Android but has no `android` part"));
        }
        let mut plugin = Self {
            root: root.to_owned(),
            id: manifest.id.clone(),
            version: manifest.version.parse()?,
            components: Vec::new(),
            platforms,
            manifest,
        };
        plugin.components = plugin.load_components()?;
        Ok(plugin)
    }

    /// `builtins` in `@perigee/builtins`.
    pub fn short_name(&self) -> &str {
        self.id.split('/').next_back().unwrap_or_default()
    }

    fn scope(&self) -> &str {
        self.id.split('/').next().unwrap_or_default()
    }

    fn load_components(&self) -> Result<Vec<Component>> {
        let folder = self.root.join("schema/components");
        let mut files = Vec::new();
        if folder.exists() {
            let entries = fs::read_dir(&folder).map_err(|error| error.to_string())?;
            for entry in entries {
                let entry = entry.map_err(|error| error.to_string())?;
                let path = entry.path();
                if path.is_file() && path.extension().is_some_and(|ext| ext == "json") {
                    files.push(path);
                }
            }
        }
        files.sort();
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

    fn outputs(&self) -> Outputs {
        let mut outputs = Outputs::default();
        outputs.add("rust/components.rs", emit::rust(self));
        outputs.add(format!("luau/{}.luau", self.short_name()), emit::luau(self));
        outputs.add("fixtures/providers.json", emit::provider_fixtures(self));
        if let Some(android) = &self.manifest.android {
            outputs.add("kotlin/Components.kt", emit::kotlin(self, &android.package));
        }
        outputs
    }
}

pub fn generate(root: &Path, out: Option<&Path>, mode: Mode) -> Result<()> {
    let out = out.map_or_else(|| root.join("generated"), Path::to_owned);
    Plugin::load(root)?.outputs().apply(&out, mode)
}
