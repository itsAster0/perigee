//! Decides what an app needs, says why, and writes the files that wire it together.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component as PathPart, Path, PathBuf};

use perigee_luau::{RUNTIME, cross_pack_path, pack_import};
use perigee_types::schema::ComponentTable;
use serde::Deserialize;
use serde_json::json;

use crate::descriptor::{
    Module, PlatformJson, RequirementJson, RequirementKindJson, validate_grants,
};
use crate::emit::pretty;
use crate::imports::imports;
use crate::outputs::{MARK, Mode, Outputs, apply_single, read};
use crate::plugin::{Android, Plugin};
use crate::tune::TuningJson;
use crate::{Result, emit};

pub(crate) const BUILTINS: &str = "@perigee/builtins";
/// Android renderers that `Plugins.kt` can register with, and the interface their providers have.
/// A host with another renderer registers its controls itself.
const ANDROID_RENDERERS: &[(&str, &str)] = &[
    ("@perigee/compose", "dev.perigee.compose.PerigeePlugin"),
    ("@perigee/view", "dev.perigee.view.PerigeeViewPlugin"),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppJson {
    id: String,
    targets: BTreeMap<String, TargetJson>,
    packs: Vec<PathBuf>,
    /// Available, not selected. A plugin ships only if something needs it.
    plugins: Vec<PathBuf>,
    /// App-wide accepted native requirements.
    #[serde(default)]
    accept_requirements: Vec<RequirementJson>,
    /// Numbers that the build gives the app.
    #[serde(default)]
    pub(crate) tuning: TuningJson,
    /// The Cargo package that tests the packs without a device.
    pub tests: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetJson {
    renderer: String,
    /// Component name to the control provider that draws it.
    #[serde(default)]
    controls: BTreeMap<String, String>,
    /// Plugins the host needs by itself, with the reason.
    #[serde(default)]
    include: BTreeMap<String, String>,
    /// Permissions the host agrees to ask for.
    #[serde(default)]
    permissions: BTreeSet<String>,
    /// Native requirements the host explicitly accepts for this target.
    #[serde(default)]
    accept_requirements: Vec<AcceptedRequirementJson>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcceptedRequirementJson {
    platform: Option<PlatformJson>,
    kind: RequirementKindJson,
    name: String,
    #[serde(default)]
    value: Option<String>,
}

impl TargetJson {
    /// Why this target can't ship a plugin, if it can't.
    fn refuses(&self, plugin: &Plugin, platform: PlatformJson) -> Option<String> {
        if !plugin.supports_platform(platform) {
            return Some("doesn't support this target".to_owned());
        }
        let renderer = self.renderer.as_str();
        let undrawn = platform == PlatformJson::Android
            && ANDROID_RENDERERS
                .iter()
                .any(|(known, _)| *known == renderer)
            && plugin.android_provider(renderer).is_none()
            && (plugin.components.iter()).any(|component| component.supports_platform(platform));
        undrawn.then(|| format!("has no provider for {renderer}"))
    }
}

impl AcceptedRequirementJson {
    fn resolve(&self, default_platform: PlatformJson) -> Result<RequirementJson> {
        let req = RequirementJson {
            platform: self.platform.unwrap_or(default_platform),
            kind: self.kind,
            name: self.name.clone(),
            value: self.value.clone(),
        };
        req.validate()?;
        Ok(req)
    }
}

/// Required modules declared in `pack.json`, as either a list of names or a name->detail map.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
pub enum PackModulesJson {
    List(Vec<String>),
    Map(BTreeMap<String, String>),
}

impl Default for PackModulesJson {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl PackModulesJson {
    pub fn names(&self) -> Vec<&str> {
        match self {
            Self::List(list) => list.iter().map(String::as_str).collect(),
            Self::Map(map) => map.keys().map(String::as_str).collect(),
        }
    }

    pub fn contains(&self, name: &str) -> bool {
        match self {
            Self::List(list) => list.iter().any(|item| item == name),
            Self::Map(map) => map.contains_key(name),
        }
    }
}

/// Optional imports declared in `pack.json`, as either a name->fallback map or a list of names.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
pub enum PackOptionalJson {
    Map(BTreeMap<String, String>),
    List(Vec<String>),
}

impl Default for PackOptionalJson {
    fn default() -> Self {
        Self::Map(BTreeMap::new())
    }
}

impl PackOptionalJson {
    pub fn get(&self, name: &str) -> Option<&str> {
        match self {
            Self::Map(map) => map.get(name).map(String::as_str),
            Self::List(list) => list.iter().any(|item| item == name).then_some(""),
        }
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn names(&self) -> Vec<&str> {
        match self {
            Self::Map(map) => map.keys().map(String::as_str).collect(),
            Self::List(list) => list.iter().map(String::as_str).collect(),
        }
    }
}

/// The parts of a pack that decide what the app has to ship.
#[derive(Clone, Deserialize)]
pub struct PackJson {
    pub id: String,
    /// Only a pack that gets built needs one.
    pub version: Option<String>,
    pub entry: String,
    /// Modules the pack requires to activate.
    #[serde(default)]
    pub modules: PackModulesJson,
    /// Imports the pack can do without, and what it does then.
    #[serde(default)]
    pub optional: PackOptionalJson,
    /// Components the pack branches around via `ui.has_component(name)`.
    #[serde(default)]
    pub optional_components: Vec<String>,
    /// Named grants requested by this pack.
    #[serde(default)]
    pub grants: Vec<String>,
    /// Optional per-pack Luau codegen preference (`"never" | "auto" | "eager"`).
    #[serde(default)]
    pub codegen: Option<String>,
}

pub struct App {
    root: PathBuf,
    pub json: AppJson,
    packs: Vec<Pack>,
    /// Literal pack imports point the analyzer at the original source.
    pack_imports: BTreeMap<String, PathBuf>,
    edges: BTreeMap<File, Vec<File>>,
    pub plugins: BTreeMap<String, Plugin>,
    /// Qualified module name to the plugin ID that owns it.
    module_owners: BTreeMap<String, String>,
}

/// Pack index and path within that pack.
type File = (usize, String);

pub struct Pack {
    folder: PathBuf,
    pub json: PackJson,
    /// Module name to the files that import it.
    pub imports: BTreeMap<String, BTreeSet<String>>,
    /// Every file that the entry reaches, by its path in the pack.
    pub sources: BTreeMap<String, String>,
}

impl App {
    pub fn load(root: &Path) -> Result<Self> {
        let json: AppJson = parse(&root.join("perigee.json"))?;
        for req in &json.accept_requirements {
            req.validate()
                .map_err(|error| format!("{}: {error}", root.join("perigee.json").display()))?;
        }
        let mut plugins = BTreeMap::new();
        for path in &json.plugins {
            let plugin = Plugin::load(&root.join(path))?;
            if let Some(other) = plugins.insert(plugin.id.clone(), plugin) {
                return Err(format!("two plugins are called {}", other.id));
            }
        }
        let mut module_owners: BTreeMap<String, String> = BTreeMap::new();
        for plugin in plugins.values() {
            for module in &plugin.modules {
                let name = module.spec.name.to_string();
                if let Some(other) = module_owners.insert(name.clone(), plugin.id.clone()) {
                    return Err(format!(
                        "{other} and {} both define module {name}",
                        plugin.id
                    ));
                }
                if plugins.contains_key(&name) && name != plugin.id {
                    return Err(format!(
                        "{name} and {} both claim import name {name}",
                        plugin.id
                    ));
                }
            }
        }
        let packs: Vec<_> = (json.packs.iter())
            .map(|folder| Pack::load(root, folder))
            .collect::<Result<_>>()?;
        let mut app = Self {
            root: root.to_owned(),
            json,
            packs,
            plugins,
            module_owners,
            pack_imports: BTreeMap::new(),
            edges: BTreeMap::new(),
        };
        app.follow()?;
        Ok(app)
    }

    fn follow(&mut self) -> Result<()> {
        let mut ids = BTreeMap::new();
        let mut next = VecDeque::new();
        let mut roots = Vec::new();
        for (index, pack) in self.packs.iter().enumerate() {
            let id = &pack.json.id;
            let alias = id.strip_prefix('@').unwrap_or(id);
            if cross_pack_path(alias).is_none() || alias.starts_with('@') {
                return Err(format!("invalid pack ID {id}"));
            }
            if ids.insert(alias.to_owned(), index).is_some() {
                return Err(format!("two packs claim @{alias}"));
            }
            next.push_back((index, pack.json.entry.clone()));
            roots.push(
                self.root
                    .join(&pack.folder)
                    .canonicalize()
                    .map_err(|e| e.to_string())?,
            );
        }
        while let Some((index, file)) = next.pop_front() {
            if self.packs[index].sources.contains_key(&file) {
                continue;
            }
            let shown = self.packs[index].folder.join(&file).display().to_string();
            let source = read(&roots[index].join(&file))?;
            let names = imports(&source)
                .map_err(|line| format!("{shown}:{line}: `require` needs a literal name"))?;
            let mut edges = Vec::new();
            for name in names {
                let (target, path) = if name.starts_with('@') {
                    let reserved = self.plugins.contains_key(&name)
                        || self.module_owners.contains_key(&name)
                        || RUNTIME.iter().any(|module| module.name == name);
                    let dep = pack_import(&name, ids.keys().map(String::as_str));
                    let Some((id, sub)) = dep.filter(|_| !reserved) else {
                        self.packs[index]
                            .imports
                            .entry(name)
                            .or_default()
                            .insert(shown.clone());
                        continue;
                    };
                    let target = ids[id];
                    let pack = &self.packs[target];
                    let path = match sub {
                        Some(sub) => cross_pack_path(sub)
                            .ok_or_else(|| format!("{shown}: invalid cross-pack path `{name}`"))?,
                        None => pack.json.entry.clone(),
                    };
                    self.pack_imports
                        .insert(name.clone(), pack.folder.join(&path));
                    (target, path)
                } else {
                    let folder = Path::new(&file).parent().unwrap_or(Path::new(""));
                    let path = relative(folder, &name).ok_or_else(|| {
                        format!("{shown}: `{name}` leaves the pack or has no `./`")
                    })?;
                    (
                        index,
                        path.iter()
                            .filter_map(|p| p.to_str())
                            .collect::<Vec<_>>()
                            .join("/"),
                    )
                };
                let resolved = roots[target]
                    .join(&path)
                    .canonicalize()
                    .map_err(|_| format!("{shown}: `{name}` doesn't exist"))?;
                if !resolved.starts_with(&roots[target]) {
                    return Err(format!("{shown}: `{name}` leaves the pack through a link"));
                }
                edges.push((target, path));
            }
            next.extend(edges.iter().cloned());
            self.packs[index].sources.insert(file.clone(), source);
            self.edges.insert((index, file), edges);
        }
        Ok(())
    }

    /// Each dependency needs its declared entry as well as the requested subpaths.
    /// Ignore files reached only from another app entry.
    pub(crate) fn bundle_packs(&self, path: &Path) -> Result<Vec<Pack>> {
        let entry = self.pack(path)?;
        let index = self
            .packs
            .iter()
            .position(|p| p.json.id == entry.json.id)
            .unwrap();
        let mut next = vec![(index, entry.json.entry.clone())];
        let mut members = BTreeMap::new();
        while let Some((index, file)) = next.pop() {
            let pack = &self.packs[index];
            let member = members.entry(index).or_insert_with(|| {
                next.push((index, pack.json.entry.clone()));
                Pack {
                    folder: pack.folder.clone(),
                    json: pack.json.clone(),
                    imports: BTreeMap::new(),
                    sources: BTreeMap::new(),
                }
            });
            if member.sources.contains_key(&file) {
                continue;
            }
            member
                .sources
                .insert(file.clone(), pack.sources[&file].clone());
            let shown = pack.folder.join(&file).display().to_string();
            for (name, files) in &pack.imports {
                if files.contains(&shown) {
                    member
                        .imports
                        .entry(name.clone())
                        .or_default()
                        .insert(shown.clone());
                }
            }
            next.extend(self.edges[&(index, file)].iter().cloned());
        }
        Ok(members.into_values().collect())
    }

    pub(crate) fn dependency_sources(&self, path: &Path) -> Result<Vec<PathBuf>> {
        let entry = self.pack(path)?;
        let mut files = Vec::new();
        for member in self.bundle_packs(path)? {
            if member.json.id != entry.json.id {
                let root = self.root.join(member.folder);
                files.extend(member.sources.keys().map(|file| root.join(file)));
            }
        }
        Ok(files)
    }

    /// Where the generated Luau modules are, by scope and name.
    pub(crate) fn modules_dir(&self) -> PathBuf {
        self.root.join(".perigee/luau")
    }

    /// The app's identifier from `perigee.json`.
    pub(crate) fn id(&self) -> &str {
        &self.json.id
    }

    /// Relative pack directories configured in `perigee.json`.
    pub(crate) fn pack_dirs(&self) -> &[PathBuf] {
        &self.json.packs
    }

    /// True if `perigee.json` declares this target platform.
    pub(crate) fn has_target(&self, name: &str) -> bool {
        self.json.targets.contains_key(name)
    }

    /// Configured renderer for a target platform in `perigee.json`, if present.
    pub(crate) fn target_renderer(&self, name: &str) -> Option<&str> {
        self.json
            .targets
            .get(name)
            .map(|target| target.renderer.as_str())
    }

    /// The app around a pack, found by walking up.
    pub fn around(path: &Path) -> Result<Self> {
        let path = std::path::absolute(path).map_err(|error| error.to_string())?;
        let root = path.ancestors().find(|f| f.join("perigee.json").exists());
        match root {
            Some(root) => Self::load(root),
            None => Err(format!("no perigee.json above {}", path.display())),
        }
    }

    /// The pack that a path is in.
    pub fn pack(&self, path: &Path) -> Result<&Pack> {
        let inside = |pack: &&Pack| {
            let folder = normal(&self.root.join(&pack.folder));
            std::path::absolute(path).is_ok_and(|path| normal(&path).starts_with(folder))
        };
        (self.packs.iter().find(inside))
            .ok_or_else(|| format!("{} isn't in one of the app's packs", path.display()))
    }

    /// The plugin and module descriptor for a qualified module name, if any plugin defines it.
    pub fn module(&self, name: &str) -> Option<(&Plugin, &Module)> {
        let owner = self.module_owners.get(name)?;
        let plugin = self.plugins.get(owner)?;
        let module = plugin
            .modules
            .iter()
            .find(|module| module.spec.name.as_ref() == name)?;
        Some((plugin, module))
    }

    /// The platforms that the app ships to.
    pub(crate) fn platforms(&self) -> Vec<PlatformJson> {
        (self.json.targets.keys())
            .filter_map(|name| platform(name))
            .collect()
    }

    /// True if every target can ship the plugin.
    pub(crate) fn ships_everywhere(&self, plugin: &Plugin) -> bool {
        self.json.targets.iter().all(|(name, target)| {
            platform(name).is_none_or(|platform| target.refuses(plugin, platform).is_none())
        })
    }

    /// The plugin whose components an import offers. A plugin's client modules and the
    /// queue offer none.
    pub fn provider(&self, module: &str) -> Option<&Plugin> {
        match RUNTIME.iter().find(|known| known.name == module) {
            Some(runtime) if runtime.name == "@perigee/queue" => None,
            Some(_) => self.plugins.get(BUILTINS),
            None => self.plugins.get(module),
        }
    }

    /// With `out`, writes only there and leaves the packs alone.
    pub fn generate(&self, out: Option<&Path>, mode: Mode) -> Result<()> {
        let mut outputs = Outputs::default();
        let mut selected_plugins = BTreeSet::new();
        let mut selected_modules = BTreeSet::new();
        for (name, target) in &self.json.targets {
            let platform = platform(name).ok_or_else(|| format!("no target is called `{name}`"))?;
            let selection = Selection::new(self, target, platform)
                .map_err(|error| format!("{} for {name}: {error}", self.json.id))?;
            selected_plugins.extend(selection.plugins.keys().cloned());
            selected_modules.extend(selection.modules.keys().cloned());
            selection.write(self, name, target, platform, &mut outputs)?;
        }
        let all_imports: BTreeSet<String> = selected_plugins
            .iter()
            .chain(&selected_modules)
            .chain(self.pack_imports.keys())
            .cloned()
            .collect();
        self.write_modules(
            &selected_plugins,
            &selected_modules,
            &all_imports,
            &mut outputs,
        );
        let default = self.root.join(".perigee");
        outputs.apply(out.unwrap_or(&default), mode)?;
        if out.is_none() {
            let mut folders = BTreeSet::new();
            for pack in &self.packs {
                let folder = normal(&pack.folder);
                // Luau resolves aliases in a root init.luau from its parent directory.
                if pack.sources.contains_key("init.luau")
                    && let Some(parent) = folder.parent()
                {
                    let path = self.root.join(parent).join(".luaurc");
                    if !path.exists() || read(&path)?.contains(MARK) {
                        folders.insert(parent.to_owned());
                    }
                }
                folders.insert(folder);
            }
            for folder in folders {
                let path = self.root.join(&folder).join(".luaurc");
                apply_single(&path, &pack_config(&folder, &all_imports), mode)?;
            }
        }
        Ok(())
    }

    /// The same modules under the same names for the editor, the checker and the tests.
    fn write_modules(
        &self,
        selected_plugins: &BTreeSet<String>,
        selected_modules: &BTreeSet<String>,
        all_imports: &BTreeSet<String>,
        outputs: &mut Outputs,
    ) {
        // Dynamically copies every std module registered in `perigee_luau::RUNTIME`.
        for module in RUNTIME {
            let name = module.name.trim_start_matches('@');
            let source = module.source.replacen(
                "--!strict\n",
                &format!("--!strict\n-- {MARK} from the engine's own copy.\n"),
                1,
            );
            outputs.add(format!("luau/{name}.luau"), source);
        }
        for id in selected_plugins {
            let plugin = &self.plugins[id];
            if plugin.has_component_outputs() {
                let path = format!("luau/{}.luau", id.trim_start_matches('@'));
                outputs.add(path, emit::luau(plugin));
            }
            for module in &plugin.modules {
                if selected_modules.contains(module.spec.name.as_ref()) {
                    let path = format!("luau/{}.luau", module.spec.name.trim_start_matches('@'));
                    outputs.add(path, emit::luau_module(module));
                }
            }
        }
        // Forward imports instead of copying source so edits retain their types and locations.
        for (name, target) in &self.pack_imports {
            let alias = &name[1..];
            let up = "../".repeat(2 + alias.matches('/').count());
            let mut path = normal(target);
            if path.ends_with("init.luau") {
                path.pop();
            } else {
                path.set_extension("");
            }
            let import = format!("{up}{}", path.display());
            // Luau refuses ambiguous file/directory pairs. An init module resolves
            // relative imports from the directory's parent.
            let prefix = format!("{name}/");
            let nested = all_imports
                .range(prefix.clone()..)
                .next()
                .is_some_and(|next| next.starts_with(&prefix));
            let suffix = if nested { "/init.luau" } else { ".luau" };
            outputs.add(
                format!("luau/{alias}{suffix}"),
                format!("--!strict\n-- {MARK}.\nreturn require({})\n", json!(import)),
            );
        }
        outputs.add("luau/.luaurc", config(all_imports, "."));
    }
}

fn pack_config(folder: &Path, selected: &BTreeSet<String>) -> String {
    let up = folder
        .components()
        .filter(|part| matches!(part, PathPart::Normal(_)))
        .count();
    let prefix = if up == 0 {
        "./".to_owned()
    } else {
        "../".repeat(up)
    };
    config(selected, &format!("{prefix}.perigee/luau"))
}

fn platform(target: &str) -> Option<PlatformJson> {
    match target {
        "android" => Some(PlatformJson::Android),
        "ios" => Some(PlatformJson::Ios),
        "desktop" => Some(PlatformJson::Desktop),
        _ => None,
    }
}

fn config(selected: &BTreeSet<String>, modules: &str) -> String {
    let scopes = selected.iter().filter_map(|id| id.split('/').next());
    let scopes: BTreeSet<_> = scopes.chain(["@perigee"]).collect();
    let aliases: BTreeMap<_, _> = (scopes.iter())
        .map(|scope| scope.trim_start_matches('@'))
        .map(|scope| (scope, format!("{modules}/{scope}")))
        .collect();
    let config = json!({ "languageMode": "strict", "lintErrors": true, "aliases": aliases });
    format!(
        "// {MARK}. Edit `perigee.json` instead.\n{}",
        pretty(&config)
    )
}

impl Pack {
    fn load(root: &Path, folder: &Path) -> Result<Self> {
        if folder.is_absolute() || folder.components().any(|p| p == PathPart::ParentDir) {
            return Err(format!(
                "{}: a pack must be inside its app",
                folder.display()
            ));
        }
        let path = root.join(folder);
        // The path is clean, but a link on the way can still lead elsewhere.
        let real = |path: &Path| {
            path.canonicalize()
                .map_err(|error| format!("{}: {error}", path.display()))
        };
        if !real(&path)?.starts_with(real(root)?) {
            return Err(format!(
                "{}: a pack must be inside its app, but a link leads out of it",
                folder.display()
            ));
        }
        let manifest_path = path.join("pack.json");
        let json: PackJson = parse(&manifest_path)?;
        validate_grants(&json.grants)
            .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
        let mut pack = Self {
            folder: folder.to_owned(),
            imports: BTreeMap::new(),
            sources: BTreeMap::new(),
            json,
        };
        pack.validate_entry(&path)?;
        Ok(pack)
    }

    fn validate_entry(&mut self, root: &Path) -> Result<()> {
        let entry = PathBuf::from(&self.json.entry);
        let inside = !entry.is_absolute()
            && entry
                .components()
                .any(|part| matches!(part, PathPart::Normal(_)))
            && entry
                .components()
                .all(|part| matches!(part, PathPart::Normal(_) | PathPart::CurDir));
        if !inside {
            return Err(format!(
                "{}: entry `{}` must be inside the pack",
                self.folder.display(),
                self.json.entry
            ));
        }
        let root_real = root.canonicalize().map_err(|error| error.to_string())?;
        if let Ok(resolved) = root.join(&entry).canonicalize()
            && !resolved.starts_with(&root_real)
        {
            return Err(format!(
                "{}: entry `{}` must be inside the pack",
                self.folder.display(),
                self.json.entry
            ));
        }
        let entry: PathBuf = entry
            .components()
            .filter(|part| !matches!(part, PathPart::CurDir))
            .collect();
        self.json.entry = entry
            .iter()
            .filter_map(|p| p.to_str())
            .collect::<Vec<_>>()
            .join("/");
        Ok(())
    }
}

/// `./card` next to `screens/home.luau` is `screens/card.luau`.
fn relative(folder: &Path, name: &str) -> Option<PathBuf> {
    if !name.starts_with("./") && !name.starts_with("../") {
        return None;
    }
    let mut path = folder.to_owned();
    for part in name.split('/') {
        match part {
            "." => {}
            ".." if path.pop() => {}
            ".." | "" => return None,
            part => path.push(part),
        }
    }
    path.set_file_name(format!("{}.luau", path.file_name()?.to_str()?));
    Some(path)
}

fn normal(path: &Path) -> PathBuf {
    path.components()
        .filter(|part| !matches!(part, PathPart::CurDir))
        .collect()
}

/// What one target ships.
struct Selection {
    /// Plugin to every reason it is there.
    plugins: BTreeMap<String, BTreeSet<String>>,
    /// Active module name to the plugin that owns it on this target.
    modules: BTreeMap<String, String>,
    /// Optional imports that this target can't serve, with the pack and what it does instead.
    missing: Vec<(String, String, String)>,
    /// Accepted native requirements on this target, mapped to declaring plugins.
    requirements: BTreeMap<RequirementJson, BTreeSet<String>>,
}

impl Selection {
    fn new(app: &App, target: &TargetJson, platform: PlatformJson) -> Result<Self> {
        let mut selection = Self {
            plugins: BTreeMap::new(),
            modules: BTreeMap::new(),
            missing: Vec::new(),
            requirements: BTreeMap::new(),
        };
        let resolve = |name: &str| -> Result<String> {
            if let Some((plugin, module)) = app.module(name) {
                if !module.supports_platform(platform) {
                    return Err(format!("{name} doesn't support this target"));
                }
                return match target.refuses(plugin, platform) {
                    Some(why) => Err(format!("{name} {why}")),
                    None => Ok(plugin.id.clone()),
                };
            }
            let plugin =
                (app.plugins.get(name)).ok_or_else(|| format!("no plugin provides {name}"))?;
            match target.refuses(plugin, platform) {
                Some(why) => Err(format!("{name} {why}")),
                None => Ok(plugin.id.clone()),
            }
        };
        let mut next = VecDeque::new();
        for (id, reason) in &target.include {
            next.push_back((id.clone(), format!("the host includes it: {reason}")));
        }
        for pack in &app.packs {
            for module in pack.json.modules.names() {
                next.push_back((
                    module.to_owned(),
                    format!("pack `{}` requires module {module}", pack.json.id),
                ));
            }
            for (module, files) in &pack.imports {
                let runtime = RUNTIME.iter().find(|known| known.name == module);
                if runtime.is_some_and(|known| !known.public) {
                    let files: Vec<_> = files.iter().map(String::as_str).collect();
                    return Err(format!("{} can't import {module}", files.join(", ")));
                }
                let id = if runtime.is_some() { BUILTINS } else { module };
                if !pack.json.modules.contains(module)
                    && let (Err(_), Some(fallback)) = (resolve(id), pack.json.optional.get(module))
                {
                    let pack = pack.json.id.clone();
                    selection
                        .missing
                        .push((module.clone(), pack, fallback.to_owned()));
                    continue;
                }
                for file in files {
                    next.push_back((id.to_owned(), format!("{file} imports {module}")));
                }
            }
        }
        while let Some((requested, reason)) = next.pop_front() {
            let plugin_id =
                resolve(&requested).map_err(|error| format!("{error}, but {reason}"))?;
            let reasons = selection.plugins.entry(plugin_id.clone()).or_default();
            let first = reasons.is_empty();
            reasons.insert(reason);
            if first {
                for required in app.plugins[&plugin_id].manifest.required_plugins() {
                    next.push_back((required.to_owned(), format!("{plugin_id} requires it")));
                }
            }
        }
        for id in selection.plugins.keys() {
            let plugin = &app.plugins[id];
            for module in &plugin.modules {
                if module.supports_platform(platform) {
                    selection
                        .modules
                        .insert(module.spec.name.to_string(), plugin.id.clone());
                }
            }
        }

        let mut accepted = BTreeSet::new();
        for req in &app.json.accept_requirements {
            if req.platform == platform {
                accepted.insert(req.clone());
            }
        }
        for raw in &target.accept_requirements {
            let req = raw.resolve(platform)?;
            if req.platform == platform {
                accepted.insert(req);
            }
        }

        if platform == PlatformJson::Android {
            for (plugin, android) in selection.android(app) {
                for permission in &android.permissions {
                    let as_req = RequirementJson {
                        platform: PlatformJson::Android,
                        kind: RequirementKindJson::Permission,
                        name: permission.clone(),
                        value: None,
                    };
                    if !target.permissions.contains(permission) && !accepted.contains(&as_req) {
                        let id = &plugin.id;
                        return Err(format!(
                            "{id} needs {permission}. Add it to `permissions` in perigee.json to agree"
                        ));
                    }
                }
            }
        }

        // Validate declared native requirements for this target platform: conflicts first, then consent.
        type Key = (PlatformJson, RequirementKindJson, String);
        let mut seen: BTreeMap<Key, (String, Option<String>)> = BTreeMap::new();
        let mut platform_reqs: Vec<(&str, &RequirementJson)> = Vec::new();
        for id in selection.plugins.keys() {
            let plugin = &app.plugins[id];
            for req in &plugin.manifest.requirements {
                if req.platform != platform {
                    continue;
                }
                let key = (req.platform, req.kind, req.name.clone());
                if let Some((other_plugin, other_value)) = seen.get(&key) {
                    if req.kind == RequirementKindJson::Receiver {
                        if other_plugin != &plugin.id || other_value != &req.value {
                            return Err(format!(
                                "{other_plugin} and {} conflict on {} {} {}",
                                plugin.id, req.platform, req.kind, req.name
                            ));
                        }
                    } else if other_value != &req.value {
                        return Err(format!(
                            "{other_plugin} and {} conflict on {} {} {} ({other_value:?} vs {:?})",
                            plugin.id, req.platform, req.kind, req.name, req.value
                        ));
                    }
                } else {
                    seen.insert(key, (plugin.id.clone(), req.value.clone()));
                }
                platform_reqs.push((&plugin.id, req));
            }
        }
        for (plugin_id, req) in platform_reqs {
            let permission_accepted = platform == PlatformJson::Android
                && req.kind == RequirementKindJson::Permission
                && req.value.is_none()
                && target.permissions.contains(&req.name);
            if !accepted.contains(req) && !permission_accepted {
                return Err(format!(
                    "{plugin_id} requires {req}. Add it to `accept_requirements` in perigee.json to agree"
                ));
            }
            selection
                .requirements
                .entry(req.clone())
                .or_default()
                .insert(plugin_id.to_owned());
        }
        Ok(selection)
    }

    fn selected<'a>(&self, app: &'a App) -> impl Iterator<Item = &'a Plugin> {
        self.plugins.keys().map(|id| &app.plugins[id])
    }

    fn android<'a>(&self, app: &'a App) -> impl Iterator<Item = (&'a Plugin, &'a Android)> {
        self.selected(app)
            .filter_map(|plugin| Some((plugin, plugin.manifest.android.as_ref()?)))
    }

    fn write(
        &self,
        app: &App,
        name: &str,
        target: &TargetJson,
        platform: PlatformJson,
        outputs: &mut Outputs,
    ) -> Result<()> {
        let mut names = BTreeSet::new();
        let mut here = Vec::new();
        for component in self.selected(app).flat_map(|plugin| &plugin.components) {
            if !names.insert(component.spec.name.as_ref()) {
                return Err(format!("two plugins define {}", component.spec.name));
            }
            if component.supports_platform(platform) {
                here.push(component.spec.clone());
            }
        }
        let table =
            ComponentTable::new(here).map_err(|name| format!("two plugins define {name}"))?;
        for component in target.controls.keys() {
            if table.find(component).is_none() {
                return Err(format!(
                    "`controls` names {component}, which isn't selected"
                ));
            }
        }
        let plugins = self.plugins.iter().map(|(id, because)| {
            let version = app.plugins[id].version.to_string();
            json!({ "id": id, "version": version, "because": because })
        });
        let components = table.iter().map(|(id, spec)| {
            json!({
                "id": id.0,
                "name": spec.name,
                "version": spec.version.to_string(),
                "fingerprint": format!("{:016x}", spec.fingerprint),
            })
        });
        let modules = self.modules.iter().map(|(mod_name, plugin_id)| {
            let (_, module) = app.module(mod_name).expect("selected module exists");
            json!({
                "name": mod_name,
                "version": module.spec.version.to_string(),
                "plugin": plugin_id,
            })
        });
        let requirements = self.requirements.iter().map(|(req, plugins)| {
            let mut item = json!({
                "platform": req.platform.name(),
                "kind": req.kind.name(),
                "name": req.name,
                "plugins": plugins,
            });
            if let Some(value) = &req.value {
                item["value"] = json!(value);
            }
            item
        });
        let missing = self.missing.iter().map(|(module, pack, fallback)| {
            json!({ "module": module, "pack": pack, "fallback": fallback })
        });
        let mut selection = json!({
            "note": format!("{MARK}."),
            "app": app.json.id,
            "target": name,
            "renderer": target.renderer,
            "controls": target.controls,
            "plugins": plugins.collect::<Vec<_>>(),
            "components": components.collect::<Vec<_>>(),
            "modules": modules.collect::<Vec<_>>(),
            "requirements": requirements.collect::<Vec<_>>(),
            "missing": missing.collect::<Vec<_>>(),
        });
        outputs.add(format!("{name}/plugins.rs"), self.rust(app));
        if name == "android" {
            selection["permissions"] = self.android_permissions(app);
            selection["resources"] = self.merged(app, |android| &android.resources);
            selection["startup"] = self.merged(app, |android| &android.startup);
            self.write_android(app, &target.renderer, outputs);
        }
        outputs.add(format!("{name}/selection.json"), pretty(&selection));
        Ok(())
    }

    fn android_permissions(&self, app: &App) -> serde_json::Value {
        let mut found: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (plugin, android) in self.android(app) {
            for entry in &android.permissions {
                found.entry(entry).or_default().insert(&plugin.id);
            }
        }
        for (req, plugins) in &self.requirements {
            if req.platform == PlatformJson::Android && req.kind == RequirementKindJson::Permission
            {
                let owners = found.entry(&req.name).or_default();
                for plugin in plugins {
                    owners.insert(plugin);
                }
            }
        }
        json!(found)
    }

    /// Each entry with the plugins that brought it.
    fn merged(&self, app: &App, list: fn(&Android) -> &Vec<String>) -> serde_json::Value {
        let mut found: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (plugin, android) in self.android(app) {
            for entry in list(android) {
                found.entry(entry).or_default().insert(&plugin.id);
            }
        }
        json!(found)
    }

    fn rust(&self, app: &App) -> String {
        let mut out = format!("// {MARK}. Include it in the app's bridge crate.\n\n");
        out += "fn plugins() -> Vec<Box<dyn perigee_sdk::Plugin>> {\n    vec![\n";
        for plugin in self.selected(app) {
            out += &format!("        Box::new({}),\n", plugin.manifest.rust);
        }
        out + "    ]\n}\n"
    }

    fn write_android(&self, app: &App, renderer: &str, outputs: &mut Outputs) {
        let mut keep = format!("# {MARK}.\n");
        let mut permissions = BTreeSet::new();
        for (plugin, android) in self.android(app) {
            for rule in &android.keep {
                keep += &format!("# {}\n{rule}\n", plugin.id);
            }
            permissions.extend(android.permissions.iter().map(String::as_str));
        }
        for req in self.requirements.keys() {
            if req.platform == PlatformJson::Android && req.kind == RequirementKindJson::Permission
            {
                permissions.insert(&req.name);
            }
        }
        let mut manifest = format!("<!-- {MARK}. -->\n");
        manifest += "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n";
        for permission in permissions {
            manifest += &format!("    <uses-permission android:name=\"{permission}\" />\n");
        }
        manifest += "</manifest>\n";
        let known = ANDROID_RENDERERS.iter().find(|(id, _)| *id == renderer);
        if let Some((_, interface)) = known {
            let name = interface.rsplit('.').next().unwrap_or_default();
            let mut kotlin = format!("// {MARK}.\npackage dev.perigee.app\n\n");
            kotlin += &format!("import {interface}\n\n");
            kotlin += &format!("internal fun plugins(): List<{name}> = listOf(\n");
            for class in (self.selected(app)).filter_map(|plugin| plugin.android_provider(renderer))
            {
                kotlin += &format!("    {class}(),\n");
            }
            kotlin += ")\n";
            outputs.add("android/Plugins.kt", kotlin);
        }
        outputs.add("android/keep-rules.pro", keep);
        outputs.add("android/AndroidManifest.xml", manifest);
    }
}

fn parse<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<T> {
    serde_json::from_str(&read(path)?).map_err(|error| format!("{}: {error}", path.display()))
}

pub fn generate(root: &Path, out: Option<&Path>, mode: Mode) -> Result<()> {
    App::load(root)?.generate(out, mode)
}
