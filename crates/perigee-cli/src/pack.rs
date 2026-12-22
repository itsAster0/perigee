//! Turns a pack into the file that an app ships.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use perigee_luau::{RUNTIME, STD_VERSION};
use perigee_pack::PackSource;
use perigee_sdk::SDK_VERSION;
use perigee_types::VersionRange;
use perigee_types::pack::{
    Candidate, CodegenPreference, ENGINE_API, Installed, PackKind, PackManifest,
};
use perigee_types::schema::Platform;

use crate::Result;
use crate::app::{App, BUILTINS};
use crate::check::check;
use crate::descriptor::{PlatformJson, validate_grants};

pub fn build(path: &Path, out: &Path) -> Result<()> {
    // What ships is what was analyzed.
    check(path)?;
    let bytes = bundle_candidate(&App::around(path)?, path)?.encode();
    let failed = |error: std::io::Error| format!("{}: {error}", out.display());
    if let Some(folder) = out.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    fs::write(out, bytes).map_err(failed)
}

/// What every target of the app offers, so a pack that passes runs on all of them.
pub(crate) fn installed(app: &App) -> Installed {
    let platforms = app.platforms();
    let everywhere = |supports: &dyn Fn(PlatformJson) -> bool| {
        platforms.iter().all(|platform| supports(*platform))
    };
    let mut components = BTreeMap::new();
    let mut modules = BTreeMap::new();
    let plugins = app.plugins.values();
    for plugin in plugins.filter(|plugin| app.ships_everywhere(plugin)) {
        let shared = (plugin.components.iter())
            .filter(|component| everywhere(&|target| component.supports_platform(target)));
        for component in shared {
            components.insert(component.spec.name.to_string(), component.spec.version);
        }
        let shared = (plugin.modules.iter())
            .filter(|module| everywhere(&|target| module.supports_platform(target)));
        for module in shared {
            modules.insert(module.spec.name.to_string(), module.spec.version);
        }
    }
    Installed {
        api: ENGINE_API,
        sdk: SDK_VERSION,
        std: STD_VERSION,
        platform: if platforms == [PlatformJson::Ios] {
            Platform::Ios
        } else {
            Platform::Android
        },
        components,
        modules,
    }
}

/// Holds only the files that the entry reaches. The same sources give the same bytes.
pub(crate) fn bundle_candidate(app: &App, path: &Path) -> Result<Candidate> {
    let entry = &app.pack(path)?.json.id;
    let sources = app
        .bundle_packs(path)?
        .iter()
        .map(|pack| pack_source(app, pack))
        .collect::<Result<_>>()?;
    Ok(perigee_pack::bundle(entry, sources))
}

