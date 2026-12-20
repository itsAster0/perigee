//! Turns a pack into the file that an app ships.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use perigee_luau::STD_VERSION;
use perigee_pack::PackSource;
use perigee_sdk::SDK_VERSION;
use perigee_types::VersionRange;
use perigee_types::pack::{Candidate, ENGINE_API, Installed, PackKind, PackManifest};
use perigee_types::schema::Platform;

use crate::Result;
use crate::app::App;
use crate::check::check;
use crate::descriptor::validate_grants;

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

/// Capabilities declared by the app's plugins and this engine build.
pub(crate) fn installed(app: &App) -> Installed {
    let mut components = BTreeMap::new();
    let mut modules = BTreeMap::new();
    for plugin in app.plugins.values() {
        for component in &plugin.components {
            components.insert(component.spec.name.to_string(), component.spec.version);
        }
        for module in &plugin.modules {
            modules.insert(module.spec.name.to_string(), module.spec.version);
        }
    }
    Installed {
        api: ENGINE_API,
        sdk: SDK_VERSION,
        std: STD_VERSION,
        platform: Platform::Android,
        components,
        modules,
    }
}

/// Holds only the files that the entry reaches. The same sources give the same bytes.
pub(crate) fn bundle_candidate(app: &App, path: &Path) -> Result<Candidate> {
    let pack = app.pack(path)?;
    let id = &pack.json.id;
    validate_grants(&pack.json.grants).map_err(|error| format!("{id}: {error}"))?;
    let version = (pack.json.version.as_deref())
        .ok_or_else(|| format!("{id} needs a `version` in its pack.json"))?;
    // shortcut: asks for every component of a plugin, so a pack can need one that it never uses.
    // Read the uses from the sources if that ever keeps a pack from an older app.
    let components = (pack.imports.keys())
        .filter(|module| !pack.json.optional.contains_key(module))
        .filter_map(|module| app.provider(module))
        .flat_map(|plugin| &plugin.components)
        .map(|component| &component.spec)
        .map(|spec| {
            (
                spec.name.to_string(),
                VersionRange::compatible(spec.version),
            )
        })
        .collect();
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
        modules,
        optional,
        grants: pack.json.grants.clone(),
        files: vec![],
    };
    let files = (pack.sources.iter())
        .map(|(path, source)| (path.clone(), source.clone().into_bytes()))
        .collect();
    Ok(perigee_pack::bundle(
        id,
        vec![PackSource { manifest, files }],
    ))
}
