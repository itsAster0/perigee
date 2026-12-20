//! Decides what an app needs, says why, and writes the files that wire it together.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component as PathPart, Path, PathBuf};

use perigee_luau::RUNTIME;
use perigee_types::schema::{ComponentTable, Platform};
use serde::Deserialize;
use serde_json::json;

use crate::descriptor::PlatformJson;
use crate::emit::pretty;
use crate::imports::imports;
use crate::outputs::{MARK, Mode, Outputs, apply_single, read};
use crate::plugin::{Android, Plugin};
use crate::{Result, emit};

const BUILTINS: &str = "@perigee/builtins";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppJson {
    id: String,
    targets: BTreeMap<String, TargetJson>,
    packs: Vec<PathBuf>,
    /// Available, not selected. A plugin ships only if something needs it.
    plugins: Vec<PathBuf>,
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
}

/// The parts of a pack that decide what the app has to ship.
#[derive(Deserialize)]
pub struct PackJson {
    pub id: String,
    /// Only a pack that gets built needs one.
    pub version: Option<String>,
    pub entry: String,
    /// Imports the pack can do without, and what it does then.
    #[serde(default)]
    pub optional: BTreeMap<String, String>,
}

pub struct App {
    root: PathBuf,
    pub json: AppJson,
    packs: Vec<Pack>,
    pub plugins: BTreeMap<String, Plugin>,
}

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
        let mut plugins = BTreeMap::new();
        for path in &json.plugins {
            let plugin = Plugin::load(&root.join(path))?;
            if let Some(other) = plugins.insert(plugin.id.clone(), plugin) {
                return Err(format!("two plugins are called {}", other.id));
            }
        }
        let packs: Vec<_> = (json.packs.iter())
            .map(|folder| Pack::load(root, folder))
            .collect::<Result<_>>()?;
        Ok(Self {
            root: root.to_owned(),
            json,
            packs,
            plugins,
        })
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

    /// The plugin whose components a module offers.
    pub fn provider(&self, module: &str) -> Option<&Plugin> {
        let runtime = RUNTIME.iter().any(|known| known.name == module);
        (self.plugins).get(if runtime { BUILTINS } else { module })
    }

    /// With `out`, writes only there and leaves the packs alone.
    pub fn generate(&self, out: Option<&Path>, mode: Mode) -> Result<()> {
        let mut outputs = Outputs::default();
        let mut modules = BTreeSet::new();
        for (name, target) in &self.json.targets {
            let platform = match name.as_str() {
                "android" => Platform::from(PlatformJson::Android),
                "ios" => Platform::from(PlatformJson::Ios),
                _ => return Err(format!("no target is called `{name}`")),
            };
            let selection = Selection::new(self, target, platform)
                .map_err(|error| format!("{} for {name}: {error}", self.json.id))?;
            modules.extend(selection.plugins.keys().cloned());
            selection.write(self, name, target, platform, &mut outputs)?;
        }
        self.write_modules(&modules, &mut outputs);
        let default = self.root.join(".perigee");
        outputs.apply(out.unwrap_or(&default), mode)?;
        if out.is_none() {
            for pack in &self.packs {
                let path = self.root.join(&pack.folder).join(".luaurc");
                apply_single(&path, &self.pack_config(pack, &modules), mode)?;
            }
        }
        Ok(())
    }

    /// The same modules under the same names for the editor, the checker and the tests.
    fn write_modules(&self, selected: &BTreeSet<String>, outputs: &mut Outputs) {
        for module in RUNTIME {
            let name = module.name.trim_start_matches('@');
            let source = module.source.replacen(
                "--!strict\n",
                &format!("--!strict\n-- {MARK} from the engine's own copy.\n"),
                1,
            );
            outputs.add(format!("luau/{name}.luau"), source);
        }
        for id in selected {
            let path = format!("luau/{}.luau", id.trim_start_matches('@'));
            outputs.add(path, emit::luau(&self.plugins[id]));
        }
        outputs.add("luau/.luaurc", config(selected, "."));
    }

    fn pack_config(&self, pack: &Pack, selected: &BTreeSet<String>) -> String {
        let up = pack
            .folder
            .components()
            .filter(|part| matches!(part, PathPart::Normal(_)))
            .count();
        config(selected, &format!("{}.perigee/luau", "../".repeat(up)))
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
        let json: PackJson = parse(&path.join("pack.json"))?;
        let mut pack = Self {
            folder: folder.to_owned(),
            imports: BTreeMap::new(),
            sources: BTreeMap::new(),
            json,
        };
        pack.follow(&path)?;
        Ok(pack)
    }

    /// Reads every file reachable from the entry, whichever branch imports it.
    fn follow(&mut self, root: &Path) -> Result<()> {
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
        let mut next = VecDeque::from([entry]);
        let mut seen = BTreeSet::from([next[0].clone()]);
        while let Some(file) = next.pop_front() {
            let shown = self.folder.join(&file).display().to_string();
            let source = read(&root.join(&file))?;
            let names = imports(&source)
                .map_err(|line| format!("{shown}:{line}: `require` needs a literal name"))?;
            for name in names {
                if name.starts_with('@') {
                    self.imports.entry(name).or_default().insert(shown.clone());
                    continue;
                }
                let folder = file.parent().unwrap_or(Path::new(""));
                let target = relative(folder, &name)
                    .ok_or_else(|| format!("{shown}: `{name}` leaves the pack or has no `./`"))?;
                if !root.join(&target).exists() {
                    return Err(format!("{shown}: `{name}` doesn't exist"));
                }
                if seen.insert(target.clone()) {
                    next.push_back(target);
                }
            }
            let parts = file.iter().filter_map(|part| part.to_str());
            let path = parts.collect::<Vec<_>>().join("/");
            self.sources.insert(path, source);
        }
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
    /// Optional imports that this target can't serve, with the pack and what it does instead.
    missing: Vec<(String, String, String)>,
}

