//! The saved numbers, in one small file.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;

/// Far more than every allowed name needs.
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub values: BTreeMap<String, f64>,
    /// Starts with these numbers since the app last worked.
    #[serde(default)]
    pub unproven: u32,
    /// The numbers before were dropped.
    #[serde(default)]
    pub reverted: bool,
}

#[derive(Debug)]
pub(crate) struct Store(pub PathBuf);

impl Store {
    pub fn read(&self) -> io::Result<Saved> {
        let file = match File::open(&self.0) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Saved::default()),
            Err(error) => return Err(error),
        };
        let mut text = Vec::new();
        file.take(MAX_BYTES).read_to_end(&mut text)?;
        Ok(serde_json::from_slice(&text)?)
    }

    /// All or nothing.
    pub fn write(&self, saved: &Saved) -> io::Result<()> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        let temporary = self.0.with_extension("tmp");
        let written = File::create(&temporary)
            .and_then(|mut file| {
                file.write_all(&serde_json::to_vec(saved)?)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temporary, &self.0));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }
}
