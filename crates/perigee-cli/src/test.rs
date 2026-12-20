//! Runs an app's headless tests. The fakes they need may never reach this tool or an app, so
//! they live in a package of the app's own.

use std::env;
use std::path::Path;
use std::process::Command;

use crate::app::App;
use crate::{Result, pack};

/// Tells the tests where the bundle is.
const BUNDLE: &str = "PERIGEE_BUNDLE";

/// Each pack has the test file that is called like it.
pub fn test(path: &Path) -> Result<()> {
    let app = App::around(path)?;
    let package = (app.json.tests.as_deref())
        .ok_or("perigee.json names no package with `tests`".to_owned())?;
    let name = format!("perigee-test-{}-{}.bundle", package, std::process::id());
    let bundle = env::temp_dir().join(name);
    pack::build(path, &bundle)?;
    let tests = &app.pack(path)?.json.id;
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args([
            "test",
            "--quiet",
            "--locked",
            "--package",
            package,
            "--test",
            tests,
        ])
        .env(BUNDLE, &bundle)
        .status();
    // It only holds what the pack's folder holds.
    let _ = std::fs::remove_file(&bundle);
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err(format!("{package} failed")),
        Err(error) => Err(format!("cargo: {error}")),
    }
}