impl Selection {
    fn new(app: &App, target: &TargetJson, platform: Platform) -> Result<Self> {
        let mut selection = Self {
            plugins: BTreeMap::new(),
            missing: Vec::new(),
        };
        let usable = |id: &str| match app.plugins.get(id) {
            None => Err(format!("no plugin provides {id}")),
            Some(plugin) if !plugin.platforms.contains(&platform) => {
                Err(format!("{id} doesn't support this target"))
            }
            Some(_) => Ok(()),
        };
        let mut next = VecDeque::new();
        for (id, reason) in &target.include {
            next.push_back((id.clone(), format!("the host includes it: {reason}")));
        }
        for pack in &app.packs {
            for (module, files) in &pack.imports {
                let runtime = RUNTIME.iter().find(|known| known.name == module);
                if runtime.is_some_and(|known| !known.public) {
                    let files: Vec<_> = files.iter().map(String::as_str).collect();
                    return Err(format!("{} can't import {module}", files.join(", ")));
                }
                let id = if runtime.is_some() { BUILTINS } else { module };
                if let (Err(_), Some(fallback)) = (usable(id), pack.json.optional.get(module)) {
                    let pack = pack.json.id.clone();
                    selection
                        .missing
                        .push((module.clone(), pack, fallback.clone()));
                    continue;
                }
                for file in files {
                    next.push_back((id.to_owned(), format!("{file} imports {module}")));
                }
            }
        }
        while let Some((id, reason)) = next.pop_front() {
            usable(&id).map_err(|error| format!("{error}, but {reason}"))?;
            let reasons = selection.plugins.entry(id.clone()).or_default();
            let first = reasons.is_empty();
            reasons.insert(reason);
            if first {
                for required in &app.plugins[&id].manifest.requires {
                    next.push_back((required.clone(), format!("{id} requires it")));
                }
            }
        }
        for plugin in selection.android(app) {
            for permission in &plugin.1.permissions {
                if !target.permissions.contains(permission) {
                    let id = &plugin.0.id;
                    return Err(format!(
                        "{id} needs {permission}. Add it to `permissions` in perigee.json to agree"
                    ));
                }
            }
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
        platform: Platform,
        outputs: &mut Outputs,
    ) -> Result<()> {
        let mut names = BTreeSet::new();
        let mut here = Vec::new();
        for component in self.selected(app).flat_map(|plugin| &plugin.components) {
            if !names.insert(component.spec.name.as_ref()) {
                return Err(format!("two plugins define {}", component.spec.name));
            }
            if component.spec.platforms.contains(&platform) {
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
            "missing": missing.collect::<Vec<_>>(),
        });
        outputs.add(format!("{name}/plugins.rs"), self.rust(app));
        if name == "android" {
            selection["permissions"] = self.merged(app, |android| &android.permissions);
            selection["resources"] = self.merged(app, |android| &android.resources);
            selection["startup"] = self.merged(app, |android| &android.startup);
            self.write_android(app, outputs);
        }
        outputs.add(format!("{name}/selection.json"), pretty(&selection));
        Ok(())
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

    fn write_android(&self, app: &App, outputs: &mut Outputs) {
        let mut kotlin = format!("// {MARK}.\npackage dev.perigee.app\n\n");
        kotlin += "import dev.perigee.compose.PerigeePlugin\n\n";
        kotlin += "internal fun plugins(): List<PerigeePlugin> = listOf(\n";
        let mut keep = format!("# {MARK}.\n");
        let mut permissions = BTreeSet::new();
        for (plugin, android) in self.android(app) {
            kotlin += &format!("    {}(),\n", android.plugin);
            for rule in &android.keep {
                keep += &format!("# {}\n{rule}\n", plugin.id);
            }
            permissions.extend(&android.permissions);
        }
        kotlin += ")\n";
        let mut manifest = format!("<!-- {MARK}. -->\n");
        manifest += "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n";
        for permission in permissions {
            manifest += &format!("    <uses-permission android:name=\"{permission}\" />\n");
        }
        manifest += "</manifest>\n";
        outputs.add("android/Plugins.kt", kotlin);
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