fn pack_source(app: &App, pack: &crate::app::Pack) -> Result<PackSource> {
    let id = &pack.json.id;
    validate_grants(&pack.json.grants).map_err(|error| format!("{id}: {error}"))?;
    let version = (pack.json.version.as_deref())
        .ok_or_else(|| format!("{id} needs a `version` in its pack.json"))?;
    let mut components = BTreeMap::new();
    let mut platform_components: BTreeMap<Platform, BTreeMap<String, VersionRange>> =
        BTreeMap::new();
    let mut optional_components = BTreeMap::new();
    let optional_component_names: BTreeSet<&str> = pack
        .json
        .optional_components
        .iter()
        .map(String::as_str)
        .collect();
    let app_platforms = app.platforms();
    for module in pack.imports.keys() {
        let Some(plugin) = app.provider(module) else {
            continue;
        };
        let names = used(&pack.sources, module);
        let module_is_optional = pack.json.optional.contains_key(module);
        for component in &plugin.components {
            if !names
                .as_ref()
                .is_none_or(|used_names| used_names.contains(component.luau.as_str()))
            {
                continue;
            }
            let spec = &component.spec;
            let name = spec.name.to_string();
            let range = VersionRange::compatible(spec.version);
            // The standard library draws something else where one of its own is missing.
            let falls_back = plugin.id == BUILTINS && component.platforms != plugin.platforms;
            if module_is_optional || falls_back || optional_component_names.contains(name.as_str())
            {
                optional_components.insert(name, range);
                continue;
            }
            let supports_all_targets = app.ships_everywhere(plugin)
                && app_platforms
                    .iter()
                    .all(|target| component.supports_platform(*target));
            if supports_all_targets {
                components.insert(name, range);
            } else {
                for platform in &spec.platforms {
                    let pj = match platform {
                        Platform::Android => PlatformJson::Android,
                        Platform::Ios => PlatformJson::Ios,
                    };
                    if component.supports_platform(pj) && plugin.supports_platform(pj) {
                        platform_components
                            .entry(*platform)
                            .or_default()
                            .insert(name.clone(), range);
                    }
                }
            }
        }
    }
    let codegen = match pack.json.codegen.as_deref().map(str::trim) {
        None | Some("") | Some("auto") => CodegenPreference::Auto,
        Some("never") => CodegenPreference::Never,
        Some("eager") => CodegenPreference::Eager,
        Some(other) => {
            return Err(format!(
                "{id}: unknown codegen preference `{other}` (expected `never`, `auto`, or `eager`)"
            ));
        }
    };
    let mut modules = BTreeMap::new();
    let mut optional = BTreeMap::new();
    for name in pack.json.modules.names() {
        if let Some((_, module)) = app.module(name) {
            modules.insert(
                module.spec.name.to_string(),
                VersionRange::compatible(module.spec.version),
            );
        }
    }
    for name in pack.imports.keys() {
        if let Some((_, module)) = app.module(name) {
            let entry = (
                module.spec.name.to_string(),
                VersionRange::compatible(module.spec.version),
            );
            if pack.json.optional.contains_key(name) && !pack.json.modules.contains(name) {
                optional.insert(entry.0, entry.1);
            } else {
                modules.insert(entry.0, entry.1);
            }
        }
    }
    for name in pack.json.optional.names() {
        if !modules.contains_key(name)
            && let Some((_, module)) = app.module(name)
        {
            optional.insert(
                module.spec.name.to_string(),
                VersionRange::compatible(module.spec.version),
            );
        }
    }
    let manifest = PackManifest {
        id: id.clone(),
        version: version.parse()?,
        kind: PackKind::Code,
        entry: Some(pack.json.entry.clone()),
        api: VersionRange::compatible(ENGINE_API),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: VersionRange::compatible(STD_VERSION),
        components,
        platform_components,
        optional_components,
        modules,
        optional,
        grants: pack.json.grants.clone(),
        codegen,
        files: vec![],
    };
    let files = (pack.sources.iter())
        .map(|(path, source)| (path.clone(), source.clone().into_bytes()))
        .collect();
    Ok(PackSource { manifest, files })
}

/// Components that a function of the standard library builds, by where a pack finds it.
const BUILT_BY_STD: &[(&str, &[&str])] = &[
    ("virtual_list", &["List", "View"]),
    ("FoldingHeader", &["View"]),
];

/// The names that a pack reads from a module, or `None` if it may read any of them.
///
/// It only follows `local ui = require("...")` and `ui.Name`. Anything else that mentions the module
/// or its local counts as every name, even in a comment, so a pack never asks for too little.
fn used<'a>(sources: &'a BTreeMap<String, String>, module: &str) -> Option<BTreeSet<&'a str>> {
    let mut names = BTreeSet::new();
    for source in sources.values() {
        for quote in ['"', '\''] {
            let literal = format!("{quote}{module}{quote}");
            for (at, _) in source.match_indices(&literal) {
                let local = binding(&source[..at], &source[at + literal.len()..])?;
                fields(source, local, &mut names)?;
            }
        }
    }
    // `define` makes any component from its name.
    if module == "@perigee/component" && names.contains("define") {
        return None;
    }
    for (name, built) in BUILT_BY_STD {
        if RUNTIME.iter().any(|known| known.name == module) && names.contains(name) {
            names.extend(*built);
        }
    }
    Some(names)
}

