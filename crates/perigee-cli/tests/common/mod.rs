//! Runs the real command on folders made for one test.

// Each test file uses part of this.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// An empty folder that only this test uses.
pub fn folder(test: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    if path.exists() {
        fs::remove_dir_all(&path).expect("clear the last run");
    }
    fs::create_dir_all(&path).expect("make a folder");
    path
}

pub fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("make a folder");
    fs::write(path, content).expect("write a file");
}

pub fn perigee(args: &[&str]) -> Result<(), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_perigee"))
        .args(args)
        .output()
        .expect("run perigee");
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8(text).expect("UTF-8 output");
    if output.status.success() {
        Ok(())
    } else {
        Err(text)
    }
}

pub fn generate(kind: &str, root: &Path) -> Result<(), String> {
    perigee(&["generate", kind, root.to_str().expect("UTF-8 path")])
}

/// Every file below a folder, by relative path.
pub fn files(root: &Path) -> BTreeMap<String, String> {
    fn visit(folder: &Path, root: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(folder).expect("read a folder") {
            let path = entry.expect("read an entry").path();
            if path.is_dir() {
                visit(&path, root, found);
            } else {
                let name = path.strip_prefix(root).expect("inside the root");
                let content = fs::read_to_string(&path).expect("read a file");
                found.insert(name.display().to_string(), content);
            }
        }
    }
    let mut found = BTreeMap::new();
    visit(root, root, &mut found);
    found
}
