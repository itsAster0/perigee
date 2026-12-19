//! Checks a pack the way CI does: generated code first, then types.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::app::App;
use crate::outputs::Mode;
use crate::{Result, plugin};

pub fn check(path: &Path) -> Result<()> {
    let app = App::around(path)?;
    if !app.has_pack(path) {
        return Err(format!(
            "{} isn't in one of the app's packs",
            path.display()
        ));
    }
    // Types from a stale descriptor would prove nothing.
    for plugin in app.plugins.values() {
        plugin::generate(&plugin.root, None, Mode::Check)?;
    }
    app.generate(None, Mode::Check)?;

    let mut files = Vec::new();
    sources(path, &mut files)?;
    if files.is_empty() {
        return Err(format!("{} has no Luau files", path.display()));
    }
    // Not `--formatter=plain`, which reports errors and still exits with zero.
    let status = Command::new("luau-analyze")
        .arg("--mode=strict")
        .args(&files)
        .status()
        .map_err(|error| format!("luau-analyze: {error}. `mise install` provides it"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} has type errors", path.display()))
    }
}

fn sources(path: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    let describe = |error: std::io::Error| format!("{}: {error}", path.display());
    if path.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)
            .and_then(|entries| entries.map(|entry| Ok(entry?.path())).collect())
            .map_err(describe)?;
        entries.sort();
        for entry in entries {
            sources(&entry, found)?;
        }
    } else if path
        .extension()
        .is_some_and(|extension| extension == "luau")
    {
        found.push(path.to_owned());
    }
    Ok(())
}
