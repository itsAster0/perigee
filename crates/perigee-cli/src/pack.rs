//! Turns a pack into the file that an app ships.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use perigee_luau::STD_VERSION;
use perigee_pack::PackSource;
use perigee_sdk::SDK_VERSION;
use perigee_types::VersionRange;
use perigee_types::pack::{ENGINE_API, PackKind, PackManifest};

use crate::Result;
use crate::app::App;
use crate::check::check;

pub fn build(path: &Path, out: &Path) -> Result<()> {
    // What ships is what was analyzed.
    check(path)?;
    let bytes = bundle(&App::around(path)?, path)?;
    let failed = |error: std::io::Error| format!("{}: {error}", out.display());
    if let Some(folder) = out.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    fs::write(out, bytes).map_err(failed)
}

/// Holds only the files that the entry reaches. The same sources give the same bytes.
fn bundle(app: &App, path: &Path) -> Result<Vec<u8>> {
    let pack = app.pack(path)?;
    let id = &pack.json.id;
    let version = (pack.json.version.as_deref())
        .ok_or_else(|| format!("{id} needs a `version` in its pack.json"))?;
    // shortcut: asks for every component of a plugin, so a pack can need one that it never uses.
    // Read the uses from the sources if that ever keeps a pack from an older app.
    let components = (pack.imports.keys())
        .filter(|module| !pack.json.optional.contains_key(*module))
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
    let manifest = PackManifest {
        id: id.clone(),
        version: version.parse()?,
        kind: PackKind::Code,
        entry: Some(pack.json.entry.clone()),
        api: VersionRange::compatible(ENGINE_API),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: VersionRange::compatible(STD_VERSION),
        components,
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        files: vec![],
    };
    let files = (pack.sources.iter())
        .map(|(path, source)| (path.clone(), source.clone().into_bytes()))
        .collect();
    Ok(perigee_pack::bundle(id, vec![PackSource { manifest, files }]).encode())
}
