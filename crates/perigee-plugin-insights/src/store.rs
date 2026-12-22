//! Reports on disk. The folder belongs to this plugin alone.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The run that is still going on.
const CURRENT: &str = "current";
/// A run that is over.
const DONE: &str = "json";
/// Exists after the user said no.
const OFF: &str = "off";
/// Keeps an answer below the module's `max_result_bytes`.
pub(crate) const MAX_REPORT_BYTES: usize = 384 * 1024;

#[derive(Debug)]
pub(crate) struct Store {
    dir: PathBuf,
    pub max_reports: AtomicUsize,
}

impl Store {
    pub fn new(dir: PathBuf, max_reports: usize) -> Self {
        Self {
            dir,
            max_reports: AtomicUsize::new(max_reports),
        }
    }

    /// Whether the user allows measuring. Also closes the reports of earlier runs.
    pub fn open(&self) -> io::Result<bool> {
        fs::create_dir_all(&self.dir)?;
        if self.dir.join(OFF).exists() {
            self.clear()?;
            return Ok(false);
        }
        for id in self.ids(CURRENT)? {
            fs::rename(self.path(&id, CURRENT), self.path(&id, DONE))?;
        }
        self.prune()?;
        Ok(true)
    }

    pub fn save(&self, id: &str, report: &[u8]) -> io::Result<()> {
        self.write(&self.path(id, CURRENT), report)
    }

    pub fn finish(&self, id: &str, report: &[u8]) -> io::Result<()> {
        self.write(&self.path(id, DONE), report)?;
        remove(&self.path(id, CURRENT))?;
        self.prune()
    }

    /// Oldest first.
    pub fn list(&self) -> io::Result<Vec<String>> {
        self.ids(DONE)
    }

    pub fn read(&self, id: &str) -> io::Result<Option<String>> {
        if !is_id(id) {
            return Ok(None);
        }
        let file = match File::open(self.path(id, DONE)) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut text = String::new();
        let limit = MAX_REPORT_BYTES as u64;
        file.take(limit + 1).read_to_string(&mut text)?;
        if text.len() > MAX_REPORT_BYTES {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "report is too large",
            ));
        }
        Ok(Some(text))
    }

    pub fn discard(&self, id: &str) -> io::Result<()> {
        if is_id(id) {
            remove(&self.path(id, DONE))?;
        }
        Ok(())
    }

    pub fn allow(&self, allowed: bool) -> io::Result<()> {
        if allowed {
            return remove(&self.dir.join(OFF));
        }
        // The choice first: it has to last even if deleting fails.
        fs::create_dir_all(&self.dir)?;
        self.write(&self.dir.join(OFF), b"")?;
        self.clear()
    }

    fn clear(&self) -> io::Result<()> {
        for state in [CURRENT, DONE, "tmp"] {
            for id in self.ids(state)? {
                remove(&self.path(&id, state))?;
            }
        }
        Ok(())
    }

    fn prune(&self) -> io::Result<()> {
        let ids = self.ids(DONE)?;
        let max = self.max_reports.load(Ordering::Relaxed);
        for id in &ids[..ids.len().saturating_sub(max)] {
            remove(&self.path(id, DONE))?;
        }
        Ok(())
    }

    /// Files that this plugin didn't write are left alone.
    fn ids(&self, state: &str) -> io::Result<Vec<String>> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let name = entry?.file_name();
            let id = (name.to_str())
                .and_then(|name| name.strip_suffix(state))
                .and_then(|name| name.strip_suffix('.'));
            if let Some(id) = id.filter(|id| is_id(id)) {
                ids.push(id.to_owned());
            }
        }
        ids.sort();
        Ok(ids)
    }

    fn path(&self, id: &str, state: &str) -> PathBuf {
        self.dir.join(format!("{id}.{state}"))
    }

    /// All or nothing, so neither a crash nor an empty battery leaves half a report.
    fn write(&self, target: &Path, bytes: &[u8]) -> io::Result<()> {
        let temporary = self.path("0", "tmp");
        let written = File::create(&temporary)
            .and_then(|mut file| {
                file.write_all(bytes)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temporary, target));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Scripts pass these in, so nothing else may reach the file system.
fn is_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && (id.bytes()).all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}