/// `ui` in `local ui = require("...")`, from the text on either side of the module's name.
fn binding<'a>(before: &'a str, after: &str) -> Option<&'a str> {
    let before = before.trim_end();
    let (before, after) = match before.strip_suffix('(') {
        Some(before) => (before.trim_end(), after.trim_start().strip_prefix(')')?),
        None => (before, after),
    };
    let before = before.strip_suffix("require")?.trim_end();
    let before = before.strip_suffix('=')?.trim_end();
    let (before, local) = before.split_at(before.trim_end_matches(is_word).len());
    let declares = before.trim_end().strip_suffix("local")?;
    // The whole module has to end up in the local, not `require("...").Name`.
    let (line, next) = after.split_once('\n').unwrap_or((after, ""));
    let line = line.trim();
    let whole = (line.is_empty() || line == ";" || line.starts_with("--"))
        && !next.trim_start().starts_with(['.', ':', '[']);
    (whole && !local.is_empty() && !declares.ends_with(is_word)).then_some(local)
}

/// Adds every `Name` in `local.Name`. `None` if the local is used in another way.
fn fields<'a>(source: &'a str, local: &str, names: &mut BTreeSet<&'a str>) -> Option<()> {
    for (at, _) in source.match_indices(local) {
        let (before, after) = (&source[..at], &source[at + local.len()..]);
        let path = before.ends_with('/') && after.starts_with(['"', '\'']);
        if path || before.ends_with(is_word) || after.starts_with(is_word) {
            continue;
        }
        let after = after.trim_start();
        let declared = before.trim_end().ends_with("local")
            && (after.strip_prefix('='))
                .is_some_and(|value| value.trim_start().starts_with("require"));
        if declared {
            continue;
        }
        let field = after.strip_prefix('.')?.trim_start();
        let end = field.find(|c| !is_word(c)).unwrap_or(field.len());
        if end == 0 {
            return None;
        }
        names.insert(&field[..end]);
    }
    Some(())
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use perigee_luau::RUNTIME;

    use super::{BUILT_BY_STD, fields, used};

    fn names(source: &str) -> Option<Vec<String>> {
        let sources = BTreeMap::from([("main.luau".to_owned(), source.to_owned())]);
        let found = used(&sources, "@acme/kit")?;
        Some(found.into_iter().map(str::to_owned).collect())
    }

    #[test]
    fn reads_of_a_local_are_found() {
        for source in [
            "local kit = require(\"@acme/kit\")\nreturn kit.Pin",
            "local kit = require '@acme/kit' -- pins\nreturn kit . Pin",
            "local kit=require( \"@acme/kit\" );\nlocal kitten = 1\nreturn kit\n\t.Pin",
        ] {
            assert_eq!(names(source), Some(vec!["Pin".to_owned()]), "{source}");
        }
        assert_eq!(names("return nil"), Some(vec![]));
    }

    #[test]
    fn anything_else_counts_as_every_name() {
        for source in [
            "kit = require(\"@acme/kit\")\nreturn kit.Pin",
            "local kit = require(\"@acme/kit\") :: any\nreturn kit.Pin",
            "local kit = require(\"@acme/kit\")\nreturn kit[name]",
            "local kit = require(\"@acme/kit\")\nreturn { kit = kit }",
            "local kit = require(\"@acme/kit\")\nreturn \"a\" .. kit",
            "local kit = require(\"@acme/kit\")\nreturn kit .. \"a\"",
            "local kit = require(\"@acme/kit\")\nfor name in kit do end",
            "return { require(\"@acme/kit\") }",
        ] {
            assert_eq!(names(source), None, "{source}");
        }
    }

    /// Fails when the standard library starts to build a component that `BUILT_BY_STD` omits.
    #[test]
    fn components_built_by_the_standard_library_are_known() {
        let mut built = BTreeSet::new();
        for module in RUNTIME {
            if module.name == "@perigee/std" || !module.source.contains("local builtins =") {
                continue;
            }
            fields(module.source, "builtins", &mut built).expect("only reads of its fields");
        }
        // Types are named after their component.
        built.retain(|name| !name.ends_with("Style") && !name.ends_with("Props"));
        let known: BTreeSet<_> = BUILT_BY_STD
            .iter()
            .flat_map(|(_, built)| *built)
            .copied()
            .collect();
        assert_eq!(built, known);
    }
}
